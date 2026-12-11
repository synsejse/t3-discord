{
  description = "Shows T3 Code agent activity as your Discord status";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: rec {
        t3-discord = pkgs.callPackage ./nix/package.nix { };
        default = t3-discord;
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            diesel-cli
            sqlite
          ];
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (import ./nix/runtime-libs.nix pkgs);
        };
      });

      overlays.default = final: _prev: {
        t3-discord = final.callPackage ./nix/package.nix { };
      };

      homeManagerModules.default = import ./nix/hm-module.nix self;
      nixosModules.default = import ./nix/nixos-module.nix self;

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
