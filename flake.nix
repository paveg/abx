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

      homeModules.default = import ./nix/home-manager.nix self;
      # The name home-manager's documentation used before homeModules.
      homeManagerModules.default = self.homeModules.default;

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = lib.getExe self.packages.${pkgs.stdenv.hostPlatform.system}.default;
          meta.description = "Run abx";
        };
      });

      checks = forAllSystems (pkgs: {
        # Builds abx and runs cargo test, the zsh end-to-end tests included.
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;

        # The home-manager module, evaluated with the home-manager that nixpkgs packages, twice:
        #
        # - with settings: abx loads after compinit, home-manager's plugins and the default
        #   initContent, and before zsh-syntax-highlighting. An interactive zsh that reads the
        #   files the module writes, with only the packages it installs on PATH, expands the
        #   abbreviation from settings, though xdg.configHome is not the default, home-manager
        #   exports no XDG_CONFIG_HOME, and the shell's XDG_CONFIG_HOME points elsewhere.
        # - without settings: the module writes no config and exports no ABX_CONFIG, so the shell
        #   reads the config under its XDG_CONFIG_HOME, which abx add edits.
        #
        # abx doctor passes every check in both shells.
        home-manager =
          let
            # Fetched while evaluating. Importing from pkgs.home-manager.src would build it during
            # evaluation, which fails for every system but the one that runs the check.
            source = builtins.fetchTarball {
              inherit (pkgs.home-manager.src) url;
              sha256 = pkgs.home-manager.src.outputHash;
            };
            homeDirectory = "/home/abx";
            plugin = pkgs.writeTextDir "share/abx-check-plugin.zsh" "typeset -g abx_check_plugin=1\n";
            home =
              abx:
              (import "${source}/modules" {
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
                    plugins = [
                      {
                        name = "abx-check-plugin";
                        src = plugin;
                        file = "share/abx-check-plugin.zsh";
                      }
                    ];
                    # Default order, 1000.
                    initContent = ": abx-check-user-initContent";
                  };
                  programs.abx = abx // {
                    enable = true;
                  };
                };
              }).config;
            withSettings = home {
              settings.abbr = [
                {
                  key = "gs";
                  expand = "git status";
                }
              ];
            };
            withoutSettings = home { };
            zshrc = pkgs.writeText "zshrc" withSettings.programs.zsh.initContent;
            bare = pkgs.writeText "zshrc-without-settings" withoutSettings.programs.zsh.initContent;
          in
          pkgs.runCommand "abx-home-manager-check" { nativeBuildInputs = [ pkgs.zsh ]; } ''
            fail() {
              echo "$1"
              shift
              cat "$@"
              exit 1
            }
            line() { grep -n -m1 -e "$1" ${zshrc} | cut -d: -f1; }
            abx=$(line '/abx.plugin.zsh$')
            for before in '^autoload -U compinit && compinit$' '^# Source plugins$' \
              '^: abx-check-user-initContent$'; do
              n=$(line "$before")
              [ -n "$n" ] && [ -n "$abx" ] && [ "$abx" -gt "$n" ] ||
                fail "abx (line $abx) must load after '$before' (line $n):" -n ${zshrc}
            done
            n=$(line '/zsh-syntax-highlighting.zsh$')
            [ -n "$n" ] && [ "$abx" -lt "$n" ] ||
              fail "abx (line $abx) must load before zsh-syntax-highlighting (line $n):" -n ${zshrc}

            grep -q ABX_CONFIG ${bare} && fail "without settings, ABX_CONFIG is exported:" -n ${bare}
            [ -e ${withoutSettings.home-files}/cfg/abx/config.toml ] &&
              fail "without settings, the module writes a config:" ${withoutSettings.home-files}/cfg/abx/config.toml

            # Each home directory the module makes, moved to this build's directory, and an
            # interactive zsh started in it. elsewhere/abx/config.toml is the config the shell's
            # XDG_CONFIG_HOME names.
            mkdir -p elsewhere/abx
            printf '[[abbr]]\nkey = "nx"\nexpand = "nix build"\n' >elsewhere/abx/config.toml
            run() {
              rm -rf home
              cp -RL "$1" home
              chmod -R u+w home
              sed -i "s#${homeDirectory}#$PWD/home#g" home/.zshrc home/.zshenv
              env -i HOME="$PWD/home" TERM=dumb XDG_CONFIG_HOME="$PWD/elsewhere" \
                PATH="$2/bin:${pkgs.coreutils}/bin" \
                zsh -d -i -c 'print -r -- "gs=''${_abx_cmd[gs]-} nx=''${_abx_cmd[nx]-}"
                  # Not the last command, which zsh would exec in its own place.
                  abx doctor --json >doctor.json; :' >out.txt 2>err.txt || true
              grep '"status"' doctor.json | grep -qv '"pass"' && fail "abx doctor found a problem:" doctor.json
              true
            }
            run ${withSettings.home-files} ${withSettings.home.path}
            [ "$(cat out.txt)" = "gs=git status nx=" ] ||
              fail "zsh with settings did not expand gs to git status from settings alone:" out.txt err.txt
            run ${withoutSettings.home-files} ${withoutSettings.home.path}
            [ "$(cat out.txt)" = "gs= nx=nix build" ] ||
              fail "zsh without settings did not read the config under XDG_CONFIG_HOME:" out.txt err.txt
            touch $out
          '';
      });
    };
}
