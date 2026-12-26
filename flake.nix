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

  outputs = { nixpkgs, rust-overlay, flake-utils, nixpkgs-checks, ... }:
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

        version = (pkgs.lib.importTOML ./Cargo.toml).workspace.package.version;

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
              bitcoind
              python3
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
          node = pkgs.mkShellNoCC { packages = [ pkgs.bitcoind pkgs.python3 ]; };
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
            inherit version;
            
            # Only what goes into the binary, so that nothing else changes it or builds it again
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./bitcoin-augur ./bitcoin-augur-server ];
            };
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
            
            # A static binary has no program interpreter.
            postInstall = ''
              headers=$(${pkgs.binutils}/bin/readelf --program-headers $out/bin/bitcoin-augur-server)
              if grep INTERP <<< "$headers"; then
                echo "The binary is not static"
                exit 1
              fi
            '';
          };
          
          default = bitcoin-augur;
          bitcoin-augur-server = bitcoin-augur; # Alias for CI compatibility
          
          # The image holds the static binary and an empty folder for its data. The server brings its own certificates.
          docker = let
            second = 1000000000; # In nanoseconds
          in pkgs.dockerTools.buildLayeredImage {
            name = "bitcoin-augur-server";
            tag = version;
            extraCommands = "install -D ${bitcoin-augur}/bin/bitcoin-augur-server bin/bitcoin-augur-server";
            fakeRootCommands = "install -d -o 65532 -g 65532 data";
            # Nothing but the two above, not even a package that the binary happens to name
            includeStorePaths = false;

            config = {
              Entrypoint = [ "/bin/bitcoin-augur-server" ];
              User = "65532:65532";
              # The default data folders are relative to it, and so are the default configuration files.
              WorkingDir = "/data";
              Volumes."/data" = { };
              ExposedPorts."8080/tcp" = { };
              Healthcheck = {
                Test = [ "CMD" "/bin/bitcoin-augur-server" "--health-check" ];
                Interval = 30 * second;
                Timeout = 5 * second;
                Retries = 3;
                # A busy node needs a while for the first answer. Meanwhile ask often, and count no failure.
                StartPeriod = 120 * second;
                StartInterval = 5 * second;
              };
              Labels = {
                "org.opencontainers.image.title" = "Bitcoin Augur Server";
                "org.opencontainers.image.description" = "Bitcoin fee estimates from the mempool history of a node";
                "org.opencontainers.image.version" = version;
                "org.opencontainers.image.licenses" = "Apache-2.0";
                "org.opencontainers.image.source" = "https://github.com/douglaz/bitcoin-augur-rust";
                "org.opencontainers.image.documentation" = "https://github.com/douglaz/bitcoin-augur-rust#readme";
              };
            };
          };
        };
      }
    );
}