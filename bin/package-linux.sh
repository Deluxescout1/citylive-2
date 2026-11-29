#!/bin/sh
# Build the Linux release files (B97, B238) into dist/:
#
#   citylive-2-<ver>-linux-x86_64.tar.gz   the per-user install (install.sh) and what the self-updater downloads
#   citylive-2_<ver>_amd64.deb             Debian/Ubuntu/Mint system-wide package
#   citylive-2-<ver>-1.x86_64.rpm          Fedora/openSUSE system-wide package
#
#   bin/package-linux.sh              # build (release, glibc 2.31 floor) and package
#   bin/package-linux.sh --skip-build # package release binaries as they are
#
# The version is the workspace version in Cargo.toml. Heavy build: runs in an 8 GB scope.
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
[ -n "$VER" ] || { echo "cannot read the version from Cargo.toml" >&2; exit 1; }
# B239: CITYLIVE_VERSION builds and packages another version number from the
# same tree (the update proof's "old" and "new" builds); DIST_DIR moves the output.
VER="${CITYLIVE_VERSION:-$VER}"
TD="${CARGO_TARGET_DIR:-target}"
OUT="${DIST_DIR:-dist}"
NAME="citylive-2-$VER-linux-x86_64"

# Prefer zig cc targeting glibc 2.31 so binaries run on Ubuntu 20.04/22.04+,
# Debian 11+, Fedora, Arch, Mint, openSUSE regardless of the build host's glibc.
ZIG_BIN="${ZIG_BIN:-}"
if [ -z "$ZIG_BIN" ]; then
    for cand in \
        "$(command -v zig 2>/dev/null || true)" \
        "$PWD/.toolchain/zig/zig" \
        "/mnt/storage/citylive-iso/scratch/distros/tools/zig/zig"; do
        if [ -n "$cand" ] && [ -x "$cand" ]; then
            ZIG_BIN="$cand"
            break
        fi
    done
fi

