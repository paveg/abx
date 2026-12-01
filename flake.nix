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

      checks = forAllSystems (pkgs: {
        # Builds abx and runs cargo test, the zsh end-to-end tests included.
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });
    };
}
