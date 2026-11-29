//! The four live sources: their URLs, their formats and how each becomes a
//! [`Sign`]. All four are public and keyless, and each one's licence is in the
//! string the sign carries (and in the README's privacy table).
//!
//! | Country | Source | Format | Licence |
//! |---|---|---|---|
//! | US | EIA weekly retail gasoline prices | two HTML tables | US government work, public domain |
//! | EU-27 | European Commission Weekly Oil Bulletin | the bulletin page, then one XLSX | © European Union, CC BY 4.0 |
//! | UK | UK government weekly road fuel prices | one CSV, found on the statistics page | Open Government Licence v3.0 |
//! | CA | Natural Resources Canada averages by city | one HTML table per grade | Government of Canada, non-commercial reproduction |
//!
//! Nothing here reads a commercial site: every URL is a government or
//! inter-governmental publisher's own file, and every parse is against a saved
//! copy in `fixtures/` (no network in tests).

use crate::country::{Country, SourceKind};
use crate::{Fetch, Place, Sign};

// ------------------------------------------------------------------- helpers

/// The index of `pat` in `s` at or after `from`.
fn find_from(s: &str, pat: &str, from: usize) -> Option<usize> {
    if from > s.len() {
        return None;
    }
    s.get(from..).and_then(|t| t.find(pat)).map(|i| i + from)
}

/// The value of the next attribute `name="…"`: `(index, value)`.
fn attr<'a>(s: &'a str, name: &str, from: usize) -> Option<(usize, &'a str)> {
    let open = format!("{name}=\"");
    let o = find_from(s, &open, from)?;
    let start = o + open.len();
    let end = find_from(s, "\"", start)?;
    Some((o, s[start..end].trim()))
}

/// The next cell that starts with `open`: everything between the `>` that ends
/// that tag and `close` (tags intact), plus the attribute tail between `open`
/// and `>`. Returns `(index, tail, body)`. `open` may or may not include the
/// `>` itself.
fn cell<'a>(s: &'a str, open: &str, from: usize, close: &str) -> Option<(usize, &'a str, &'a str)> {
    let o = find_from(s, open, from)?;
    let after = o + open.len();
    let (tail_end, body_start) = if open.ends_with('>') {
        (after, after)
    } else {
        let gt = find_from(s, ">", after)?;
        (gt, gt + 1)
    };
    let c = find_from(s, close, body_start)?;
    Some((o, s[after..tail_end].trim(), s[body_start..c].trim()))
}

/// All cells starting with `open`, as `(tail, body)`.
fn cells<'a>(s: &'a str, open: &str, close: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some((o, tail, body)) = cell(s, open, at, close) {
        out.push((tail, body));
        at = o + open.len();
    }
    out
}

/// Tags removed and whitespace squeezed: `<B>U.S.<B>` → `U.S.`.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The digits at the start of a tail like `1" headers="header1"`.
fn leading_digits(s: &str) -> String {
    s.chars().take_while(|c| c.is_ascii_digit()).collect()
}

/// `%20` and friends back to text (the bulletin's file names are encoded).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `11/16/26` → `2026-11-16` (the EIA's column header).
fn mdy_to_iso(s: &str) -> Option<String> {
    let p: Vec<&str> = s.split('/').collect();
    if p.len() != 3 {
        return None;
    }
    let (m, d, y) = (p[0].trim().parse::<u32>().ok()?, p[1].trim().parse::<u32>().ok()?, p[2].trim());
    let year: u32 = if y.len() <= 2 { 2000 + y.parse::<u32>().ok()? } else { y.parse::<u32>().ok()? };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(format!("{year:04}-{m:02}-{d:02}"))
}

