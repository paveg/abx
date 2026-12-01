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

        # The home-manager module, evaluated with the home-manager that nixpkgs packages, in these
        # configurations:
        #
        # - with settings: abx loads after compinit, home-manager's plugins and the default
        #   initContent, and before zsh-syntax-highlighting. An interactive zsh that reads the
        #   files the module writes, with only the packages it installs on PATH, expands the
        #   abbreviation from settings, though xdg.configHome is not the default, home-manager
        #   exports no XDG_CONFIG_HOME, and the shell's XDG_CONFIG_HOME points elsewhere.
        # - without settings: the module writes no config and exports no ABX_CONFIG, so the shell
        #   reads the config under its XDG_CONFIG_HOME, which abx add edits.
        # - with configFile from mkOutOfStoreSymlink: abx/config.toml leads out of the store to the
        #   dotfile, and .zshrc exports ABX_CONFIG.
        # - without the zsh integration: .zshrc does not load abx, and a line that sources the
        #   plugin from its fixed path under xdg.dataHome loads abx and binds Space.
        # - with the whole abx directory under xdg.configHome linked by the user: it builds.
        # - with settings and configFile: evaluation fails.
        #
        # abx doctor passes every check in each shell.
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
            # A configuration with the module and `abx`, a module that sets programs.abx.
            build =
              abx:
              (import "${source}/modules" {
                inherit pkgs;
                configuration = {
                  imports = [
                    self.homeModules.default
                    abx
                  ];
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
                  programs.abx.enable = true;
                };
              });
            home = abx: (build abx).config;
            settings.abbr = [
              {
                key = "gs";
                expand = "git status";
              }
            ];
            dotfile = "${homeDirectory}/dotfiles/abx.toml";
            outOfStore =
              { config, ... }:
              {
                programs.abx.configFile = config.lib.file.mkOutOfStoreSymlink dotfile;
              };
            withSettings = home { programs.abx = { inherit settings; }; };
            withoutSettings = home { };
            withConfigFile = home outOfStore;
            # A config file in the store, and a .zshrc that home-manager writes without abx. The
            # shell sources the plugin from the fixed path, as a hand-written .zshrc does.
            withoutIntegration = home {
              programs.abx = {
                configFile = (pkgs.formats.toml { }).generate "abx-config.toml" settings;
                enableZshIntegration = false;
              };
              # The plugin is sourced at the end of .zshrc, where zsh-syntax-highlighting must not
              # load before it.
              programs.zsh.syntaxHighlighting.enable = lib.mkForce false;
            };
            # The user links the whole abx directory, which the module must not write into.
            dirLinked = home {
              xdg.configFile."abx".source = pkgs.writeTextDir "config.toml" "";
            };
            # Set both, and building the activation package fails on the module's assertion.
            both = build {
              imports = [ outOfStore ];
              programs.abx = { inherit settings; };
            };
            bothFails = !(builtins.tryEval both.activationPackage.drvPath).success;
            zshrc = pkgs.writeText "zshrc" withSettings.programs.zsh.initContent;
            bare = pkgs.writeText "zshrc-without-settings" withoutSettings.programs.zsh.initContent;
            linked = pkgs.writeText "zshrc-with-configFile" withConfigFile.programs.zsh.initContent;
          in
          assert lib.assertMsg bothFails "settings together with configFile must fail evaluation";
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

            [ -e ${dirLinked.home-files}/cfg/abx/config.toml ] ||
              fail "the user's abx directory under xdg.configHome is not linked"

            # configFile links abx/config.toml out of the store, to the dotfile, and .zshrc names it.
            [ "$(readlink -m ${withConfigFile.home-files}/cfg/abx/config.toml)" = ${dotfile} ] ||
              fail "configFile does not link abx/config.toml to ${dotfile}:" -n ${linked}
            grep -qx "export ABX_CONFIG=${homeDirectory}/cfg/abx/config.toml" ${linked} ||
              fail "with configFile, ABX_CONFIG is not exported:" -n ${linked}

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
              # A hand-written line, for the .zshrc without the zsh integration.
              [ -z "''${3-}" ] || printf '\n%s\n' "$3" >>home/.zshrc
              env -i HOME="$PWD/home" TERM=dumb XDG_CONFIG_HOME="$PWD/elsewhere" \
                PATH="$2/bin:${pkgs.coreutils}/bin" \
                zsh -d -i -c 'print -r -- "gs=''${_abx_cmd[gs]-} nx=''${_abx_cmd[nx]-}"
                  bindkey " " >space.txt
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

            grep -q abx.plugin.zsh ${withoutIntegration.home-files}/.zshrc &&
              fail "without the zsh integration, .zshrc loads abx:" ${withoutIntegration.home-files}/.zshrc
            run ${withoutIntegration.home-files} ${withoutIntegration.home.path} \
              'source "$HOME/.local/share/abx/abx.plugin.zsh"'
            grep -q '^key = "gs"$' home/cfg/abx/config.toml ||
              fail "configFile from the store is not linked:" home/cfg/abx/config.toml
            [ "$(cat out.txt)" = "gs= nx=nix build" ] && grep -q abx-expand space.txt ||
              fail "a .zshrc that sources the linked plugin did not load abx:" out.txt space.txt err.txt
            touch $out
          '';
      });
    };
}
