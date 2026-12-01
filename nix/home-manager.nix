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
  configFile = "${config.xdg.configHome}/abx/config.toml";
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
        `abx add` and `abx rm` refuse to edit it. Leave this empty to keep a config that abx
        edits: then the module writes no config and exports no `ABX_CONFIG`.
      '';
    };

    enableZshIntegration = lib.hm.shell.mkZshIntegrationOption { inherit config; };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    xdg.configFile."abx/config.toml" = lib.mkIf (cfg.settings != { }) {
      source = pkgs.runCommand "abx-config.toml" { nativeBuildInputs = [ cfg.package ]; } ''
        cp ${toml.generate "abx-config.toml" cfg.settings} $out
        ABX_CONFIG=$out abx check
      '';
    };

    # abx loads after key bindings (530), compinit (570), plugins, oh-my-zsh and prezto (800 to
    # 900), shell options (950) and the default initContent (1000), and before
    # zsh-syntax-highlighting (1200). The flake's home-manager check holds it there.
    #
    # No activation step rebuilds the cache: the first prompt of every shell compares the abx on
    # PATH and the config with the ones the cache was built from, and rebuilds it when they differ.
    programs.zsh.initContent = lib.mkIf cfg.enableZshIntegration (
      lib.mkOrder 1190 (
        lib.optionalString (cfg.settings != { }) "export ABX_CONFIG=${lib.escapeShellArg configFile}\n"
        + "source ${cfg.package}/share/zsh/plugins/abx/abx.plugin.zsh"
      )
    );
  };
}
