{
  description = "Image stickers for the driftwm canvas, placed as movable widget windows";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs:
        let
          # The window itself: a few-MB Wayland client with no toolkit (see client/src/main.rs).
          sticker-window = pkgs.rustPlatform.buildRustPackage {
            pname = "driftwm-sticker-window";
            version = "0.2.0";
            src = ./client;
            cargoLock.lockFile = ./client/Cargo.lock;
            meta.mainProgram = "driftwm-sticker-window";
          };
        in
        {
          inherit sticker-window;
          # Static musl build of the window, for the release tarball (runs on any distro).
          sticker-window-static = pkgs.pkgsStatic.rustPlatform.buildRustPackage {
            pname = "driftwm-sticker-window";
            version = "0.2.0";
            src = ./client;
            cargoLock.lockFile = ./client/Cargo.lock;
            meta.mainProgram = "driftwm-sticker-window";
          };
          default = pkgs.stdenvNoCC.mkDerivation {
            pname = "driftwm-stickers";
            version = "0.2.0";
            src = self;
            nativeBuildInputs = [ pkgs.makeWrapper ];
            dontBuild = true;
            installPhase = ''
              install -Dm755 bin/driftwm-stickers $out/bin/driftwm-stickers
              mkdir -p $out/share/driftwm-stickers
              cp -r presets $out/share/driftwm-stickers/presets
              patchShebangs $out/bin/driftwm-stickers
              # The window goes last on PATH so tests can stub it.
              wrapProgram $out/bin/driftwm-stickers \
                --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.wofi pkgs.imagemagick pkgs.jq pkgs.findutils pkgs.coreutils pkgs.gawk pkgs.util-linux ]} \
                --suffix PATH : ${sticker-window}/bin \
                --set-default DRIFTWM_STICKERS_PRESETS $out/share/driftwm-stickers/presets
            '';
            doInstallCheck = true;
            nativeInstallCheckInputs = [ pkgs.jq pkgs.gawk pkgs.util-linux pkgs.findutils ];
            installCheckPhase = ''
              STICKERS=$out/bin/driftwm-stickers bash tests/smoke.sh
            '';
            meta.mainProgram = "driftwm-stickers";
          };
        });

      checks = forAllSystems (pkgs: { default = self.packages.${pkgs.system}.default; });
    };
}
