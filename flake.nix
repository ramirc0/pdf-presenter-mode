{
  description = "Presenter console for PDF slide decks";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
    nixgl = {
      url = "github:nix-community/nixGL";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, nixgl, ... }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      nixGLIntel = nixgl.packages.${system}.nixGLIntel;
      nixVulkanIntel = nixgl.packages.${system}.nixVulkanIntel;
      # gpui dlopens libwayland-client, libvulkan, and libEGL for its GL fallback.
      # nixVulkanIntel does not put libvulkan on the library path.
      # rfd, for the start page's file chooser, dlopens libdbus.
      runtimeLibs = with pkgs; [
        dbus
        libGL
        libxkbcommon
        vulkan-loader
        wayland
      ];
      cargoToml = pkgs.lib.importTOML ./Cargo.toml;
    in
    {
      # Vulkan needs the host's driver: wrap with nixGL's nixVulkanIntel outside NixOS.
      packages.${system}.default = pkgs.rustPlatform.buildRustPackage {
        pname = cargoToml.package.name;
        inherit (cargoToml.package) version;
        src = pkgs.lib.cleanSource ./.;
        cargoLock.lockFile = ./Cargo.lock;
        # gpui links these.
        nativeBuildInputs = [ pkgs.pkg-config ];
        buildInputs = with pkgs; [
          fontconfig
          freetype
          libxkbcommon
        ];
        # The binary embeds ProggyForever, whose MIT license must travel with it.
        # An absolute Exec lets home-manager's nixGL wrap point the entry at its wrapper.
        postInstall = ''
          install -Dm644 LICENSE assets/fonts/ProggyForever-LICENSE.txt \
            -t $out/share/licenses/${cargoToml.package.name}
          install -Dm644 assets/ppm.desktop -t $out/share/applications
          install -Dm644 assets/ppm.svg -t $out/share/icons/hicolor/scalable/apps
          substituteInPlace $out/share/applications/ppm.desktop \
            --replace-fail "Exec=ppm" "Exec=$out/bin/ppm"
        '';
        # Fixup shrinks RUNPATH to linked libraries, so add the dlopened ones after it.
        postFixup = ''
          patchelf --add-rpath ${pkgs.lib.makeLibraryPath runtimeLibs} $out/bin/ppm
        '';
        meta = {
          inherit (cargoToml.package) description;
          license = pkgs.lib.licenses.mit;
          mainProgram = "ppm";
          platforms = [ system ];
        };
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [
          cargo
          clippy
          grim
          jq
          just
          nixGLIntel
          nixVulkanIntel
          pkg-config
          rust-analyzer
          rustc
          rustfmt
          # Without the wrapper, which starts a D-Bus session that the CI runners cannot.
          sway-unwrapped
          typst
          wl-clipboard
          wtype
        ];
        # gpui's font-kit links fontconfig and freetype.
        buildInputs = runtimeLibs ++ (with pkgs; [ fontconfig freetype ]);
        # Bake the dlopened libraries into RUNPATH, so builds run outside this shell.
        RUSTFLAGS = "-C link-arg=-Wl,-rpath,${pkgs.lib.makeLibraryPath runtimeLibs}";
        # The binary links Nix glibc, so it needs nixGL to load the host's Vulkan driver.
        CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER = "${nixVulkanIntel}/bin/nixVulkanIntel";
      };
    };
}