/// `16/11/2026` → `2026-11-16` (the UK CSV's date column).
fn dmy_to_iso(s: &str) -> Option<String> {
    let p: Vec<&str> = s.split('/').collect();
    if p.len() != 3 {
        return None;
    }
    let (d, m, y) = (p[0].trim().parse::<u32>().ok()?, p[1].trim().parse::<u32>().ok()?, p[2].trim().parse::<u32>().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// The UTC calendar date of `now` (unix seconds), as `(year, month, day)`.
/// Days are counted from 1970-01-01 with the usual 400-year cycle so the year
/// boundary is exact (a fetch on 31 December asks for the right year).
fn utc_ymd(now: i64) -> (i64, u32, u32) {
    let z = now.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((yoe + era * 400 + i64::from(m <= 2)) as i64, m, d)
}

/// An Excel serial date (the 1900 system, day 0 = 1899-12-30) to `YYYY-MM-DD`.
fn excel_to_iso(serial: u64) -> Option<String> {
    if serial < 1 {
        return None;
    }
    let days = serial as i64 - 25569; // 1970-01-01 as a serial
    let secs = days * 86400;
    let (y, m, d) = utc_ymd(secs);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// The finished sign from a source's two numbers.
fn sign(c: &Country, prices: [f64; 2], date: String, area: &str, source: &str) -> Sign {
    Sign {
        grades: [c.grades[0].to_string(), c.grades[1].to_string()],
        prices,
        symbol: c.symbol,
        decimals: c.decimals,
        tenths: c.tenths,
        currency: c.currency.to_string(),
        unit: c.unit,
        date,
        area: area.to_string(),
        source: source.to_string(),
        country: c.iso2.to_string(),
    }
}

// ------------------------------------------------------------------- fetch

/// Fetch and parse the source this country uses.
pub fn fetch_sign(f: &dyn Fetch, place: &Place, c: &Country, now: i64) -> Result<Sign, String> {
    match c.source {
        SourceKind::Eia => eia_sign(f, place, c),
        SourceKind::Eu => eu_sign(f, place, c),
        SourceKind::Uk => uk_sign(f, place, c),
        SourceKind::Ca => ca_sign(f, place, c, now),
        SourceKind::Bundled => Err(format!("{} has no live source", c.name)),
    }
}

// ----------------------------------------------------------------------- US

/// The EIA's weekly tables: regular (US, PADDs, states and cities) and premium
/// (the same breakdown), each with the last six Mondays.
const EIA_REGULAR: &str = "https://www.eia.gov/dnav/pet/pet_pri_gnd_a_epmr_pte_dpgal_w.htm";
const EIA_PREMIUM: &str = "https://www.eia.gov/dnav/pet/pet_pri_gnd_a_epmp_pte_dpgal_w.htm";

/// One EIA area table: the week and each area's price.
#[derive(Debug, Clone, PartialEq)]
pub struct EiaTable {
    pub date: String,
    pub rows: Vec<(String, f64)>,
}

impl EiaTable {
    pub fn get(&self, area: &str) -> Option<f64> {
        self.rows
            .iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(area))
            .map(|(_, v)| *v)
    }
}

/// Parse one EIA weekly table. The rows are `<tr class="DataRow">` cells:
/// the area name, then six weekly values with the newest last.
pub fn parse_eia(html: &str) -> Result<EiaTable, String> {
    // The last week column is the week the whole table reports.
    let mut date = String::new();
    let mut at = 0;
    while let Some((o, _, b)) = cell(html, "<th class=\"Series5\">", at, "</th>") {
        at = o + 1;
        if let Some(d) = mdy_to_iso(strip_tags(b).as_str()) {
            date = d;
        }
    }
    if date.is_empty() {
        return Err("EIA: no week column".into());
    }
    // Rows run one after another; each starts with its area name and holds a
    // nested table (the name cell), so a row ends where the next one starts
    // rather than at the first `</tr>`.
    let mut starts = Vec::new();
    let mut at = 0;
    while let Some(o) = find_from(html, "class=\"DataRow\"", at) {
        starts.push(o);
        at = o + 1;
    }
    let mut rows = Vec::new();
    for (i, &o) in starts.iter().enumerate() {
        let body = &html[o..starts.get(i + 1).copied().unwrap_or(html.len())];
        // Some of these rows are the "States" and "Cities" section headings,
        // which have no name cell and no prices: they are not areas.
        let Some((_, _, name)) = cell(body, "class=\"DataStub1\"", 0, "</td>") else {
            continue;
        };
        let area = strip_tags(name);
        if area.is_empty() {
            continue;
        }
        // Newest value last: five `DataB` cells then the `Current2` one.
        let mut value = None;
        for (_, v) in cells(body, "class=\"DataB\"", "</td>") {
            if let Some(x) = num(&strip_tags(v)) {
                value = Some(x);
            }
        }
        for (_, v) in cells(body, "class=\"Current2\"", "</td>") {
            if let Some(x) = num(&strip_tags(v)) {
                value = Some(x);
            }
        }
        if let Some(v) = value {
            rows.push((area, v));
        }
    }
    if rows.is_empty() {
        return Err("EIA: no price rows".into());
    }
    Ok(EiaTable { date, rows })
}

/// The cities the EIA prices weekly, as the name the user's city has and the
/// name the table uses.
const US_CITIES: &[(&str, &str)] = &[
    ("boston", "Boston"),
    ("chicago", "Chicago"),
    ("cleveland", "Cleveland"),
    ("denver", "Denver"),
    ("houston", "Houston"),
    ("los angeles", "Los Angeles"),
    ("la", "Los Angeles"),
    ("miami", "Miami"),
    ("new york", "New York City"),
    ("new york city", "New York City"),
    ("nyc", "New York City"),
    ("san francisco", "San Francisco"),
    ("sf", "San Francisco"),
    ("seattle", "Seattle"),
];

/// The states, with their two-letter code and the EIA area whose price applies:
/// the state itself where the EIA publishes one weekly, otherwise the PADD (or
/// the PADD's sub-area) it sits in. All 50 states and DC.
const US_STATES: &[(&str, &str, &str)] = &[
    ("Alabama", "AL", "Gulf Coast (PADD 3)"),
    ("Alaska", "AK", "West Coast (PADD 5)"),
    ("Arizona", "AZ", "West Coast (PADD 5)"),
    ("Arkansas", "AR", "Gulf Coast (PADD 3)"),
    ("California", "CA", "California"),
    ("Colorado", "CO", "Colorado"),
    ("Connecticut", "CT", "New England (PADD 1A)"),
    ("Delaware", "DE", "Lower Atlantic (PADD 1C)"),
    ("District of Columbia", "DC", "Lower Atlantic (PADD 1C)"),
    ("Florida", "FL", "Florida"),
    ("Georgia", "GA", "Lower Atlantic (PADD 1C)"),
    ("Hawaii", "HI", "West Coast (PADD 5)"),
    ("Idaho", "ID", "Rocky Mountain (PADD 4)"),
    ("Illinois", "IL", "Midwest (PADD 2)"),
    ("Indiana", "IN", "Midwest (PADD 2)"),
    ("Iowa", "IA", "Midwest (PADD 2)"),
    ("Kansas", "KS", "Midwest (PADD 2)"),
    ("Kentucky", "KY", "Midwest (PADD 2)"),
    ("Louisiana", "LA", "Gulf Coast (PADD 3)"),
    ("Maine", "ME", "New England (PADD 1A)"),
    ("Maryland", "MD", "Lower Atlantic (PADD 1C)"),
    ("Massachusetts", "MA", "Massachusetts"),
    ("Michigan", "MI", "Midwest (PADD 2)"),
    ("Minnesota", "MN", "Minnesota"),
    ("Mississippi", "MS", "Gulf Coast (PADD 3)"),
    ("Missouri", "MO", "Midwest (PADD 2)"),
    ("Montana", "MT", "Rocky Mountain (PADD 4)"),
    ("Nebraska", "NE", "Midwest (PADD 2)"),
    ("Nevada", "NV", "West Coast (PADD 5)"),
    ("New Hampshire", "NH", "New England (PADD 1A)"),
    ("New Jersey", "NJ", "Central Atlantic (PADD 1B)"),
    ("New Mexico", "NM", "Gulf Coast (PADD 3)"),
    ("New York", "NY", "New York"),
    ("North Carolina", "NC", "Lower Atlantic (PADD 1C)"),
    ("North Dakota", "ND", "Midwest (PADD 2)"),
    ("Ohio", "OH", "Ohio"),
    ("Oklahoma", "OK", "Midwest (PADD 2)"),
    ("Oregon", "OR", "West Coast (PADD 5)"),
    ("Pennsylvania", "PA", "Central Atlantic (PADD 1B)"),
    ("Rhode Island", "RI", "New England (PADD 1A)"),
    ("South Carolina", "SC", "Lower Atlantic (PADD 1C)"),
    ("South Dakota", "SD", "Midwest (PADD 2)"),
    ("Tennessee", "TN", "Midwest (PADD 2)"),
    ("Texas", "TX", "Texas"),
    ("Utah", "UT", "Rocky Mountain (PADD 4)"),
    ("Vermont", "VT", "New England (PADD 1A)"),
    ("Virginia", "VA", "Lower Atlantic (PADD 1C)"),
    ("Washington", "WA", "Washington"),
    ("West Virginia", "WV", "Lower Atlantic (PADD 1C)"),
    ("Wisconsin", "WI", "Midwest (PADD 2)"),
    ("Wyoming", "WY", "Rocky Mountain (PADD 4)"),
];

/// Which EIA area this place's price is: its city if the EIA prices one there,
/// else its state (a weekly state price where the EIA publishes one, otherwise
/// the PADD), else the country as a whole.
pub fn us_area(place: &Place) -> &'static str {
    if let Some(city) = place.city_name() {
        let c = city.to_ascii_lowercase();
        if let Some((_, area)) = US_CITIES.iter().find(|(n, _)| *n == c) {
            return area;
        }
    }
    if let Some(region) = place.region_name() {
        let r = region;
        if let Some((_, _, area)) = US_STATES
            .iter()
            .find(|(name, code, _)| name.eq_ignore_ascii_case(r) || code.eq_ignore_ascii_case(r))
        {
            return area;
        }
    }
    "U.S."
}

fn eia_sign(f: &dyn Fetch, place: &Place, c: &Country) -> Result<Sign, String> {
    let regular = parse_eia(&f.get_text(EIA_REGULAR)?)?;
    let premium = parse_eia(&f.get_text(EIA_PREMIUM)?)?;
    // Both tables are the same week; take whichever the newer header says.
    let date = std::cmp::max(regular.date.clone(), premium.date.clone());
    let mut area = us_area(place);
    let mut r = regular.get(area);
    let mut p = premium.get(area);
    if r.is_none() || p.is_none() {
        // A city or state one of the two tables does not carry: the country.
        area = "U.S.";
        r = r.or_else(|| regular.get(area));
        p = p.or_else(|| premium.get(area));
    }
    let (r, p) = (
        r.ok_or_else(|| "EIA: no US regular price".to_string())?,
        p.ok_or_else(|| "EIA: no US premium price".to_string())?,
    );
    Ok(sign(
        c,
        [r, p],
        date,
        area,
        &format!(
            "US Energy Information Administration, weekly retail gasoline prices, {area} — \
             US government work, public domain ({EIA_REGULAR})"
        ),
    ))
}

// ----------------------------------------------------------------------- EU

/// The bulletin's own page: we read it to find this week's workbook link (the
/// download URL is a per-upload id, the file name is not).
const EU_PAGE: &str = "https://energy.ec.europa.eu/data-and-analysis/weekly-oil-bulletin_en";

/// Find the newest "Weekly prices with Taxes" workbook on the bulletin page.
pub fn find_eu_workbook(page: &str) -> Option<String> {
    let mut at = 0;
    let mut best: Option<(String, String)> = None;
    while let Some((o, value)) = attr(page, "href", at) {
        at = o + 1;
        if !value.ends_with(".xlsx") {
            continue;
        }
        let decoded = percent_decode(value);
        if !decoded.to_ascii_lowercase().contains("prices with taxes") {
            continue;
        }
        // The file name ends with the week it carries: `... - 2026-09-21.xlsx`.
        let stem = decoded.trim_end_matches(".xlsx");
        let stamp = stem
            .split_whitespace()
            .filter(|w| w.len() == 11 && w.chars().filter(|c| *c == '-').count() == 2)
            .next_back()
            .unwrap_or("")
            .to_string();
        if best.as_ref().is_none_or(|(s, _)| stamp > *s) {
            best = Some((stamp, value.to_string()));
        }
    }
    let (_, href) = best?;
    Some(if href.starts_with("http") {
        href
    } else {
        format!("https://energy.ec.europa.eu{href}")
    })
}

fn eu_sign(f: &dyn Fetch, _place: &Place, c: &Country) -> Result<Sign, String> {
    let page = f.get_text(EU_PAGE)?;
    let href = find_eu_workbook(&page).ok_or("EU: no weekly prices workbook on the bulletin page")?;
    let bytes = f.get_bytes(&href)?;
    let (date, rows) = parse_eu_workbook(&bytes)?;
    let (s95, diesel) = rows
        .iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(c.name))
        .map(|(_, a, b)| (*a, *b))
        .ok_or_else(|| format!("EU: {} not in the bulletin", c.name))?;
    Ok(sign(
        c,
        [s95 / 1000.0, diesel / 1000.0],
        date,
        c.name,
        &format!(
            "European Commission Weekly Oil Bulletin, {} — © European Union, CC BY 4.0 ({EU_PAGE})",
            c.name
        ),
    ))
}

