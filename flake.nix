{
  description = "Bitcoin Augur - Fee estimation library and server in Rust";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    flake-utils.url = "github:numtide/flake-utils";
    # Only for the advisory check and Lean, which must be recent. The binary and the image use nixpkgs.
    nixpkgs-checks.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs, rust-overlay, flake-utils, nixpkgs-checks, ... }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [ (import rust-overlay) ];
        };

        # Minimal toolchain for building (no docs, analyzer, or src)
        rustToolchainMinimal = pkgs.rust-bin.stable.latest.minimal.override {
          targets = [ "x86_64-unknown-linux-musl" ];
        };

        checks = import nixpkgs-checks { inherit system; };

        muslCc = "${pkgs.pkgsStatic.stdenv.cc}/bin/${pkgs.pkgsStatic.stdenv.cc.targetPrefix}cc";

        rustWith = extensions: pkgs.rust-bin.stable.latest.minimal.override {
          extensions = [ "clippy" "rustfmt" ] ++ extensions;
          targets = [ "x86_64-unknown-linux-musl" ];
        };

        # Only a build for the musl target uses these.
        muslSettings = {
          CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = muslCc;
          CC_x86_64_unknown_linux_musl = muslCc;
        };

        # Lean's runtime only links with the C++ library it was built with, not with the first `cc`.
        leanSettings.LEAN_CC = "${checks.stdenv.cc}/bin/cc";

      in
      {
        devShells = {
          # Everything that .github/workflows/checks.yml runs, and tools for development
          default = pkgs.mkShell (muslSettings // leanSettings // {
            packages = with pkgs; [
              (rustWith [ "rust-src" "rust-analyzer" ])
              checks.cargo-audit
              checks.cargo-deny
              checks.lean4
              bashInteractive
              git
              cargo-edit
              cargo-outdated
              # For bitcoin-augur/tests/reference/regenerate.sh
              curl
              jdk17_headless
            ];
            shellHook = ''
              if [ -d .git ] && [ -d .githooks ] && [ "$(git config core.hooksPath)" != .githooks ]; then
                git config core.hooksPath .githooks
                echo "Git hooks are on: format before a commit, format and lints before a push."
                echo "To turn them off: git config --unset core.hooksPath"
              fi
            '';
          });

          # Parts of the default shell, so that a job in the workflow downloads only what it needs
          rust = pkgs.mkShell (muslSettings // { packages = [ (rustWith [ ]) ]; });
          advisories = pkgs.mkShellNoCC {
            packages = [ rustToolchainMinimal checks.cargo-audit checks.cargo-deny ];
          };
          lean = pkgs.mkShell (leanSettings // { packages = [ rustToolchainMinimal checks.lean4 ]; });
        };

        # Package definitions
        packages = rec {
          bitcoin-augur = let
            rustPlatformMusl = pkgs.makeRustPlatform {
              cargo = rustToolchainMinimal;
              rustc = rustToolchainMinimal;
            };
          in rustPlatformMusl.buildRustPackage {
            pname = "bitcoin-augur";
            version = "0.1.0";
            
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;
            
            nativeBuildInputs = with pkgs; [
              pkg-config
              rustToolchainMinimal
              pkgsStatic.stdenv.cc
            ];
            
            # Musl target configuration
            CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = "${pkgs.pkgsStatic.stdenv.cc}/bin/${pkgs.pkgsStatic.stdenv.cc.targetPrefix}cc";
            CC_x86_64_unknown_linux_musl = "${pkgs.pkgsStatic.stdenv.cc}/bin/${pkgs.pkgsStatic.stdenv.cc.targetPrefix}cc";
            CARGO_BUILD_RUSTFLAGS = "-C target-feature=+crt-static -C link-arg=-static";
            
            # Override buildPhase to use the correct target
            buildPhase = ''
              runHook preBuild
              
              echo "Building with musl target..."
              cargo build \
                --release \
                --target x86_64-unknown-linux-musl \
                --offline \
                -j $NIX_BUILD_CORES
              
              runHook postBuild
            '';
            
            installPhase = ''
              runHook preInstall
              
              mkdir -p $out/bin
              cp target/x86_64-unknown-linux-musl/release/bitcoin-augur-server $out/bin/
              
              runHook postInstall
            '';
            
            doCheck = false; # Tests don't work well with static linking
            
            # Verify the binary is statically linked
            postInstall = ''
              echo "Checking if binary is statically linked..."
              file $out/bin/bitcoin-augur-server || true
              # Strip the binary to reduce size
              ${pkgs.binutils}/bin/strip $out/bin/bitcoin-augur-server || true
            '';
          };
          
          default = bitcoin-augur;
          bitcoin-augur-server = bitcoin-augur; # Alias for CI compatibility
          
          # Docker image with static binary and debugging tools
          docker = let
            second = 1000000000; # 1 second in nanoseconds
          in pkgs.dockerTools.buildImage {
            name = "bitcoin-augur-server";
            tag = "latest";
            
            copyToRoot = pkgs.buildEnv {
              name = "image-root";
              paths = [ 
                bitcoin-augur
                pkgs.bashInteractive
                pkgs.coreutils
                pkgs.curl
                pkgs.cacert
                pkgs.bitcoind
                pkgs.jq
                pkgs.netcat
                pkgs.procps
                pkgs.htop
                pkgs.vim
                pkgs.less
                pkgs.gnugrep
                pkgs.gawk
                pkgs.gnused
                pkgs.findutils
                pkgs.which
                pkgs.net-tools
                pkgs.iputils
                pkgs.dnsutils
                pkgs.gnutar
                pkgs.file
              ];
              pathsToLink = [ "/bin" "/etc" "/share" ];
            };
            
            config = {
              Entrypoint = [ "/bin/bitcoin-augur-server" ];
              Cmd = [];
              Env = [
                "SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"
                "SYSTEM_CERTIFICATE_PATH=${pkgs.cacert}/etc/ssl/certs"
                "RUST_LOG=info"
              ];
              ExposedPorts = {
                "8080/tcp" = {};
              };
              WorkingDir = "/";
              Labels = {
                "org.opencontainers.image.title" = "Bitcoin Augur Server";
                "org.opencontainers.image.description" = "Statistical Bitcoin fee estimation service";
                "org.opencontainers.image.vendor" = "Bitcoin Augur";
                "org.opencontainers.image.source" = "https://github.com/${self.owner or "bitcoin-augur"}/${self.repo or "bitcoin-augur-rust"}";
                "org.opencontainers.image.documentation" = "https://github.com/${self.owner or "bitcoin-augur"}/${self.repo or "bitcoin-augur-rust"}#readme";
              };
              Healthcheck = {
                Test = [ "CMD" "${pkgs.curl}/bin/curl" "-f" "http://localhost:8080/health" ];
                Interval = 30 * second; # 30 seconds
                Timeout = 3 * second;   # 3 seconds
                StartPeriod = 10 * second; # 10 seconds
                Retries = 3;
              };
            };
          };
        };
      }
    );
}