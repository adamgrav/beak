{
  description = "Beak, a code editor built around reading diffs";
  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";

  outputs =
    { nixpkgs, ... }:
    let
      system = "aarch64-darwin";
      pkgs = import nixpkgs { inherit system; };
      blood = import ./nix/blood.nix { inherit pkgs; };
    in
    {
      packages.${system} = {
        inherit blood;
        dmg-font = pkgs.ibm-plex;
        dmg-tools = pkgs.symlinkJoin {
          name = "dmg-tools";
          paths = [
            (pkgs.python3.withPackages (ps: [ ps.dmgbuild ]))
            pkgs.resvg
          ];
        };
      };
      devShells.${system} = {
        default = pkgs.mkShellNoCC {
          packages = [
            blood
            pkgs.just
            pkgs.nixfmt
            pkgs.nodejs
            pkgs.python3
          ];
          # Blood links against the system's SDK with Apple's compiler.
          BLOOD_CC = "/usr/bin/clang";
          shellHook = "unset DEVELOPER_DIR SDKROOT";
        };
      };
    };
}