/// The workbook's first sheet and shared strings, unzipped.
pub fn parse_eu_workbook(bytes: &[u8]) -> Result<(String, Vec<(String, f64, f64)>), String> {
    let sheet = zip_entry(bytes, "xl/worksheets/sheet1.xml")?;
    let shared = zip_entry(bytes, "xl/sharedStrings.xml")?;
    let sheet = String::from_utf8_lossy(&sheet).into_owned();
    let shared = String::from_utf8_lossy(&shared).into_owned();
    let strings = shared_strings(&shared);
    let rows = sheet_rows(&sheet, &strings);

    // Row 1: `in EUR | Euro-super 95 (I) | Gas oil … (I)`. Row 2: the week's
    // Excel serial in column A. Rows 3…: a country and its two prices per 1000 l.
    let mut date = String::new();
    let mut out: Vec<(String, f64, f64)> = Vec::new();
    for row in &rows {
        let col = |letter: &str| {
            row.iter()
                .find(|(c, _)| c == letter)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let a = col("A");
        let b = col("B");
        let c = col("C");
        if date.is_empty() && !a.is_empty() && b == "1000 l" {
            if let Ok(v) = a.parse::<u64>() {
                if let Some(d) = excel_to_iso(v) {
                    date = d;
                }
            }
            continue;
        }
        if b.is_empty() || c.is_empty() || date.is_empty() {
            continue;
        }
        if let (Some(x), Some(y)) = (num(&b), num(&c)) {
            out.push((a, x, y));
        }
    }
    if date.is_empty() {
        return Err("EU: no week in the workbook".into());
    }
    if out.is_empty() {
        return Err("EU: no country rows in the workbook".into());
    }
    Ok((date, out))
}

/// The workbook's shared strings (`<si>` → text, rich runs joined).
fn shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some((o, _, body)) = cell(xml, "<si>", at, "</si>") {
        at = o + 4;
        let mut text = String::new();
        let mut inner = 0;
        while let Some((i, _, t)) = cell(body, "<t", inner, "</t>") {
            inner = i + 3;
            text.push_str(&xml_unescape(t));
        }
        out.push(text);
    }
    out
}

