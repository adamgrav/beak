{
  description = "Carbon, a code editor built around reading diffs";
  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";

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
          resvg
          nixfmt
          nodejs
          python3
        ];
        MACOSX_DEPLOYMENT_TARGET = "14.0";
      };
    };
}
