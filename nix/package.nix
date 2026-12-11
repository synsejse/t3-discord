{
  lib,
  pkgs,
  rustPlatform,
  pkg-config,
  makeWrapper,
  copyDesktopItems,
  makeDesktopItem,
  sqlite,
}:
let
  cargoToml = lib.importTOML ../Cargo.toml;
  runtimeLibs = import ./runtime-libs.nix pkgs;
in
rustPlatform.buildRustPackage {
  pname = "t3-discord";
  inherit (cargoToml.workspace.package) version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
      ../assets
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    makeWrapper
    copyDesktopItems
  ];
  # libsqlite3-sys links the system SQLite under Nix instead of its bundled copy.
  buildInputs = runtimeLibs ++ [ sqlite ];

  # Network-dependent / display-dependent tests are not run in the sandbox.
  cargoTestFlags = [ "--workspace" "--lib" ];

  desktopItems = [
    (makeDesktopItem {
      name = "t3-discord";
      desktopName = "T3 Discord Presence";
      comment = "Show what T3 Code is doing as your Discord status";
      exec = "t3-discord-gui";
      icon = "t3-discord";
      categories = [ "Development" "Utility" ];
      startupWMClass = "t3-discord";
    })
  ];

  postInstall = ''
    install -Dm644 assets/t3-discord.svg $out/share/icons/hicolor/scalable/apps/t3-discord.svg
  '';

  postFixup = ''
    wrapProgram $out/bin/t3-discord-gui \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibs}
    # The tray launches the GUI from its own directory.
    wrapProgram $out/bin/t3-discord-tray \
      --prefix PATH : $out/bin
  '';

  meta = {
    description = "Shows T3 Code agent activity as your Discord status";
    homepage = "https://github.com/synsejse/t3-discord";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "t3-discord-tray";
  };
}