STAGE=$(mktemp -d "${TMPDIR:-/tmp}/citylive-2-package.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT INT TERM

REL_DIR="$TD/release"
if [ "${1:-}" != "--skip-build" ]; then
    if [ -n "$ZIG_BIN" ]; then
        cat > "$STAGE/zig-cc-glibc231" <<EOF
#!/bin/sh
exec "$ZIG_BIN" cc -target x86_64-linux-gnu.2.31 "\$@"
EOF
        chmod +x "$STAGE/zig-cc-glibc231"
        ZCACHE="${ZIG_GLOBAL_CACHE_DIR:-/mnt/storage/citylive-iso/scratch/distros/zig-cache}"
        [ -d /mnt/storage/citylive-iso ] || ZCACHE="${TMPDIR:-/tmp}/citylive-zig-cache"
        mkdir -p "$ZCACHE"
        echo "building release binaries with zig cc (glibc 2.31 floor)"
        systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -p CPUQuota=400% \
            env PATH="$PATH" CARGO_TARGET_DIR="$TD" ZIG_GLOBAL_CACHE_DIR="$ZCACHE" \
            CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$STAGE/zig-cc-glibc231" \
            cargo build --release --target x86_64-unknown-linux-gnu -p wallpaper -p settings -p present_x11 -p present_gnome
        REL_DIR="$TD/x86_64-unknown-linux-gnu/release"
    else
        echo "warning: zig not found; building against host glibc ($(ldd --version | head -n1))" >&2
        systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -p CPUQuota=400% \
            env PATH="$PATH" cargo build --release -p wallpaper -p settings -p present_x11 -p present_gnome
    fi
elif [ -x "$TD/x86_64-unknown-linux-gnu/release/citylive-iso" ]; then
    REL_DIR="$TD/x86_64-unknown-linux-gnu/release"
fi

for b in citylive-iso citylive-iso-settings citylive-iso-x11 citylive-iso-gnome; do
    [ -x "$REL_DIR/$b" ] || { echo "missing $REL_DIR/$b (build first)" >&2; exit 1; }
    if command -v objdump >/dev/null 2>&1; then
        bad=$(objdump -T "$REL_DIR/$b" | grep -oE 'GLIBC_[0-9.]+' | grep -E '^GLIBC_(2\.(3[2-9]|[4-9][0-9])|[3-9])' | sort -u || true)
        if [ -n "$bad" ]; then
            echo "error: $b requires newer glibc than 2.31 floor: $bad" >&2
            exit 1
        fi
    fi
done

T="$STAGE/$NAME"
mkdir -p "$T/bin" "$T/share" "$T/plasma/frames" "$T/gnome-extension" "$OUT"
for b in citylive-iso citylive-iso-settings citylive-iso-x11 citylive-iso-gnome; do
    install -m 755 "$REL_DIR/$b" "$T/bin/$b"
done
install -m 755 packaging/linux/citylive-2-session "$T/bin/citylive-2-session"
install -m 755 packaging/linux/citylive-2-autostart "$T/bin/citylive-2-autostart"
cp plasma/frames/CMakeLists.txt plasma/frames/cityframe.cpp plasma/frames/cityframe.h plasma/frames/build-install.sh plasma/frames/README.md "$T/plasma/frames/"
cp -R "gnome-extension/citylive-iso@citylive.org" "$T/gnome-extension/"
sh gnome-extension/make-legacy.sh "$T/gnome-extension/legacy"
cp install.sh uninstall.sh LICENSE "$T/"
cp packaging/linux/README.txt "$T/README.txt"
chmod 755 "$T/install.sh" "$T/uninstall.sh"
echo "$VER" > "$T/VERSION"
# Menu icon from the Windows icon (its largest frame), when Pillow is around.
python3 - "$T/share/citylive-2.png" <<'PY' 2>/dev/null || echo "note: no menu icon (python3 with Pillow not available)"
import sys
from PIL import Image
im = Image.open("assets/windows/citylive.ico")
sizes = sorted(im.ico.sizes()) if hasattr(im, "ico") else [im.size]
im.size = sizes[-1]
im.load()
im.convert("RGBA").resize((256, 256)).save(sys.argv[1])
PY

# Normal permissions whatever the umask (a shared machine may use 007).
normalize() { find "$1" -type d -exec chmod 755 {} +; find "$1" -type f ! -perm -u+x -exec chmod 644 {} +; find "$1" -type f -perm -u+x -exec chmod 755 {} +; }
normalize "$T"

# Reproducible-ish tarball: sorted names, fixed owner, fixed mtime from the version.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime='2026-01-01 00:00:00' \
    -C "$STAGE" -czf "$OUT/$NAME.tar.gz" "$NAME"
echo "wrote $OUT/$NAME.tar.gz ($(du -h "$OUT/$NAME.tar.gz" | cut -f1))"

# Shared system-wide tree for .deb and .rpm
SYS="$STAGE/sys"
mkdir -p "$SYS/usr/lib/citylive-2/bin" "$SYS/usr/bin" "$SYS/usr/share/applications" \
         "$SYS/usr/lib/systemd/user" "$SYS/usr/share/doc/citylive-2" "$SYS/usr/share/citylive-2" \
         "$SYS/usr/share/gnome-shell/extensions"
for b in citylive-iso citylive-iso-settings citylive-iso-x11 citylive-iso-gnome citylive-2-session; do
    install -m 755 "$T/bin/$b" "$SYS/usr/lib/citylive-2/bin/$b"
done
install -m 755 packaging/linux/citylive-2-autostart "$SYS/usr/lib/citylive-2/bin/citylive-2-autostart"
install -d "$SYS/etc/xdg/autostart"
cat > "$SYS/etc/xdg/autostart/citylive-2.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Citylive 2
Comment=Start the Citylive 2 live wallpaper if it is enabled
Exec=/usr/lib/citylive-2/bin/citylive-2-autostart
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
EOF
ln -s ../lib/citylive-2/bin/citylive-iso "$SYS/usr/bin/citylive-2"
ln -s ../lib/citylive-2/bin/citylive-iso-settings "$SYS/usr/bin/citylive-2-settings"
cp -R "$T/plasma" "$T/gnome-extension" "$SYS/usr/share/citylive-2/"
cp -R "$T/gnome-extension/citylive-iso@citylive.org" "$SYS/usr/share/gnome-shell/extensions/citylive-iso@citylive.org"
[ -f "$T/share/citylive-2.png" ] && install -D -m 644 "$T/share/citylive-2.png" "$SYS/usr/share/icons/hicolor/256x256/apps/citylive-2.png"
install -m 644 LICENSE "$SYS/usr/share/doc/citylive-2/copyright"
install -m 644 CHANGELOG.md "$SYS/usr/share/doc/citylive-2/changelog"
gzip -9n "$SYS/usr/share/doc/citylive-2/changelog"
cat > "$SYS/usr/share/applications/citylive-2-settings.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Citylive 2 Settings
Comment=Settings for the Citylive 2 live wallpaper
Exec=/usr/lib/citylive-2/bin/citylive-iso-settings
Icon=citylive-2
Terminal=false
Categories=Settings;DesktopSettings;
EOF
cat > "$SYS/usr/lib/systemd/user/citylive-2.service" <<'EOF'
[Unit]
Description=Citylive 2 live wallpaper
PartOf=graphical-session.target
After=graphical-session.target

[Service]
Type=simple
ExecStart=/usr/lib/citylive-2/bin/citylive-2-session
Restart=on-failure
RestartSec=5
Nice=10
MemoryHigh=1G

[Install]
WantedBy=graphical-session.target
EOF
normalize "$SYS"

# ------------------------------------------------------------------ .deb
D="$STAGE/deb"
mkdir -p "$D/DEBIAN"
chmod 755 "$D" "$D/DEBIAN"
cp -a "$SYS/usr" "$D/"
cat > "$D/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ]; then
    echo "Citylive 2 is installed. To run it as your wallpaper:"
    echo "    systemctl --user enable --now citylive-2.service"
    echo "GNOME: also run  gnome-extensions enable citylive-iso@citylive.org  and log out and back in."
    echo "KDE Plasma: see /usr/share/citylive-2/plasma/frames/README.md for the Plasma module."
fi
exit 0
EOF
chmod 755 "$D/DEBIAN/postinst"
SIZE=$(du -sk "$D/usr" | cut -f1)
cat > "$D/DEBIAN/control" <<EOF
Package: citylive-2
Version: $VER
Section: x11
Priority: optional
Architecture: amd64
Installed-Size: $SIZE
Maintainer: Deluxescout1 <Deluxescout1@users.noreply.github.com>
Depends: libc6 (>= 2.31)
Recommends: libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libgl1
Homepage: https://github.com/Deluxescout1/citylive-2
Description: living isometric pixel-art city as a desktop wallpaper
 Citylive 2 grows a small isometric pixel-art city on your desktop, with the
 real sun, moon, weather and seasons for your location. This package installs
 the programs system-wide; enable the user service to start it:
 systemctl --user enable --now citylive-2.service
 Installed this way it is updated by your package manager, not by the
 built-in updater (which only updates the per-user install).
EOF
dpkg-deb --root-owner-group --build "$D" "$OUT/citylive-2_${VER}_amd64.deb" >/dev/null
echo "wrote $OUT/citylive-2_${VER}_amd64.deb ($(du -h "$OUT/citylive-2_${VER}_amd64.deb" | cut -f1))"

# ------------------------------------------------------------------ .rpm
cat > "$STAGE/rpm.postin" <<'EOF'
echo "Citylive 2 is installed. To run it as your wallpaper:"
echo "    systemctl --user enable --now citylive-2.service"
echo "GNOME: also run  gnome-extensions enable citylive-iso@citylive.org  and log out and back in."
echo "KDE Plasma: see /usr/share/citylive-2/plasma/frames/README.md for the Plasma module."
EOF
python3 packaging/linux/build-rpm.py \
    --root "$SYS" \
    --out "$OUT/citylive-2-${VER}-1.x86_64.rpm" \
    --name citylive-2 \
    --version "$VER" \
    --release 1 \
    --postin "$STAGE/rpm.postin"
echo "wrote $OUT/citylive-2-${VER}-1.x86_64.rpm ($(du -h "$OUT/citylive-2-${VER}-1.x86_64.rpm" | cut -f1))"
