{
  description = "TripBinder travel planner, MCP server, and terminal interface";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forEachSystem = nixpkgs.lib.genAttrs systems;
      version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;

      source = nixpkgs.lib.fileset.toSource {
        root = ./.;
        fileset = nixpkgs.lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./README.md
          ./src
          ./crates
        ];
      };
    in
    {
      packages = forEachSystem (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          buildInterface =
            name: description:
            pkgs.rustPlatform.buildRustPackage {
              pname = name;
              inherit version;
              src = source;
              cargoLock.lockFile = ./Cargo.lock;
              cargoBuildFlags = [
                "--package"
                name
              ];
              cargoTestFlags = [
                "--package"
                name
              ];
              nativeBuildInputs = [ pkgs.makeWrapper ];
              postInstall = ''
                wrapProgram "$out/bin/${name}" \
                  --prefix PATH : "${pkgs.lib.makeBinPath [ pkgs.typst ]}" \
                  --prefix TYPST_FONT_PATHS : "${pkgs.noto-fonts-cjk-sans}/share/fonts"
              '';
              meta = {
                inherit description;
                homepage = "https://github.com/TripBinder/TripBinder";
                mainProgram = name;
                platforms = systems;
              };
            };
          tui = buildInterface "tripbinder-tui" "Terminal viewer for TripBinder itineraries";
          mcp = buildInterface "tripbinder-mcp" "MCP stdio server for TripBinder";
        in
        {
          tripbinder-tui = tui;
          tripbinder-mcp = mcp;
          default = pkgs.symlinkJoin {
            name = "tripbinder-${version}";
            paths = [
              tui
              mcp
            ];
            meta.mainProgram = "tripbinder-tui";
          };
        }
      );

      apps = forEachSystem (
        system:
        let
          packages = self.packages.${system};
          mkApp = package: {
            type = "app";
            program = nixpkgs.lib.getExe package;
            meta.description = package.meta.description;
          };
        in
        {
          tripbinder-tui = mkApp packages.tripbinder-tui;
          tripbinder-mcp = mkApp packages.tripbinder-mcp;
          default = mkApp packages.tripbinder-tui;
        }
      );

      checks = forEachSystem (system: {
        inherit (self.packages.${system}) tripbinder-tui tripbinder-mcp;
      });

      devShells = forEachSystem (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              cargo
              clippy
              rustc
              rustfmt
              rust-analyzer
              typst
            ];
            TYPST_FONT_PATHS = "${pkgs.noto-fonts-cjk-sans}/share/fonts";
          };
        }
      );

      formatter = forEachSystem (system: nixpkgs.legacyPackages.${system}.nixfmt);
    };
}
