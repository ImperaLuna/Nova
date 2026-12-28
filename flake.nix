{
  description = "Nova: a desktop shell for Wayland compositors";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Builds the Rust dependencies as their own derivation, so a change to
    # Nova's code reuses them instead of compiling every crate again.
    crane.url = "github:ipetkov/crane";
    # The standalone Nova Files app, which the `nova-files` feature installs.
    # Its own nixpkgs, not Nova's: following Nova's would change its store
    # paths and miss its binary cache, so every user would build GPUI.
    nova-files.url = "github:ImperaLuna/Nova-Files";
  };

  outputs =
    {
      self,
      nixpkgs,
      crane,
      nova-files,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # The UI side's crates, the ones that may use GPUI (AGENTS.md, Layout):
      # the nova-ui program, the shared UI parts and each feature's ui. The
      # daemon's sources below leave them out, so a change to them alone
      # rebuilds nothing of the daemon's.
      uiCrates =
        lib:
        lib.fileset.unions (
          [
            ./app-ui
            (lib.fileset.maybeMissing ./framework-ui)
          ]
          ++ map (id: lib.fileset.maybeMissing (./features + "/${id}/ui")) (
            builtins.attrNames (builtins.readDir ./features)
          )
        );

      # ./features without the ui crates: the manifests, and the daemon
      # side's crates.
      daemonFeatures = lib: lib.fileset.difference ./features (uiCrates lib);

      # What the UI side builds from: its crates, and the daemon side's that
      # they use by path (app-ui/Cargo.toml lists them: api and -info
      # crates), with the root manifest those inherit from, and the few other
      # files its crates read. The rest of the daemon stays out, so a change
      # to it rebuilds neither GPUI nor the UI side's checks.
      uiSrc =
        lib:
        let
          dependencies = (lib.importTOML ./app-ui/Cargo.toml).workspace.dependencies;
          paths = lib.catAttrs "path" (builtins.filter builtins.isAttrs (builtins.attrValues dependencies));
        in
        lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [
            ./Cargo.toml
            ./rustfmt.toml
            ./clippy.toml
            (lib.fileset.unions (map (path: ./app-ui + "/${path}") paths))
            (lib.fileset.fileFilter (file: file.name == "feature.toml") ./features)
            (uiCrates lib)
            # The look kit compiles in the fallback theme.
            ./themes
          ];
        };

      # The daemon side's Rust sources only, so UI edits don't rebuild the
      # daemon.
      rustSrc =
        lib:
        lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./deny.toml
            ./rustfmt.toml
            ./.config/nextest.toml
            # Clippy's limits and test exemptions.
            ./clippy.toml
            (daemonFeatures lib)
            # The crate folder kinds (AGENTS.md, Layout).
            ./framework
            ./fronts
            ./app
            ./packaging
            ./themes
          ];
        };

      inherit ((builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package) version;

      # The Rust workspace on pkgs, built with crane: cargoArtifacts holds the
      # compiled dependencies and only rebuilds when a manifest or Cargo.lock
      # changes. `profile` is cargo's: `release` for the package people
      # install, `ci` (Cargo.toml) for the checks, which skip optimization.
      rustFor =
        pkgs: profile:
        let
          craneLib = crane.mkLib pkgs;
          common = {
            pname = "nova";
            inherit version;
            src = rustSrc pkgs.lib;
            strictDeps = true;
            CARGO_PROFILE = profile;
          }
          // pkgs.lib.optionalAttrs (profile == "ci") {
            # Links the test binaries in half the time.
            nativeBuildInputs = [ pkgs.mold ];
            NIX_CFLAGS_LINK = "-fuse-ld=mold";
          };
        in
        {
          inherit craneLib common;
          cargoArtifacts = craneLib.buildDepsOnly common;
        };

      # The nova binary (CLI and daemon), feature manifests, themes and the
      # systemd unit.
      novaFor =
        pkgs: profile:
        let
          inherit (rustFor pkgs profile) craneLib common cargoArtifacts;
        in
        rec {
          # From the Rust sources alone, so a UI edit doesn't recompile it. The
          # `tests` check runs `cargo test`, so the checks that need this
          # build don't wait for it.
          bin = craneLib.buildPackage (
            common
            // {
              pname = "nova-bin";
              inherit cargoArtifacts;
              doCheck = false;
            }
          );
          # The binary is copied, not linked: nova finds share/nova next to
          # the file it runs from.
          nova =
            pkgs.runCommand "nova-${version}"
              {
                meta = {
                  description = "Nova desktop shell";
                  license = pkgs.lib.licenses.mit;
                  mainProgram = "nova";
                };
              }
              # share/nova is what nova finds next to its binary (nova-paths),
              # copied in after the Rust build, so UI edits don't recompile nova.
              ''
                install -Dm755 -t $out/bin ${bin}/bin/nova
                install -Dm755 -t $out/lib/udev ${bin}/bin/nova-battery-node
                mkdir -p $out/share/nova
                cp -r --no-preserve=mode ${
                  pkgs.lib.fileset.toSource {
                    root = ./features;
                    fileset = daemonFeatures pkgs.lib;
                  }
                } $out/share/nova/features
                cp -r --no-preserve=mode ${./themes} $out/share/nova/themes
                install -Dm644 ${./packaging/systemd/nova.service.in} $out/lib/systemd/user/nova.service
                substituteInPlace $out/lib/systemd/user/nova.service \
                  --replace-fail @nova@ $out/bin/nova
                install -Dm644 ${./packaging/systemd/app-.service.d/nova.conf} $out/lib/systemd/user/app-.service.d/nova.conf
                install -Dm644 ${./features/peripherals/udev/70-nova-batteries.rules.in} $out/lib/udev/rules.d/70-nova-batteries.rules
                substituteInPlace $out/lib/udev/rules.d/70-nova-batteries.rules \
                  --replace-fail @nova@ $out
                install -Dm644 ${./packaging/icon.svg} $out/share/icons/hicolor/scalable/apps/nova.svg
              '';
        };

      # The UI side on pkgs: the nova-ui program and its checks, built from
      # its own workspace (app-ui/) and lock.
      uiFor =
        pkgs:
        import ./packaging/nix/nova-ui.nix {
          inherit pkgs version;
          craneLib = crane.mkLib pkgs;
          src = uiSrc pkgs.lib;
        };

    in
    {
      # `programs.nova`: Nova, and a switch per feature that also installs
      # what it needs (packaging/nix/options.nix).
      homeManagerModules.default = import ./packaging/nix/home-manager.nix { inherit (self) packages; };
      nixosModules.default = import ./packaging/nix/nixos.nix {
        inherit (self) packages;
        novaFilesModule = nova-files.nixosModules.default;
      };

      packages = forAllSystems (pkgs: {
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.nova;

        inherit (novaFor pkgs "release") nova;
        # The UI: the GPUI program novad runs.
        inherit (uiFor pkgs) nova-ui;
        # What the `nova-files` feature installs.
        nova-files = nova-files.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });

      checks = forAllSystems (
        pkgs:
        let
          src = rustSrc pkgs.lib;
          cargoDeps = pkgs.rustPlatform.importCargoLock { lockFile = ./Cargo.lock; };
          cargoCheck =
            name: nativeBuildInputs: command:
            pkgs.stdenv.mkDerivation {
              inherit name src cargoDeps;
              nativeBuildInputs = [
                pkgs.rustPlatform.cargoSetupHook
                pkgs.cargo
                pkgs.rustc
              ]
              ++ nativeBuildInputs;
              buildPhase = command;
              installPhase = "touch $out";
            };
        in
        {
          # The package builds and installs, without a release build.
          build = (novaFor pkgs "ci").nova;
          # The UI side: nova-ui builds, and its clippy, unit tests, rustfmt
          # and cargo-deny pass (packaging/nix/nova-ui.nix).
          inherit ((uiFor pkgs).checks)
            ui-build
            ui-clippy
            ui-tests
            ui-rustfmt
            ui-cargo-deny
            ;
          tests =
            let
              inherit (rustFor pkgs "ci") craneLib common cargoArtifacts;
            in
            craneLib.cargoNextest (
              common
              // {
                inherit cargoArtifacts;
                cargoNextestExtraArgs = "--workspace --test-threads=$NIX_BUILD_CORES";
                # setpriv, for the launcher test's app that dies with its parent;
                # dbus-daemon, for the tray's and notifications' private test buses.
                nativeBuildInputs = common.nativeBuildInputs ++ [
                  pkgs.util-linux
                  pkgs.dbus
                ];
              }
            );
          clippy =
            let
              inherit (rustFor pkgs "ci") craneLib common cargoArtifacts;
            in
            craneLib.cargoClippy (
              common
              // {
                inherit cargoArtifacts;
                cargoClippyExtraArgs = "--workspace --all-targets -- -D warnings";
              }
            );

          # Licenses, duplicate crates and sources (deny.toml). Advisories
          # have a weekly workflow of their own.
          cargo-deny = cargoCheck "nova-cargo-deny" [ pkgs.cargo-deny ] ''
            cargo deny --offline check bans licenses sources
          '';

          rustfmt = cargoCheck "nova-rustfmt" [ pkgs.rustfmt ] ''
            cargo fmt --all --check
          '';

          # The NixOS module with every feature on, with and without NVIDIA:
          # each manifest's `nix` packages exist in nixpkgs, and the
          # features.toml it writes reads back as the same choice, modes
          # and the UI program too.
          nix-modules =
            let
              features = import ./packaging/nix/features.nix { inherit (pkgs) lib; };
              evalWith =
                videoDrivers: extraModules:
                (nixpkgs.lib.nixosSystem {
                  inherit (pkgs.stdenv.hostPlatform) system;
                  modules = [
                    self.nixosModules.default
                    {
                      boot.isContainer = true;
                      system.stateVersion = pkgs.lib.trivial.release;
                      services.xserver = { inherit videoDrivers; };
                      programs.nova = {
                        enable = true;
                        # Every feature on, each with modes in its last mode
                        # (none defaults to it).
                        features = pkgs.lib.mapAttrs (
                          _: manifest:
                          {
                            enable = true;
                          }
                          // pkgs.lib.optionalAttrs (manifest ? modes) { mode = pkgs.lib.last manifest.modes; }
                        ) features.manifests;
                        # A stand-in, so the check doesn't build the Nova
                        # Files app (GPUI) just to list it.
                        novaFilesPackage = pkgs.runCommand "nova-files-stand-in" { } "mkdir $out";
                      };
                    }
                  ]
                  ++ extraModules;
                }).config;
              hasNotesEntry =
                config:
                pkgs.lib.any (package: package.name == "nova-notes-entry") config.environment.systemPackages;
              withoutNotes = evalWith [ ] [ { programs.nova.features.notes.enable = pkgs.lib.mkForce false; } ];
              report =
                config:
                let
                  selection = builtins.fromTOML config.environment.etc."xdg/nova/features.toml".text;
                in
                assert pkgs.lib.all (features.isOn selection) (builtins.attrValues features.manifests);
                assert !(selection ? ui);
                assert pkgs.lib.elem config.programs.nova.uiPackage config.environment.systemPackages;
                # The launcher's Notes entry, only while Notes is on.
                assert hasNotesEntry config;
                assert !hasNotesEntry withoutNotes;
                # The look's fonts, on by default.
                assert pkgs.lib.all (font: pkgs.lib.elem font config.fonts.packages) (
                  import ./packaging/nix/fonts.nix { inherit pkgs; }
                );
                assert pkgs.lib.all (manifest: features.modeOf selection manifest == pkgs.lib.last manifest.modes) (
                  builtins.filter (manifest: manifest ? modes) (builtins.attrValues features.manifests)
                );
                # Nova Files installs through its own module, in the mode
                # picked, as the picker without losing Hyprland's other
                # portal lines.
                assert config.programs.nova-files.enable && config.programs.nova-files.mode == "full";
                assert
                  config.xdg.portal.config.hyprland ? "org.freedesktop.impl.portal.FileChooser"
                  && config.xdg.portal.config.hyprland.default == "hyprland;gtk";
                # Nova ships no compositor config.
                assert
                  builtins.filter (pkgs.lib.hasPrefix "xdg/nova/") (builtins.attrNames config.environment.etc)
                  == [ "xdg/nova/features.toml" ];
                pkgs.lib.concatLines (map (package: package.name) config.environment.systemPackages);
            in
            pkgs.writeText "nova-nix-modules" (
              report (evalWith [ "nvidia" ] [ ]) + report (evalWith [ "modesetting" ] [ ])
            );

          # The workspace layout (scripts/check-layout.sh): shellcheck, its
          # tests on throwaway workspaces, then the workspace itself.
          layout =
            pkgs.runCommand "nova-layout"
              {
                nativeBuildInputs = [
                  pkgs.shellcheck
                  pkgs.cargo
                  pkgs.jq
                ];
              }
              ''
                cp -r ${src}/. src && chmod -R u+w src
                # Both sides: the UI side's crates are in the layout too.
                cp -r --no-preserve=mode ${uiSrc pkgs.lib}/. src
                cp ${./scripts/check-layout.sh} check-layout.sh && cp ${./scripts/test-check-layout.sh} test-check-layout.sh
                shellcheck check-layout.sh test-check-layout.sh
                patchShebangs check-layout.sh test-check-layout.sh
                export HOME=$TMPDIR
                ./test-check-layout.sh
                ./check-layout.sh src
                touch $out
              '';

          # Test and script patterns that flaked before (scripts/lint-traps.sh).
          lint-traps = pkgs.runCommand "nova-lint-traps" { nativeBuildInputs = [ pkgs.shellcheck ]; } ''
            cp -r ${
              pkgs.lib.fileset.toSource {
                root = ./.;
                fileset = pkgs.lib.fileset.unions [
                  ./scripts
                  ./packaging
                  ./app/src
                  ./framework
                  ./features
                  ./app-ui
                  (pkgs.lib.fileset.maybeMissing ./framework-ui)
                ];
              }
            }/. src
            shellcheck src/scripts/lint-traps.sh
            bash src/scripts/lint-traps.sh src
            touch $out
          '';

          # No Rust file in a crate over 800 lines (scripts/check-file-length.sh).
          file-length = pkgs.runCommand "nova-file-length" { nativeBuildInputs = [ pkgs.shellcheck ]; } ''
            cp -r ${
              pkgs.lib.fileset.toSource {
                root = ./.;
                fileset = pkgs.lib.fileset.unions [
                  ./scripts/check-file-length.sh
                  (pkgs.lib.fileset.fileFilter (file: file.hasExt "rs") ./.)
                ];
              }
            }/. src
            shellcheck src/scripts/check-file-length.sh
            bash src/scripts/check-file-length.sh src
            touch $out
          '';

          # No Rust comment outside the keep list in AGENTS.md, Comments (scripts/check-comments.sh).
          comments =
            pkgs.runCommand "nova-comments"
              {
                nativeBuildInputs = [
                  pkgs.ast-grep
                  pkgs.shellcheck
                ];
              }
              ''
                cp -r ${
                  pkgs.lib.fileset.toSource {
                    root = ./.;
                    fileset = pkgs.lib.fileset.unions [
                      ./scripts/check-comments.sh
                      ./scripts/ast-grep/comments
                      (pkgs.lib.fileset.fileFilter (file: file.hasExt "rs" || file.name == "Cargo.toml") ./.)
                    ];
                  }
                }/. src
                cd src
                shellcheck scripts/check-comments.sh
                bash scripts/check-comments.sh
                touch $out
              '';

          # The fonts Nova's modules install (packaging/nix/fonts.nix) give
          # fontconfig a face for each family the look names (nova-theme-info's
          # FONT_* constants), so a renamed family or package can't silently
          # fall back to DejaVu.
          fonts =
            let
              families = builtins.map builtins.head (
                builtins.filter builtins.isList (
                  builtins.split ''pub const FONT_[A-Z]+: &str = "([^"]+)";'' (
                    builtins.readFile ./framework/theme-info/src/lib.rs
                  )
                )
              );
              fontsConf = pkgs.makeFontsConf {
                fontDirectories = import ./packaging/nix/fonts.nix { inherit pkgs; };
              };
            in
            assert builtins.length families == 3;
            pkgs.runCommand "nova-fonts" { nativeBuildInputs = [ pkgs.fontconfig ]; } ''
              export FONTCONFIG_FILE=${fontsConf} HOME=$TMPDIR
              for family in ${pkgs.lib.escapeShellArgs families}; do
                drawn=$(fc-match --format '%{family}' "$family")
                echo "$family -> $drawn"
                [[ ",$drawn," == *",$family,"* ]]
              done
              touch $out
            '';

          nix-lint =
            pkgs.runCommand "nova-nix-lint"
              {
                nativeBuildInputs = [
                  pkgs.nixfmt
                  pkgs.statix
                  pkgs.deadnix
                ];
              }
              ''
                cd ${
                  pkgs.lib.fileset.toSource {
                    root = ./.;
                    fileset = pkgs.lib.fileset.fileFilter (file: file.hasExt "nix") ./.;
                  }
                }
                nixfmt --check $(find . -name '*.nix')
                statix check .
                deadnix --fail .
                touch $out
              '';

        }
      );

      devShells = forAllSystems (pkgs: {
        # For the UI side (`nix develop .#ui`): what GPUI needs to build and
        # run, which the default shell leaves out.
        ui = (uiFor pkgs).devShell;

        default = pkgs.mkShell {
          packages = [
            pkgs.cargo
            pkgs.rustc
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.dbus # dbus-daemon, for the tray's and notifications' tests
            pkgs.cargo-insta # `cargo insta review` for snapshot tests
            pkgs.cargo-deny
            pkgs.nixfmt
            pkgs.statix
            pkgs.deadnix
            pkgs.ast-grep # `just comments`
            pkgs.just
            pkgs.jq
            pkgs.git
          ];
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