/// Every `<row>` of a sheet, as its non-empty cells `(column, value)`, with
/// shared-string indices resolved.
fn sheet_rows(xml: &str, strings: &[String]) -> Vec<Vec<(String, String)>> {
    let mut rows = Vec::new();
    let mut at = 0;
    while let Some((o, _, body)) = cell(xml, "<row ", at, "</row>") {
        at = o + 5;
        let mut cells_out: Vec<(String, String)> = Vec::new();
        let mut inner = 0;
        while let Some((i, attrs, value)) = cell(body, "<c ", inner, "</c>") {
            inner = i + 3;
            // The cell's own attributes (`r="A12" t="s"`) come back as the
            // tail; `r` gives the column, `t` says the value is a shared-string
            // index, and the rest is a plain number.
            let Some((_, rattr)) = attr(attrs, "r", 0) else { continue };
            let col: String = rattr.chars().take_while(|ch| ch.is_ascii_alphabetic()).collect();
            if col.is_empty() {
                continue;
            }
            let is_text = attr(attrs, "t", 0).map(|(_, v)| v) == Some("s");
            let raw = cell(value, "<v>", 0, "</v>").map(|(_, _, v)| v).unwrap_or_default();
            if raw.is_empty() {
                continue;
            }
            let value = if is_text {
                raw.parse::<usize>()
                    .ok()
                    .and_then(|i| strings.get(i))
                    .cloned()
                    .unwrap_or_default()
            } else {
                raw.to_string()
            };
            cells_out.push((col, value));
        }
        if !cells_out.is_empty() {
            rows.push(cells_out);
        }
    }
    rows
}

