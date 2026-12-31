{
  description = "Beak, a code editor built around reading diffs";
  inputs = {
    nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";
    rune = {
      url = "github:anomalyco/rune/6e57ad774e94b3409cd24ba138678b43e7e9ff5a";
      flake = false;
    };
    # Has new versions of Rust before Nixpkgs does.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      rune,
      rust-overlay,
      ...
    }:
    let
      system = "aarch64-darwin";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      patchedRune = pkgs.applyPatches {
        name = "beak-rune";
        src = rune;
        patchFlags = [
          "-p1"
          "--fuzz=0"
        ];
        patches = [
          ./patches/rune/editor.patch
          ./patches/rune/rollback.patch
          ./patches/rune/menu.patch
          ./patches/rune/diff.patch
          ./patches/rune/widgets.patch
          ./patches/rune/sidebar.patch
          ./patches/rune/input.patch
        ];
      };
      rust = pkgs.rust-bin.stable."1.101.0".minimal.override {
        extensions = [
          "clippy"
          "rustfmt"
        ];
      };
    in
    {
      packages.${system} = {
        rune = patchedRune;
        dmg-tools = pkgs.symlinkJoin {
          name = "dmg-tools";
          paths = [
            (pkgs.python3.withPackages (ps: [ ps.dmgbuild ]))
            pkgs.resvg
          ];
        };
      };
      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [
          rust
          just
          nixfmt
          nodejs
          python3
        ];
        BEAK_RUNE = patchedRune;
        # Store files have fixed timestamps. Give each set of patches its own Cargo cache.
        CARGO_BUILD_BUILD_DIR = "target/${builtins.baseNameOf patchedRune}";
        shellHook = ''
          if [ -f crates/beak/Cargo.toml ]; then
            sh scripts/rune.sh
          fi
        '';
        MACOSX_DEPLOYMENT_TARGET = "14.0";
      };
    };
}
