{
  description = "Citylive 2 - living isometric pixel-art city as a desktop wallpaper";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachSystem [ "x86_64-linux" ] (system:
      let
        pkgs = import nixpkgs { inherit system; };
        runtimeLibs = with pkgs; [
          wayland
          libxkbcommon
          libGL
          libglvnd
          xorg.libX11
          xorg.libXcursor
          xorg.libXrandr
          xorg.libXi
          xorg.libxcb
          vulkan-loader
        ];
      in {
        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "citylive-2";
          version = "0.3.0";
          src = ../..;

          cargoLock = {
            lockFile = ../../Cargo.lock;
          };

          cargoBuildFlags = [
            "-p" "wallpaper"
            "-p" "settings"
            "-p" "present_x11"
            "-p" "present_gnome"
          ];

          nativeBuildInputs = with pkgs; [ pkg-config makeWrapper ];
          buildInputs = runtimeLibs;

          # Pure-Rust workspace tests require no display; skip slow bench/sim suites during package build.
          doCheck = false;

          postInstall = ''
            mkdir -p $out/share/citylive-2 $out/share/gnome-shell/extensions \
                     $out/lib/systemd/user $out/share/applications
            cp -R ${../../gnome-extension/citylive-iso@citylive.org} \
                  $out/share/gnome-shell/extensions/citylive-iso@citylive.org
            cp -R ${../../plasma} $out/share/citylive-2/plasma
            install -m 755 ${../linux/citylive-2-session} $out/bin/citylive-2-session

            for bin in citylive-iso citylive-iso-settings citylive-iso-x11 citylive-iso-gnome citylive-2-session; do
              if [ -x "$out/bin/$bin" ]; then
                wrapProgram "$out/bin/$bin" \
                  --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath runtimeLibs}"
              fi
            done

            cat > $out/lib/systemd/user/citylive-2.service <<EOF
            [Unit]
            Description=Citylive 2 live wallpaper
            PartOf=graphical-session.target
            After=graphical-session.target

            [Service]
            Type=simple
            ExecStart=$out/bin/citylive-2-session
            Restart=on-failure
            RestartSec=5
            Nice=10
            MemoryHigh=1G

            [Install]
            WantedBy=graphical-session.target
            EOF

            cat > $out/share/applications/citylive-2-settings.desktop <<EOF
            [Desktop Entry]
            Type=Application
            Name=Citylive 2 Settings
            Comment=Settings for the Citylive 2 live wallpaper
            Exec=$out/bin/citylive-iso-settings
            Icon=preferences-desktop-wallpaper
            Terminal=false
            Categories=Settings;DesktopSettings;
            EOF
          '';

          meta = with pkgs.lib; {
            description = "Living isometric pixel-art city as a desktop wallpaper";
            homepage = "https://github.com/Deluxescout1/citylive-2";
            license = licenses.mit;
            platforms = [ "x86_64-linux" ];
            mainProgram = "citylive-2-session";
          };
        };
      });
}
