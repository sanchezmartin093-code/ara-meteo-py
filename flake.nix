{
  description = "Ára Alert — Reproducible Rust + Nix OCI Container (no Dockerfile)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-24.11";
    rust-overlay.url = "github:oxalica/rust-overlay";
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "aarch64-darwin" "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      pkgsFor = system: import nixpkgs {
        inherit system;
        overlays = [ (import rust-overlay) ];
      };
    in {
      packages = forAllSystems (system:
        let
          pkgs = pkgsFor system;
          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            targets = [ "wasm32-unknown-unknown" ];
          };
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };

          climaServer = rustPlatform.buildRustPackage {
            pname = "clima-server";
            version = "0.1.0";
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "clima-server" ];
            cargoTestFlags = [ "--workspace" "--exclude" "clima-wasm" ];

            meta = with pkgs.lib; {
              description = "Ára Alert Rust nowcasting & hourly hazard server";
              license = licenses.mit;
              mainProgram = "clima-server";
            };
          };

          # Pure Nix OCI image (built without Docker daemon or Dockerfile)
          ociContainer = pkgs.dockerTools.buildLayeredImage {
            name = "ghcr.io/sanchezmartin093-code/ara-alert";
            tag = "latest";
            contents = [
              climaServer
              pkgs.cacert
              pkgs.tzdata
            ];
            config = {
              Cmd = [ "${climaServer}/bin/clima-server" ];
              ExposedPorts = {
                "8766/tcp" = { };
              };
              Env = [
                "PORT=8766"
                "TZ=UTC"
                "LC_ALL=C.UTF-8"
                "SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"
              ];
              WorkingDir = "/app";
            };
          };
        in {
          default = climaServer;
          clima-server = climaServer;
          container = ociContainer;
        }
      );

      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.clima-server}/bin/clima-server";
        };
      });

      devShells = forAllSystems (system:
        let
          pkgs = pkgsFor system;
          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            targets = [ "wasm32-unknown-unknown" ];
          };
        in {
          default = pkgs.mkShell {
            buildInputs = with pkgs; [
              rustToolchain
              pkg-config
              netcdf
              hdf5
              sqlite
              wasm-pack
              binaryen
              nodejs_22
            ];
            LIBNETCDF_DIR = "${pkgs.netcdf}";
          };
        }
      );

      # Declarative NixOS / systemd service module (containerless Contabo deploy)
      nixosModules.default = { config, lib, pkgs, ... }: {
        systemd.services.ara-alert = {
          description = "Ára Alert Rust Server (Shadow Mode)";
          wantedBy = [ "multi-user.target" ];
          after = [ "network-online.target" ];
          wants = [ "network-online.target" ];
          environment = {
            PORT = "8766";
            TZ = "UTC";
          };
          serviceConfig = {
            ExecStart = "${self.packages.${pkgs.system}.clima-server}/bin/clima-server";
            Restart = "always";
            RestartSec = "3s";
            DynamicUser = true;
            WorkingDirectory = "/var/lib/ara-alert";
            StateDirectory = "ara-alert";
          };
        };
      };
    };
}