/// The XML entities that show up in the workbook.
fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = tail.find(';').filter(|e| *e <= 8).unwrap_or(0);
        let entity = &tail[..=end];
        match entity {
            "&amp;" => out.push('&'),
            "&lt;" => out.push('<'),
            "&gt;" => out.push('>'),
            "&quot;" => out.push('"'),
            "&apos;" => out.push('\''),
            _ => out.push_str(entity),
        }
        rest = &tail[entity.len()..];
    }
    out.push_str(rest);
    out
}

/// One file out of a ZIP (the XLSX container): the central directory says
/// where each entry starts and how long its deflated body is, so a stored or
/// deflated entry both work.
fn zip_entry(bytes: &[u8], want: &str) -> Result<Vec<u8>, String> {
    const EOCD: &[u8] = b"PK\x05\x06";
    // The end-of-central-directory record is in the last 64 KB + 22 bytes.
    let from = bytes.len().saturating_sub(66_000);
    let mut eocd_at = None;
    for i in (from..bytes.len().saturating_sub(21)).rev() {
        if &bytes[i..i + 4] == EOCD {
            eocd_at = Some(i);
            break;
        }
    }
    let eocd_at = eocd_at.ok_or_else(|| "xlsx: not a zip file".to_string())?;
    let u16_at = |i: usize| -> Result<u16, String> {
        bytes
            .get(i..i + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| "xlsx: truncated".to_string())
    };
    let u32_at = |i: usize| -> Result<u32, String> {
        bytes
            .get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "xlsx: truncated".to_string())
    };
    let count = u16_at(eocd_at + 10)? as usize;
    let mut p = u32_at(eocd_at + 16)? as usize;
    for _ in 0..count {
        if bytes.get(p..p + 4) != Some(b"PK\x01\x02".as_ref()) {
            return Err("xlsx: bad central directory".into());
        }
        let method = u16_at(p + 10)?;
        let comp = u32_at(p + 20)? as usize;
        let name_len = u16_at(p + 28)? as usize;
        let extra_len = u16_at(p + 30)? as usize;
        let comment_len = u16_at(p + 32)? as usize;
        let local = u32_at(p + 42)? as usize;
        let name = bytes
            .get(p + 46..p + 46 + name_len)
            .ok_or_else(|| "xlsx: truncated entry".to_string())?;
        if name == want.as_bytes() {
            if bytes.get(local..local + 4) != Some(b"PK\x03\x04".as_ref()) {
                return Err("xlsx: bad local header".into());
            }
            let l_name = u16_at(local + 26)? as usize;
            let l_extra = u16_at(local + 28)? as usize;
            let start = local + 30 + l_name + l_extra;
            let body = bytes
                .get(start..start + comp)
                .ok_or_else(|| "xlsx: truncated data".to_string())?;
            return inflate(method, body);
        }
        p += 46 + name_len + extra_len + comment_len;
    }
    Err(format!("xlsx: no {want}"))
}

