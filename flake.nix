{
  description = "Image stickers for the driftwm canvas, dropped as compositor decals";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.stdenvNoCC.mkDerivation {
          pname = "driftwm-stickers";
          version = "0.1.0";
          src = self;
          nativeBuildInputs = [ pkgs.makeWrapper ];
          dontBuild = true;
          installPhase = ''
            install -Dm755 bin/driftwm-stickers $out/bin/driftwm-stickers
            mkdir -p $out/share/driftwm-stickers
            cp -r presets $out/share/driftwm-stickers/presets
            patchShebangs $out/bin/driftwm-stickers
            wrapProgram $out/bin/driftwm-stickers \
              --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.wofi pkgs.jq pkgs.findutils pkgs.coreutils pkgs.gawk ]} \
              --set-default DRIFTWM_STICKERS_PRESETS $out/share/driftwm-stickers/presets
          '';
          doInstallCheck = true;
          installCheckPhase = ''
            STICKERS=$out/bin/driftwm-stickers bash tests/smoke.sh
          '';
          meta.mainProgram = "driftwm-stickers";
        };
      });

      checks = forAllSystems (pkgs: { default = self.packages.${pkgs.system}.default; });
    };
}
