{
  description = "Beak, a code editor built around reading diffs";
  inputs = {
    nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";
    # Has new versions of Rust before Nixpkgs does.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      system = "aarch64-darwin";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      rust = pkgs.rust-bin.stable."1.101.0".minimal.override {
        extensions = [
          "clippy"
          "rustfmt"
        ];
      };
    in
    {
      packages.${system}.dmg-tools = pkgs.symlinkJoin {
        name = "dmg-tools";
        paths = [
          (pkgs.python3.withPackages (ps: [ ps.dmgbuild ]))
          pkgs.resvg
        ];
      };
      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [
          rust
          just
          nixfmt
          nodejs
          python3
        ];
        MACOSX_DEPLOYMENT_TARGET = "14.0";
      };
    };
}
