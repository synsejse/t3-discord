self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.t3-discord;
  toml = pkgs.formats.toml { };
in
{
  options.services.t3-discord = {
    enable = lib.mkEnableOption "the t3-discord tray service";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "t3-discord.packages.\${system}.default";
    };

    tray = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Show a tray icon (needs a StatusNotifierItem host, e.g. KDE, waybar, AppIndicator extension).";
    };

    settings = lib.mkOption {
      type = lib.types.nullOr toml.type;
      default = null;
      example = lib.literalExpression ''
        {
          discord.application_id = "1234567890123456789";
          presence.details_template = "{status} in {project}";
          privacy.hidden_projects = [ "secret-client" ];
        }
      '';
      description = ''
        Declarative config.toml. When null (default) the file is owned by the
        settings GUI. When set, the file is read-only and the GUI cannot save.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    xdg.configFile."t3-discord/config.toml" = lib.mkIf (cfg.settings != null) {
      source = toml.generate "t3-discord-config.toml" cfg.settings;
    };

    systemd.user.services.t3-discord = {
      Unit = {
        Description = "t3-discord";
        After = [ "graphical-session.target" ];
        PartOf = [ "graphical-session.target" ];
      };
      Service = {
        ExecStart = "${lib.getExe' cfg.package "t3-discord-tray"}${lib.optionalString (!cfg.tray) " --no-tray"}";
        Restart = "on-failure";
        RestartSec = 5;
      };
      Install.WantedBy = [ "graphical-session.target" ];
    };
  };
}
