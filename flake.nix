{
  description = "Ára Alert — Unified 100% Nix Flake (Rust clima-server + Svelte 5 + Pure OCI Container)";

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
          fs = pkgs.lib.fileset;
          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            targets = [ "wasm32-unknown-unknown" ];
          };
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };

          rustSrc = fs.toSource {
            root = ./.;
            fileset = fs.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates
              ./db
              ./schemas
              # Embedded by clima-server (feeds.rs include_str!) for department polygons.
              ./web/public/data/paraguay_adm1.geojson
              # Tracked static raudal grids (unit tests read both).
              ./datos/static/raudal_susceptibility.json
              ./datos/static/raudal_susceptibility_gran_asuncion.json
            ];
          };

          webSrc = fs.toSource {
            root = ./web;
            fileset = fs.unions [
              ./web/index.html
              ./web/package.json
              ./web/package-lock.json
              ./web/vite.config.js
              ./web/src
              ./web/public
            ];
          };

          climaServer = rustPlatform.buildRustPackage {
            pname = "clima-server";
            version = "0.1.0";
            src = rustSrc;
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "clima-server" ];
            cargoTestFlags = [ "--workspace" "--exclude" "clima-wasm" ];

            meta = with pkgs.lib; {
              description = "Ára Alert Rust nowcasting & hourly hazard server";
              license = licenses.agpl3Plus;
              mainProgram = "clima-server";
            };
          };

          webBundle = pkgs.buildNpmPackage {
            pname = "ara-alert-web";
            version = "0.2.0";
            src = webSrc;
            npmDeps = pkgs.importNpmLock {
              npmRoot = ./web;
            };
            npmConfigHook = pkgs.importNpmLock.npmConfigHook;
            installPhase = ''
              runHook preInstall
              mkdir -p $out
              cp -r dist/* $out/
              runHook postInstall
            '';
          };

          pushWorker = pkgs.stdenvNoCC.mkDerivation {
            pname = "ara-push-worker";
            version = "0.1.0";
            src = ./scripts;
            installPhase = ''
              mkdir -p $out/share/ara-alert
              cp push_worker.mjs $out/share/ara-alert/push_worker.mjs
            '';
          };

          raudalStatic = pkgs.stdenvNoCC.mkDerivation {
            pname = "ara-alert-raudal-static";
            version = "0.1.0";
            src = ./datos/static/raudal_susceptibility.json;
            dontUnpack = true;
            installPhase = ''
              mkdir -p $out/share/ara-alert
              cp $src $out/share/ara-alert/raudal_susceptibility.json
            '';
          };

          raudalStaticLocal = pkgs.stdenvNoCC.mkDerivation {
            pname = "ara-alert-raudal-static-local";
            version = "0.1.0";
            src = ./datos/static/raudal_susceptibility_gran_asuncion.json;
            dontUnpack = true;
            installPhase = ''
              mkdir -p $out/share/ara-alert
              cp $src $out/share/ara-alert/raudal_susceptibility_gran_asuncion.json
            '';
          };

          # Pure Nix OCI image bundling Rust binary + Svelte 5 dist + Node 22 push worker
          ociContainer = pkgs.dockerTools.buildLayeredImage {
            name = "ghcr.io/sanchezmartin093-code/ara-alert";
            tag = "latest";
            contents = [
              climaServer
              webBundle
              pushWorker
              raudalStatic
              raudalStaticLocal
              pkgs.nodejs_22
              pkgs.curl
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
                "SHADOW_MODE=true"
                "ARA_WEB_DIR=${webBundle}"
                "ARA_PUSH_WORKER=${pushWorker}/share/ara-alert/push_worker.mjs"
                "ARA_RAUDAL_SUSCEPTIBILITY=${raudalStatic}/share/ara-alert/raudal_susceptibility.json"
                "ARA_RAUDAL_SUSCEPTIBILITY_LOCAL=${raudalStaticLocal}/share/ara-alert/raudal_susceptibility_gran_asuncion.json"
                "SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"
              ];
              WorkingDir = "/app";
            };
          };
        in {
          default = climaServer;
          clima-server = climaServer;
          web = webBundle;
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
          description = "Ára Alert Rust Server + Svelte 5 (Shadow Mode)";
          wantedBy = [ "multi-user.target" ];
          after = [ "network-online.target" ];
          wants = [ "network-online.target" ];
          environment = {
            PORT = "8766";
            TZ = "UTC";
            ARA_WEB_DIR = "${self.packages.${pkgs.system}.web}";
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
