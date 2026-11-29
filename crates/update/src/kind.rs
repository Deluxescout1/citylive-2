//! B239: how this copy was installed decides how it is updated.
//!
//! * **Self-updating:** the per-user Linux install (`install.sh`, under
//!   `~/.local/share/citylive-2`) and the Windows per-user installer (an
//!   `Uninstall.exe` beside the program). These download, verify and install
//!   new releases themselves.
//! * **Package:** a `.deb`, `.rpm` or AUR (pacman) install under `/usr` or
//!   `/opt`. The program never modifies files the package manager owns; it
//!   shows "vX is available: update with your package manager" and the
//!   command for that distribution.
//! * **Portable:** an unpacked tarball or the Windows zip run in place. It
//!   says a new version is available and where to get it.
//! * **Dev:** a build in a source tree. No updates.

use std::path::Path;

/// The package manager that owns a system-wide install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pkg {
    Deb,
    Rpm,
    Pacman,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    SelfUpdating,
    Package(Pkg),
    Portable,
    Dev,
}

/// The releases page, for copies that cannot install an update themselves.
pub const RELEASES_URL: &str = "https://github.com/Deluxescout1/citylive-2/releases";

impl Kind {
    pub fn self_updating(self) -> bool {
        self == Kind::SelfUpdating
    }

    /// What the user should do to get version `v` (copies that do not update
    /// themselves). `os` is the `ID`/`ID_LIKE` text from `/etc/os-release`.
    pub fn how_to_update(self, os: &str) -> String {
        match self {
            Kind::Package(p) => format!("update with your package manager: {}", upgrade_command(p, os)),
            Kind::Portable => format!("download it from {RELEASES_URL}"),
            Kind::SelfUpdating => "it installs itself".into(),
            Kind::Dev => "this is a development build; rebuild from the source tree".into(),
        }
    }
}

/// The one command that upgrades the package on this distribution.
pub fn upgrade_command(p: Pkg, os: &str) -> String {
    let os = os.to_ascii_lowercase();
    match p {
        Pkg::Deb => "sudo apt update && sudo apt install --only-upgrade citylive-2".into(),
        Pkg::Rpm if os.contains("suse") => "sudo zypper refresh && sudo zypper update citylive-2".into(),
        Pkg::Rpm => "sudo dnf upgrade --refresh citylive-2".into(),
        Pkg::Pacman => "yay -Syu citylive-2 (or paru -Syu, or rebuild the AUR package)".into(),
        Pkg::Other => "use the package manager that installed it".into(),
    }
}

/// Classify a program at `exe`. `user_root` is the per-user Linux install
/// folder; `windows` says the program is a Windows build; `owner` asks the
/// package managers which one owns a file. Pure, for the tests.
pub fn classify(exe: &Path, user_root: &Path, windows: bool, owner: &dyn Fn(&Path) -> Option<Pkg>) -> Kind {
    let dir = exe.parent().unwrap_or(Path::new(""));
    let in_tree = exe.components().any(|c| c.as_os_str() == "target") || dir.join("Cargo.toml").exists();
    if windows {
        if dir.join("Uninstall.exe").exists() {
            return Kind::SelfUpdating;
        }
        return if in_tree { Kind::Dev } else { Kind::Portable };
    }
    if exe.starts_with(user_root) {
        return Kind::SelfUpdating;
    }
    if exe.starts_with("/usr") || exe.starts_with("/opt") {
        return Kind::Package(owner(exe).unwrap_or(Pkg::Other));
    }
    // An unpacked release tarball: `<top>/bin/citylive-iso` beside `<top>/install.sh`.
    let top = dir.parent().unwrap_or(Path::new(""));
    if !in_tree && top.join("install.sh").is_file() && top.join("VERSION").is_file() {
        return Kind::Portable;
    }
    Kind::Dev
}

/// Ask dpkg, rpm and pacman (whichever exist) who owns `path`.
pub fn package_owner(path: &Path) -> Option<Pkg> {
    use std::process::{Command, Stdio};
    let asks: [(&str, &[&str], Pkg); 3] =
        [("dpkg", &["-S"], Pkg::Deb), ("rpm", &["-qf"], Pkg::Rpm), ("pacman", &["-Qo"], Pkg::Pacman)];
    for (cmd, args, pkg) in asks {
        let ok = Command::new(cmd)
            .args(args)
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return Some(pkg);
        }
    }
    None
}

/// `ID` and `ID_LIKE` from `/etc/os-release` (empty elsewhere).
pub fn os_ids() -> String {
    let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    text.lines()
        .filter(|l| l.starts_with("ID=") || l.starts_with("ID_LIKE="))
        .map(|l| l.split_once('=').map(|x| x.1).unwrap_or("").trim_matches('"').to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// This program's kind. `CITYLIVE_UPDATE_KIND` (`self`, `deb`, `rpm`,
/// `pacman`, `portable`, `dev`) overrides it for tests and proofs.
pub fn detect() -> Kind {
    if let Ok(v) = std::env::var("CITYLIVE_UPDATE_KIND") {
        match v.trim() {
            "self" => return Kind::SelfUpdating,
            "deb" => return Kind::Package(Pkg::Deb),
            "rpm" => return Kind::Package(Pkg::Rpm),
            "pacman" | "aur" => return Kind::Package(Pkg::Pacman),
            "portable" => return Kind::Portable,
            "dev" => return Kind::Dev,
            _ => {}
        }
    }
    let Ok(exe) = std::env::current_exe() else { return Kind::Dev };
    let exe = exe.canonicalize().unwrap_or(exe);
    #[cfg(windows)]
    let root = std::path::PathBuf::new();
    #[cfg(not(windows))]
    let root = crate::apply::install_root();
    let root = root.canonicalize().unwrap_or(root);
    classify(&exe, &root, cfg!(windows), &package_owner)
}
