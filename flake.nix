{
  description = "Pinto Rust ledger engine, live browser, and development environment";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  outputs = { self, nixpkgs, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      eachSystem = nixpkgs.lib.genAttrs systems;
    in {
      packages = eachSystem (system:
        let pkgs = import nixpkgs { inherit system; };
        in rec {
          pinto = pkgs.rustPlatform.buildRustPackage {
            pname = "pinto";
            version = "0.1.0";
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [
                ./Cargo.toml ./Cargo.lock ./crates ./src ./tests ./docs/agent-schema.json
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            meta = {
              description = "Independent ledger engine and live ledger browser";
              license = pkgs.lib.licenses.cc0;
              mainProgram = "pinto";
            };
          };
          default = pinto;
        });
      apps = eachSystem (system: {
        default = { type = "app"; program = "${(self.packages.${system}.default)}/bin/pinto"; };
      });
      devShells = eachSystem (system:
        let pkgs = import nixpkgs { inherit system; };
        in {
          default = pkgs.mkShell {
            packages = with pkgs; [ cargo rustc rustfmt clippy gcc ];
          };
          comparison = pkgs.mkShell {
            packages = with pkgs; [ cargo rustc gcc (python3.withPackages (ps: [ ps.beancount ])) ];
          };
          verification = pkgs.mkShell {
            packages = with pkgs; [
              cargo rustc rustfmt clippy gcc
              lean4 cadical z3 jdk21
            ];
          };
        });
    };
}
