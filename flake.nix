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

        # The module, evaluated with the home-manager that nixpkgs packages. abx loads before
        # zsh-syntax-highlighting, and an interactive zsh that reads the files the module writes,
        # with the packages it installs on PATH, expands the abbreviation from `settings`. The
        # settings must reach that shell though xdg.configHome is not the default, home-manager
        # exports no XDG_CONFIG_HOME, and the shell's XDG_CONFIG_HOME points elsewhere.
        home-manager =
          let
            # Fetched while evaluating. Importing from pkgs.home-manager.src would build it during
            # evaluation, which fails for every system but the one that runs the check.
            source = builtins.fetchTarball {
              inherit (pkgs.home-manager.src) url;
              sha256 = pkgs.home-manager.src.outputHash;
            };
            homeDirectory = "/home/abx";
            home = import "${source}/modules" {
              inherit pkgs;
              configuration = {
                imports = [ self.homeModules.default ];
                home = {
                  username = "abx";
                  inherit homeDirectory;
                  stateVersion = "26.05";
                  # nixpkgs packages a home-manager snapshot, so the versions differ on purpose.
                  enableNixpkgsReleaseCheck = false;
                };
                xdg.configHome = "${homeDirectory}/cfg";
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
          pkgs.runCommand "abx-home-manager-check" { nativeBuildInputs = [ pkgs.zsh ]; } ''
            abx=$(grep -n '/abx.plugin.zsh$' ${zshrc} | cut -d: -f1)
            zsh_syntax=$(grep -n '/zsh-syntax-highlighting.zsh$' ${zshrc} | cut -d: -f1)
            if ! [ -n "$abx" ] || ! [ -n "$zsh_syntax" ] || ! [ "$abx" -lt "$zsh_syntax" ]; then
              echo "abx (line $abx) must load before zsh-syntax-highlighting (line $zsh_syntax):"
              cat -n ${zshrc}
              exit 1
            fi

            # The home directory the module makes, moved to this build's directory.
            home=$PWD/home
            cp -RL ${home.config.home-files} "$home"
            chmod -R u+w "$home"
            sed -i "s#${homeDirectory}#$home#g" "$home/.zshrc" "$home/.zshenv"
            env -i HOME="$home" TERM=dumb XDG_CONFIG_HOME="$PWD/elsewhere" \
              PATH=${home.config.home.path}/bin:${pkgs.coreutils}/bin \
              zsh -d -i -c 'print -r -- "gs=''${_abx_cmd[gs]-}"' >out.txt 2>err.txt || true
            if [ "$(cat out.txt)" != "gs=git status" ]; then
              echo "zsh with the module's files did not expand gs to git status:"
              cat out.txt err.txt
              exit 1
            fi
            touch $out
          '';
      });
    };
}
