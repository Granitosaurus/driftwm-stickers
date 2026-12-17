{
  description = "Image stickers for the driftwm canvas, placed as movable widget windows";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: {
        default =
          let
            python = pkgs.python3.withPackages (ps: [ ps.pygobject3 ]);
          in
          pkgs.stdenvNoCC.mkDerivation {
            pname = "driftwm-stickers";
            version = "0.2.0";
            src = self;
            nativeBuildInputs = [ pkgs.makeWrapper pkgs.wrapGAppsHook4 pkgs.gobject-introspection ];
            buildInputs = [ pkgs.gtk4 pkgs.gdk-pixbuf pkgs.librsvg ];
            dontBuild = true;
            # wrapGAppsHook4 wraps the client (typelibs, pixbuf loaders); the CLI is wrapped by hand.
            dontWrapGApps = true;
            installPhase = ''
              install -Dm755 bin/driftwm-stickers $out/bin/driftwm-stickers
              install -Dm755 bin/driftwm-sticker-window $out/bin/driftwm-sticker-window
              mkdir -p $out/share/driftwm-stickers
              cp -r presets $out/share/driftwm-stickers/presets
              patchShebangs $out/bin/driftwm-stickers
              substituteInPlace $out/bin/driftwm-sticker-window \
                --replace-fail '#!/usr/bin/env python3' '#!${python.interpreter}'
            '';
            preFixup = ''
              wrapProgram $out/bin/driftwm-sticker-window "''${gappsWrapperArgs[@]}"
              wrapProgram $out/bin/driftwm-stickers \
                --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.wofi pkgs.jq pkgs.findutils pkgs.coreutils pkgs.gawk pkgs.util-linux ]} \
                --suffix PATH : $out/bin \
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
