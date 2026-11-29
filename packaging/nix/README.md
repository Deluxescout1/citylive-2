# NixOS / Nix packaging notes

NixOS is non-FHS: `/lib64/ld-linux-x86-64.so.2` does not exist on the root filesystem, so the
generic release tarball (`citylive-2-<ver>-linux-x86_64.tar.gz`) cannot execute directly unless
either:

1. Built via the provided Nix flake (`packaging/nix/flake.nix`):
   ```sh
   nix build ./packaging/nix
   ./result/bin/citylive-2-session
   ```
   The flake builds all four Rust binaries natively against nixpkgs and wraps `LD_LIBRARY_PATH`
   with `wayland`, `libxkbcommon`, `libGL`/`libglvnd`, and `libX11` so `citylive-iso-settings`
   (`dlopen`) and all presenters work without FHS paths.

2. Or run under `programs.nix-ld.enable = true` (or `steam-run`) with `mesa`/`libglvnd`/`libxkbcommon`.
