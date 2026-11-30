{
  description = "Fish-style abbreviation expansion for zsh, compiled to a fork-free zsh script";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.xz";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      forAllSystems =
        f:
        lib.genAttrs [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (
          system: f nixpkgs.legacyPackages.${system}
        );
    in
    {
      packages = forAllSystems (pkgs: rec {
        abx = pkgs.callPackage ./nix/package.nix { };
        default = abx;
      });

      overlays.default = final: _prev: { abx = final.callPackage ./nix/package.nix { }; };

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = lib.getExe self.packages.${pkgs.stdenv.hostPlatform.system}.default;
          meta.description = "Run abx";
        };
      });

      homeModules.default = import ./nix/home-manager.nix self;
      homeManagerModules.default = self.homeModules.default;

      checks = forAllSystems (pkgs: {
        # Builds abx and runs cargo test, the zsh end-to-end tests included.
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;

        # The module, evaluated with the home-manager that nixpkgs packages: abx loads before
        # zsh-syntax-highlighting, and the generated config passes abx check.
        home-manager =
          let
            # Fetched while evaluating. Importing from pkgs.home-manager.src would build it during
            # evaluation, which fails for every system but the one that runs the check.
            source = builtins.fetchTarball {
              inherit (pkgs.home-manager.src) url;
              sha256 = pkgs.home-manager.src.outputHash;
            };
            home = import "${source}/modules" {
              inherit pkgs;
              configuration = {
                imports = [ self.homeModules.default ];
                home = {
                  username = "abx";
                  homeDirectory = "/home/abx";
                  stateVersion = "26.05";
                  # nixpkgs packages a home-manager snapshot, so the versions differ on purpose.
                  enableNixpkgsReleaseCheck = false;
                };
                programs.zsh = {
                  enable = true;
                  syntaxHighlighting.enable = true;
                };
                programs.abx = {
                  enable = true;
                  settings.abbr = [
                    {
                      key = "gs";
                      expand = "git status";
                    }
                  ];
                };
              };
            };
            zshrc = pkgs.writeText "zshrc" home.config.programs.zsh.initContent;
          in
          pkgs.runCommand "abx-home-manager-check" { } ''
            abx=$(grep -n '/abx.plugin.zsh$' ${zshrc} | cut -d: -f1)
            zsh_syntax=$(grep -n '/zsh-syntax-highlighting.zsh$' ${zshrc} | cut -d: -f1)
            if ! [ -n "$abx" ] || ! [ -n "$zsh_syntax" ] || ! [ "$abx" -lt "$zsh_syntax" ]; then
              echo "abx (line $abx) must load before zsh-syntax-highlighting (line $zsh_syntax):"
              cat -n ${zshrc}
              exit 1
            fi
            grep -q 'git status' ${home.config.xdg.configFile."abx/config.toml".source}
            touch $out
          '';
      });
    };
}