/// Decompress one ZIP entry: method 0 is stored, 8 is deflate.
fn inflate(method: u16, body: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    match method {
        0 => Ok(body.to_vec()),
        8 => {
            // A sheet is kilobytes; the cap is here so a file that claims to
            // be one cannot fill the heap on the way out.
            let mut out = Vec::new();
            flate2::read::DeflateDecoder::new(body)
                .take(8 << 20)
                .read_to_end(&mut out)
                .map_err(|e| format!("xlsx: inflate: {e}"))?;
            Ok(out)
        }
        m => Err(format!("xlsx: unsupported compression {m}")),
    }
}

// ----------------------------------------------------------------------- UK

/// The statistics collection; its page carries the CSV link for the current
/// series (`CSV__2018_-__.csv`).
const UK_STATS: &str = "https://www.gov.uk/government/statistics/weekly-road-fuel-prices";

/// The current CSV's URL on that page: the 2018-onwards series, absolute if
/// the page gives one (the `csv-preview` link is an HTML viewer, not a file).
pub fn find_uk_csv(page: &str) -> Option<String> {
    let mut at = 0;
    let mut plain = None;
    while let Some((o, value)) = attr(page, "href", at) {
        at = o + 1;
        if !value.to_ascii_lowercase().ends_with(".csv") {
            continue;
        }
        if !percent_decode(value).to_ascii_lowercase().contains("2018") {
            continue;
        }
        let url = if value.starts_with("http") {
            value.to_string()
        } else {
            format!("https://www.gov.uk{value}")
        };
        // The `csv-preview` link is an HTML viewer; the assets host serves the file.
        if value.starts_with("https://assets.publishing.service.gov.uk") {
            return Some(url);
        }
        plain = Some(url);
    }
    plain
}

