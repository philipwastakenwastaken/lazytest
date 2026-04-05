{
  description = "LazyTest - terminal user interface test explorer";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, fenix }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f system);
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = import nixpkgs { inherit system; };
          lib = pkgs.lib;
          toolchain = fenix.packages.${system}.fromToolchainFile {
            file = ./rust-toolchain.toml;
            sha256 = "03d6ck53qc00xzmdbx9iv7xksfjj7wwskhlc7il9sm43r3gh8byc";
          };
          rustPlatform = pkgs.makeRustPlatform {
            cargo = toolchain;
            rustc = toolchain;
          };
          src = lib.cleanSourceWith {
            src = ./.;
            filter = path: type:
              let
                baseName = builtins.baseNameOf path;
              in
              !(baseName == ".git" || baseName == "result" || baseName == "target");
          };
        in
        {
          default = rustPlatform.buildRustPackage {
            pname = "lazytest";
            version = "0.1.0";
            inherit src;

            cargoLock.lockFile = ./Cargo.lock;

            buildInputs = lib.optionals pkgs.stdenv.isDarwin [
              pkgs."apple-sdk"
            ];

            checkFlags = [
              "--skip=startup_smoke"
            ];

            meta = {
              description = "Terminal user interface test explorer";
              license = lib.licenses.gpl3Only;
              mainProgram = "lazytest";
              platforms = lib.platforms.unix;
            };
          };
        }
      );
    };
}
