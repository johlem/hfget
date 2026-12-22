{ lib, rustPlatform }:
rustPlatform.buildRustPackage {
  pname = "hfget";
  version = "0.5.0";
  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;
  meta.platforms = lib.platforms.linux;
}