fn uk_sign(f: &dyn Fetch, _place: &Place, c: &Country) -> Result<Sign, String> {
    let page = f.get_text(UK_STATS)?;
    let href = find_uk_csv(&page).ok_or("UK: no weekly fuel CSV on the statistics page")?;
    let csv = f.get_text(&href)?;
    let (date, petrol, diesel) = parse_uk_csv(&csv)?;
    Ok(sign(
        c,
        [petrol, diesel],
        date,
        c.name,
        &format!(
            "UK government weekly road fuel prices, United Kingdom — \
             Open Government Licence v3.0 ({UK_STATS})"
        ),
    ))
}

/// The UK CSV: a header, then `dd/mm/yyyy,unleaded pence,diesel pence,…`.
/// The last data row is the current week; prices are pence per litre.
pub fn parse_uk_csv(text: &str) -> Result<(String, f64, f64), String> {
    for line in text.lines().rev() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let cells: Vec<&str> = line.split(',').collect();
        if cells.len() < 3 {
            continue;
        }
        let (Some(date), Ok(petrol), Ok(diesel)) = (
            dmy_to_iso(cells[0].trim()),
            cells[1].trim().parse::<f64>(),
            cells[2].trim().parse::<f64>(),
        ) else {
            continue;
        };
        if !petrol.is_finite() || !diesel.is_finite() {
            continue;
        }
        return Ok((date, petrol / 100.0, diesel / 100.0));
    }
    Err("UK: no data rows in the CSV".into())
}

// ---------------------------------------------------------------------- CA

/// Natural Resources Canada's page: one table per grade and year. `productID`
/// 1 is regular gasoline, 3 is premium.
const CA_PAGE: &str = "https://www2.nrcan.gc.ca/eneene/sources/pripri/prices_bycity_e.cfm";
const CA_REGULAR: u32 = 1;
const CA_PREMIUM: u32 = 3;

/// One Canadian table: the newest day and each place's price in cents a litre.
#[derive(Debug, Clone, PartialEq)]
pub struct CaTable {
    pub date: String,
    pub places: Vec<(String, f64)>,
}

impl CaTable {
    pub fn get(&self, place: &str) -> Option<f64> {
        self.places
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(place))
            .map(|(_, v)| *v)
    }
}

