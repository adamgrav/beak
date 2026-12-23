{
  description = "Diff viewer prototypes in Rune and Tauri";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      system = "aarch64-darwin";
      pkgs = import nixpkgs { inherit system; };
    in
    {
      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [
          cargo
          rustc
          rustfmt
          clippy
          just
          nixfmt
          nodejs
          python3
        ];
        MACOSX_DEPLOYMENT_TARGET = "14.0";
      };
    };
}
