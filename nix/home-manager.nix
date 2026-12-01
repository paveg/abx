# The home-manager module, `programs.abx`. flake.nix passes the flake as `self`.
self:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.programs.abx;
  toml = pkgs.formats.toml { };
  configPath = "${config.xdg.configHome}/abx/config.toml";
  # The source of abx/config.toml, or null when the module writes none.
  source =
    if cfg.settings != { } then
      pkgs.runCommand "abx-config.toml" { nativeBuildInputs = [ cfg.package ]; } ''
        cp ${toml.generate "abx-config.toml" cfg.settings} $out
        ABX_CONFIG=$out abx check
      ''
    else
      cfg.configFile;
in
{
  options.programs.abx = {
    enable = lib.mkEnableOption "abx, fish-style abbreviations for zsh";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "abx.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "The abx package to use.";
    };

    settings = lib.mkOption {
      inherit (toml) type;
      default = { };
      example = lib.literalExpression ''
        {
          abbr = [
            { key = "gs"; expand = "git status"; }
            { key = "gcm"; expand = "git commit -m \"%\""; }
            { key = "G"; expand = "| grep"; global = true; }
          ];
          options.highlight_pending = true;
        }
      '';
      description = ''
        The abx config, written to {file}`abx/config.toml` under `xdg.configHome` and checked
        with `abx check` at build time. The zsh integration exports `ABX_CONFIG` with that path,
        so the shell reads this file whatever `XDG_CONFIG_HOME` it has. See
        <https://github.com/paveg/abx#configuration>. The file is in the Nix store, so
        `abx add` and `abx rm` refuse to edit it. To keep a config that abx edits, set
        `configFile` instead, or leave both empty: then the module writes no config and exports
        no `ABX_CONFIG`.
      '';
    };

    configFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      example = lib.literalExpression ''config.lib.file.mkOutOfStoreSymlink "''${config.home.homeDirectory}/dotfiles/abx/config.toml"'';
      description = ''
        A config file to link to {file}`abx/config.toml` under `xdg.configHome`, instead of
        `settings`. The zsh integration exports `ABX_CONFIG` with that path, as with `settings`.
        With {command}`config.lib.file.mkOutOfStoreSymlink`, the link leads out of the Nix store,
        so `abx add` and `abx rm` edit the file it names, such as one in a dotfiles checkout.
        Unlike `settings`, the file is not checked at build time.
      '';
    };

    enableZshIntegration = lib.hm.shell.mkZshIntegrationOption { inherit config; };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = cfg.settings == { } || cfg.configFile == null;
        message = "programs.abx: set settings or configFile, not both.";
      }
    ];

    home.packages = [ cfg.package ];

    xdg.configFile."abx/config.toml" = lib.mkIf (source != null) { inherit source; };

    # A fixed path for a .zshrc that home-manager does not write. The plugin finds the abx next
    # to the file the link resolves to. It goes under xdg.dataHome, not next to the config, so a
    # configuration that links the whole abx directory under xdg.configHome still builds.
    xdg.dataFile."abx/abx.plugin.zsh".source = "${cfg.package}/share/zsh/plugins/abx/abx.plugin.zsh";

    # abx loads after key bindings (530), compinit (570), plugins, oh-my-zsh and prezto (800 to
    # 900), shell options (950) and the default initContent (1000), and before
    # zsh-syntax-highlighting (1200). The flake's home-manager check holds it there.
    #
    # No activation step rebuilds the cache: the first prompt of every shell compares the abx on
    # PATH and the config with the ones the cache was built from, and rebuilds it when they differ.
    programs.zsh.initContent = lib.mkIf cfg.enableZshIntegration (
      lib.mkOrder 1190 (
        lib.optionalString (source != null) "export ABX_CONFIG=${lib.escapeShellArg configPath}\n"
        + "source ${cfg.package}/share/zsh/plugins/abx/abx.plugin.zsh"
      )
    );
  };
}
