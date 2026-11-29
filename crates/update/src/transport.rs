//! The one network seam: tests give a fixture, the program gives HTTPS.

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub etag: Option<String>,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

pub trait Transport {
    /// One request; any HTTP status is an answer. `Err` is a network failure.
    fn get(&self, url: &str, headers: &[(&str, &str)], max_body: u64) -> Result<Reply, String>;
}

/// Redirect targets must stay on GitHub's own hosts, over https (or, with a
/// private test release server configured, on that server).
pub fn redirect_allowed(url: &str) -> bool {
    if let Some(test) = crate::test_host() {
        if host_of(url).as_deref() == Some(test.as_str()) {
            return true;
        }
    }
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', ':', '?']).next().unwrap_or("");
    host == "github.com"
        || host.ends_with(".github.com")
        || host == "githubusercontent.com"
        || host.ends_with(".githubusercontent.com")
}

/// `host[:port]` of an `http(s)://` URL.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    Some(rest.split(['/', '?']).next().unwrap_or("").to_ascii_lowercase())
}

/// Plain `http://` is spoken only to a private test release server on this
/// machine or on a VM's host (`10.0.2.2`: QEMU user networking;
/// `192.168.122.1`: libvirt's default NAT network). It is only ever used when
/// such a server is configured locally (`CITYLIVE_UPDATE_API` or the
/// `api-override` file).
pub fn plain_http_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let hp = rest.split(['/', '?']).next().unwrap_or("");
    let host = match hp.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => hp,
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "10.0.2.2" | "192.168.122.1")
}

/// B239: a minimal HTTP/1.1 GET for the private test release server (no TLS,
/// loopback or the VM host only; see [`plain_http_allowed`]).
pub struct PlainHttp;

impl Transport for PlainHttp {
    fn get(&self, url: &str, headers: &[(&str, &str)], max_body: u64) -> Result<Reply, String> {
        use std::io::{Read, Write};
        if !plain_http_allowed(url) {
            return Err(format!("plain http refused for {url}"));
        }
        let rest = &url["http://".len()..];
        let (hp, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let addr = if hp.contains(':') { hp.to_string() } else { format!("{hp}:80") };
        let mut s = std::net::TcpStream::connect(&addr).map_err(|e| format!("connect {addr}: {e}"))?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(30))).ok();
        let mut req = format!("GET {path} HTTP/1.1\r\nHost: {hp}\r\nUser-Agent: citylive-2/{}\r\nConnection: close\r\n", crate::VERSION);
        for (k, v) in headers {
            if k.contains(['\r', '\n']) || v.contains(['\r', '\n']) {
                return Err("bad header".into());
            }
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        s.take(max_body + 64 * 1024).read_to_end(&mut raw).map_err(|e| e.to_string())?;
        parse_response(&raw)
    }
}

/// Split a raw HTTP/1.x answer into status, the headers we use and the body.
pub fn parse_response(raw: &[u8]) -> Result<Reply, String> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no header end")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or("bad status line")?;
    let (mut etag, mut location, mut len) = (None, None, None);
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim().to_string();
        match k.trim().to_ascii_lowercase().as_str() {
            "etag" => etag = Some(v),
            "location" => location = Some(v),
            "content-length" => len = v.parse::<usize>().ok(),
            "transfer-encoding" if v.eq_ignore_ascii_case("chunked") => return Err("chunked answers are not supported".into()),
            _ => {}
        }
    }
    let body = raw[end + 4..].to_vec();
    if let Some(n) = len {
        if status == 200 && body.len() != n {
            return Err(format!("truncated download ({} of {n} bytes)", body.len()));
        }
    }
    Ok(Reply { status, etag, location, body })
}

/// GET that follows up to five redirects (release downloads redirect to a
/// storage host).
pub fn get_following(
    t: &dyn Transport,
    url: &str,
    headers: &[(&str, &str)],
    max_body: u64,
) -> Result<Reply, String> {
    let mut url = url.to_string();
    for _ in 0..6 {
        let r = t.get(&url, headers, max_body)?;
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
            let next = r.location.ok_or("redirect without a location")?;
            if !redirect_allowed(&next) {
                return Err(format!("redirect to a foreign host refused: {next}"));
            }
            url = next;
            continue;
        }
        return Ok(r);
    }
    Err("too many redirects".into())
}

/// The real thing: the pure-Rust HTTPS client shared with the weather lookup.
#[cfg(feature = "net")]
pub struct HttpsTransport(world::UreqClient);

#[cfg(feature = "net")]
impl HttpsTransport {
    pub fn new() -> Self {
        Self(world::UreqClient::new())
    }
}

#[cfg(feature = "net")]
impl Default for HttpsTransport {
    fn default() -> Self {
        Self::new()
    }
}

/// HTTPS for everything, plain HTTP for a configured private test server.
#[cfg(feature = "net")]
pub struct AutoTransport(HttpsTransport);

#[cfg(feature = "net")]
impl AutoTransport {
    pub fn new() -> Self {
        Self(HttpsTransport::new())
    }
}

#[cfg(feature = "net")]
impl Default for AutoTransport {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "net")]
impl Transport for AutoTransport {
    fn get(&self, url: &str, headers: &[(&str, &str)], max_body: u64) -> Result<Reply, String> {
        if url.starts_with("http://") {
            PlainHttp.get(url, headers, max_body)
        } else {
            self.0.get(url, headers, max_body)
        }
    }
}

#[cfg(feature = "net")]
impl Transport for HttpsTransport {
    fn get(&self, url: &str, headers: &[(&str, &str)], max_body: u64) -> Result<Reply, String> {
        let r = self.0.request(url, headers, max_body).map_err(|e| e.to_string())?;
        if let Some(len) = r.header("content-length").and_then(|v| v.parse::<usize>().ok()) {
            if r.status == 200 && len != r.body.len() {
                return Err(format!("truncated download ({} of {len} bytes)", r.body.len()));
            }
        }
        Ok(Reply {
            status: r.status,
            etag: r.header("etag").map(str::to_string),
            location: r.header("location").map(str::to_string),
            body: r.body,
        })
    }
}
