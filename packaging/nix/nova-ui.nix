# `nova-ui`: the GPUI program that draws Nova's UI, and the UI side's checks.
# It builds from its own cargo workspace and lock (app-ui/), apart from the
# daemon's, so nothing here changes when only the daemon does, and the other
# way round.
#
# Crane builds the dependencies once per profile and every step reuses
# them: GPUI is some seven hundred crates. The checks build with the `ci`
# profile (app-ui/Cargo.toml: no debug info), the package with release.
#
# `src`: the UI side's sources, laid out like the repo (the flake's uiSrc).
{
  pkgs,
  craneLib,
  src,
  version,
}:
let
  # GPUI opens these with dlopen at run time, so they go on the library path
  # of the wrapped program and of the dev shell, not only on the link line.
  runtimeLibs = with pkgs; [
    vulkan-loader
    wayland
    libxkbcommon
    libGL
  ];

  # Hashes of the git dependencies, so they are fetched as ordinary store
  # paths, not cloned at evaluation time on every run. One per git source in
  # app-ui/Cargo.lock. After changing a git dependency, set its hash to
  # `pkgs.lib.fakeHash` and copy the real one from the build error.
  outputHashes = {
    "git+https://github.com/ImperaLuna/gpui?rev=5445e6348ff1a76dc67a043eef18b8e8d1af3692#5445e6348ff1a76dc67a043eef18b8e8d1af3692" =
      "sha256-ij295FFzH4A8SDUWFpopSNMDRWvpatRAhyn3KW6bEp0=";
  };

  # What building GPUI needs.
  buildTools = with pkgs; [
    pkg-config
    cmake
    rustPlatform.bindgenHook
  ];
  buildLibs = with pkgs; [
    fontconfig
    freetype
    libxkbcommon
    wayland
    zstd
    # The lock screen checks the password through libpam (features/lock/ui).
    linux-pam
  ];

  common = {
    pname = "nova-ui";
    inherit version src outputHashes;
    # The workspace is in a folder of the sources, not at their root.
    cargoToml = ../../app-ui/Cargo.toml;
    cargoLock = ../../app-ui/Cargo.lock;
    postUnpack = ''
      cd $sourceRoot/app-ui
      sourceRoot="."
    '';
    strictDeps = true;
    nativeBuildInputs = buildTools ++ [ pkgs.makeBinaryWrapper ];
    buildInputs = buildLibs;
  };

  ci = common // {
    CARGO_PROFILE = "ci";
    # Links the test binaries in half the time.
    nativeBuildInputs = common.nativeBuildInputs ++ [ pkgs.mold ];
    NIX_CFLAGS_LINK = "-fuse-ld=mold";
  };
  ciArtifacts = craneLib.buildDepsOnly ci;

  package =
    args: cargoArtifacts:
    craneLib.buildPackage (
      args
      // {
        inherit cargoArtifacts;
        doCheck = false;
        postFixup = ''
          wrapProgram $out/bin/nova-ui \
            --inherit-argv0 \
            --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath runtimeLibs}
        '';
        meta = {
          description = "Nova's UI, drawn with GPUI";
          license = pkgs.lib.licenses.mit;
          mainProgram = "nova-ui";
          platforms = pkgs.lib.platforms.linux;
        };
      }
    );
in
{
  nova-ui = package common (craneLib.buildDepsOnly common);

  checks = {
    # The program builds and installs, without a release build.
    ui-build = package ci ciArtifacts;

    ui-clippy = craneLib.cargoClippy (
      ci
      // {
        cargoArtifacts = ciArtifacts;
        cargoClippyExtraArgs = "--workspace --all-targets -- -D warnings";
      }
    );

    # The UI side's unit tests (pure logic only: it has no UI test suite).
    ui-tests = craneLib.cargoTest (
      ci
      // {
        cargoArtifacts = ciArtifacts;
        cargoTestExtraArgs = "--workspace";
      }
    );

    ui-rustfmt = craneLib.cargoFmt {
      inherit (common)
        pname
        version
        src
        cargoToml
        cargoLock
        postUnpack
        ;
    };

    # Licenses, banned crates and sources (app-ui/deny.toml).
    ui-cargo-deny = craneLib.mkCargoDerivation (
      common
      // {
        pnameSuffix = "-deny";
        cargoArtifacts = null;
        doInstallCargoArtifacts = false;
        nativeBuildInputs = common.nativeBuildInputs ++ [
          pkgs.cargo-deny
        ];
        buildPhaseCargoCommand = ''
          cargo deny --offline check bans licenses sources
        '';
      }
    );
  };

  # `nix develop .#ui`: cargo and what GPUI needs to build and to run.
  devShell = pkgs.mkShell {
    nativeBuildInputs = buildTools;
    buildInputs = buildLibs;
    packages = with pkgs; [
      cargo
      rustc
      clippy
      rustfmt
      rust-analyzer
      cargo-deny
      just
      jq
      git
    ];
    LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
  };
}