/// Parse the `pricesTable` of one page. The header names the places (Canada
/// plus three cities by default), the rows run one day each, and the price
/// cells are the ones whose `headers` say `header4_<n>_1`.
pub fn parse_canada(html: &str) -> Result<CaTable, String> {
    let start = find_from(html, "id=\"pricesTable\"", 0).ok_or("Canada: no prices table")?;
    let end = find_from(html, "</table>", start).ok_or("Canada: table not closed")?;
    let table = &html[start..end];

    let mut places: Vec<(usize, String)> = Vec::new();
    for (tail, body) in cells(table, "id=\"header3_", "</th>") {
        let n: usize = leading_digits(tail).parse().unwrap_or(0);
        places.push((n, strip_tags(body)));
    }
    if places.is_empty() {
        return Err("Canada: no place columns".into());
    }

    // One data row per day, each starting with its date; the newest day wins
    // (ISO dates sort as written).
    let mut starts = Vec::new();
    let mut at = 0;
    while let Some(o) = find_from(table, "headers=\"headerDate", at) {
        starts.push(o);
        at = o + 1;
    }
    let mut best: Option<(String, Vec<f64>)> = None;
    for (i, &o) in starts.iter().enumerate() {
        let row = &table[o..starts.get(i + 1).copied().unwrap_or(table.len())];
        let Some((_, _, date_body)) = cell(row, "headers=\"headerDate", 0, "</td>") else {
            continue;
        };
        let date = strip_tags(date_body);
        if date.len() != 10 {
            continue;
        }
        let mut prices = vec![f64::NAN; places.len()];
        let mut inner = 0;
        while let Some((p, tail, body)) = cell(row, "headers=\"header4_", inner, "</td>") {
            inner = p + 1;
            let Some(idx) = leading_digits(tail).parse::<usize>().ok() else {
                continue;
            };
            if let Some(slot) = prices.get_mut(idx.saturating_sub(1))
                && let Some(v) = num(body)
            {
                *slot = v;
            }
        }
        if best.as_ref().is_none_or(|(d, _)| &date > d) {
            best = Some((date, prices));
        }
    }
    let (date, prices) = best.ok_or("Canada: no dated rows")?;
    let mut out = Vec::new();
    for (i, (_, name)) in places.iter().enumerate() {
        if let Some(v) = prices.get(i)
            && v.is_finite()
        {
            out.push((name.clone(), v / 100.0));
        }
    }
    if out.is_empty() {
        return Err("Canada: no prices".into());
    }
    Ok(CaTable { date, places: out })
}

fn ca_sign(f: &dyn Fetch, place: &Place, c: &Country, now: i64) -> Result<Sign, String> {
    let (year, _, _) = utc_ymd(now);
    let fetch = |product: u32| -> Result<CaTable, String> {
        let url = format!("{CA_PAGE}?priceYear={year}&productID={product}");
        parse_canada(&f.get_text(&url)?)
    };
    let regular = fetch(CA_REGULAR)?;
    let premium = fetch(CA_PREMIUM)?;
    // The newest of the two tables is the current day; both are this week's.
    let date = std::cmp::max(regular.date.clone(), premium.date.clone());
    let city = place.city_name().unwrap_or("");
    let pick = |t: &CaTable| -> Option<f64> {
        if !city.is_empty() {
            if let Some(v) = t.get(city) {
                return Some(v);
            }
        }
        t.get("Canada")
    };
    let r = pick(&regular).ok_or_else(|| "Canada: no national price".to_string())?;
    let p = pick(&premium).ok_or_else(|| "Canada: no national premium price".to_string())?;
    let area = if !city.is_empty() && regular.get(city).is_some() { city } else { "Canada" };
    Ok(sign(
        c,
        [r, p],
        date,
        area,
        &format!(
            "Natural Resources Canada, daily average retail prices, {area} — \
             Government of Canada non-commercial reproduction ({CA_PAGE})"
        ),
    ))
}

// ------------------------------------------------------------------- export

/// The live sources, for the README's privacy table: host, what for, what the
/// request carries. Nothing but the URL is sent — no query, no account, no
/// identifier.
pub const SOURCES: &[(&str, &str, &str)] = &[
    (
        "www.eia.gov",
        "US weekly gasoline prices for the station signs",
        "only which weekly table is opened; no query string",
    ),
    (
        "energy.ec.europa.eu",
        "EU Weekly Oil Bulletin prices for the station signs",
        "only which page and workbook are opened; no query string",
    ),
    (
        "www.gov.uk, assets.publishing.service.gov.uk",
        "UK weekly road fuel prices for the station signs",
        "only which statistics page and CSV are opened; no query string",
    ),
    (
        "www2.nrcan.gc.ca",
        "Canadian fuel price averages for the station signs",
        "the selected year and grade in the query string; no personal data",
    ),
];
