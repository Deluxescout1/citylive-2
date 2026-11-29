# Linux packages (B238)

All Linux files come from `bin/package-linux.sh` (into `dist/`). Nothing here is published:
the Supervisor asks the owner before any release, AUR upload or repository.

| File | For | Installs | Starts how |
|---|---|---|---|
| `citylive-2-<ver>-linux-x86_64.tar.gz` | every glibc distro; the self-updater | per user, `sh install.sh` | user service + XDG autostart entry |
| `citylive-2_<ver>_amd64.deb` | Debian, Ubuntu, Mint, Pop!_OS | system-wide, `/usr/lib/citylive-2` | `systemctl --user enable --now citylive-2` |
| `citylive-2-<ver>-1.x86_64.rpm` | Fedora, openSUSE | system-wide, same tree as the .deb | same |
| `packaging/linux/arch/PKGBUILD` | Arch (`citylive-2-bin`, the release tarball) | system-wide | same |
| `packaging/linux/arch/PKGBUILD.source` | Arch (`citylive-2`, built from the tag) | system-wide | same |
| `packaging/nix/flake.nix` | NixOS / Nix | Nix store | see `packaging/nix/README.md` |

## Binary compatibility

* **glibc floor 2.31.** The release binaries are linked with `zig cc -target x86_64-linux-gnu.2.31`
  (Ubuntu 20.04, Debian 11, RHEL 9 and newer). The packager refuses a binary that needs a newer
  symbol (`objdump -T`). Needed: `mallinfo2` (glibc 2.33) is looked up with `dlsym`, `mallopt` only
  on glibc. Libraries at run time: only libc/libm/libpthread/libdl; Wayland, X11 (pure-Rust x11rb, no
  libxcb) and GL are loaded on demand.
* **musl (Alpine, Void musl, Chimera).** The glibc tarball cannot run there. The X11 and layer-shell
  presenters build as static-pie binaries with `cargo build --release --target
  x86_64-unknown-linux-musl -p present_x11 -p wallpaper` (no code changes needed); the settings
  window (B245: plus the musl `citylive-iso` as its pipeline) and the Plasma/GNOME paths were not built for musl. A musl tarball is a packaging decision
  for the Supervisor (see H238).
* **NixOS.** Non-FHS: no `/lib64/ld-linux-x86-64.so.2`, so the tarball does not run. Use the flake
  (or `programs.nix-ld`).

## Presenter choice (install.sh, citylive-2-session)

1. KDE Plasma (Wayland or X11): the Plasma wallpaper plugin (built on the machine; needs cmake,
   make, g++ and the Qt 6 dev packages), fed by `citylive-iso --export-shm` (or `--export-frames`
   when the native QML module is missing). B245: a system package without the plugin shows the city
   on the bottom layer (the X11 presenter on Plasma X11) and offers `--install-plasma` with a
   notification (`CITYLIVE_INSTALL_PLASMA=yes|no` answers it).
2. GNOME (Wayland): the GNOME Shell extension + `citylive-iso-gnome`. GNOME 45+ loads
   the ES-module extension; GNOME 42-44 (Ubuntu 22.04, Debian 12) get the legacy form generated
   by `gnome-extension/make-legacy.sh`. GNOME only loads a new extension at the next login.
   GNOME on Xorg uses `citylive-iso-x11`.
3. Any other X11 session (XFCE, Cinnamon, MATE, i3): `citylive-iso-x11`, a desktop-type window.
   On XFCE and MATE it draws the desktop icons over the city (`--no-icons` turns that off).

B245: `citylive-iso-gnome` and `citylive-iso-x11` are thin readers: they write the monitors to
`$XDG_RUNTIME_DIR/citylive-iso/{gnome,x11}/heads` and run `citylive-iso --export-shm <dir>
--headless <dir>/heads` as their child (the same pipeline, every feature), then show its
shared-memory frames. So every desktop shows the same city; both binaries need `citylive-iso`
next to them (or `CITYLIVE_PIPELINE_BIN`).
4. Any other Wayland compositor (Sway, Hyprland, COSMIC, labwc, river): the layer-shell
   background (`citylive-iso`). A Wayland session with XWayland is never treated as X11.

Desktops that never start `graphical-session.target` (XFCE, Cinnamon, Hyprland, most
non-systemd setups) get `~/.config/autostart/citylive-2.desktop`, which starts the user service
if it is enabled (or the presenter directly without systemd).

## Flatpak and AppImage (evaluated, not built)

**AppImage: works, little gain.** An AppImage is a self-mounting squashfs with no sandbox, so the
presenters run exactly as from the tarball. But the desktop integration is the hard part and it
still has to be written to the host: the systemd unit, the autostart entry, the GNOME extension in
`~/.local/share/gnome-shell/extensions`, and the Plasma plugin, which must be compiled against the
host's Qt. An AppImage would just be the tarball plus `install.sh` in another wrapper, and it would
fight the self-updater. Not recommended.

**Flatpak: only for layer-shell and X11 desktops.**
* Works in the sandbox: the layer-shell background (`--socket=wayland`; the compositor exposes
  `zwlr_layer_shell_v1` to any client, so Sway, Hyprland, COSMIC, labwc), the X11 desktop window
  (`--socket=x11`), the settings window, location and weather (`--share=network`), autostart through
  the Background portal (`org.freedesktop.portal.Background.RequestBackground`).
* Does not work: GNOME (an extension cannot be installed from a Flatpak; it would have to be
  published on extensions.gnome.org separately), KDE Plasma (the wallpaper plugin is host QML
  compiled against the host Qt; the shm frames would also need `--filesystem=xdg-run/citylive-iso`),
  the systemd user unit, and the self-updater (Flatpak updates itself).
* So a Flatpak covers the minority desktops and none of the big two. Not recommended now; revisit
  if Flathub reach matters, with the GNOME extension on extensions.gnome.org.
