self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.t3-discord;
in
{
  options.programs.t3-discord = {
    enable = lib.mkEnableOption "t3-discord";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "t3-discord.packages.\${system}.default";
    };

    autostart = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Start the tray service with every graphical user session (systemd user unit).";
    };

    tray = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Show a tray icon.";
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];

    systemd.user.services.t3-discord = lib.mkIf cfg.autostart {
      description = "t3-discord";
      after = [ "graphical-session.target" ];
      partOf = [ "graphical-session.target" ];
      wantedBy = [ "graphical-session.target" ];
      serviceConfig = {
        ExecStart = "${lib.getExe' cfg.package "t3-discord-tray"}${lib.optionalString (!cfg.tray) " --no-tray"}";
        Restart = "on-failure";
        RestartSec = 5;
      };
    };
  };
}
