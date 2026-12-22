# hfget

Find GGUF models on Hugging Face, compare their sizes with available AMD GPU memory, and download them to a local or external drive. The Rust terminal interface currently uses French labels.

## Install on NixOS

With flakes and the Nix CLI enabled, run as your regular user:

```sh
nix profile add github:johlem/hfget
hfget --version
hfget --gpu
hfget --search Qwen3
```

To try it without installing, run `nix run github:johlem/hfget -- --help`.

### Update a personal Nix profile

```sh
hfget --update
```

The updater builds the default branch of **github:johlem/hfget**, checks the binary's version and help output, and installs a newer numeric X.Y.Z release. It may build even when the version is unchanged. For a recognized conflict with the hfget profile entry it removes that entry, retries the installation and attempts a profile rollback if the retry fails. Avoid concurrent profile changes. Downloaded models are kept separately.

For 0.3.1, run `hfget --update github:johlem/hfget` once. For 0.3.0 or earlier, first run `nix build github:johlem/hfget` in a fresh directory, then `./result/bin/hfget --version`. After a successful build, run `nix profile remove hfget && nix profile add "$(readlink -f result)"`. If the add fails, run `nix profile rollback`.

Only use sources you trust. Updating executes code from the selected source. An explicit argument to `--update` is saved after validation and overrides HFGET_UPDATE_SOURCE, which in turn overrides the saved source in `$XDG_CONFIG_HOME/hfget/source` (default `~/.config/hfget/source`). Without overrides, the official repository is used.

### Other installation methods

For a declarative NixOS installation, import `module.nix` from the checkout or use the flake's `nixosModules.default`. Update your checkout or flake input and rebuild NixOS. For Linux with a recent Rust toolchain, run `cargo install --locked --path .` from a checkout. Use the same installation method for upgrades in both cases.

## Choose a model

1. Type a search term and press F4. Search returns up to 40 GGUF repositories sorted by downloads. Press Enter to inspect a repository or F4 from the file list to return to results.
2. Use Tab to edit the destination on the form. F2 cycles through mounted external drives. F3 selects ~/models. Set HFGET_DIR to change the default.
3. Press Space to toggle a variant, x to clear all selections and Enter to download. Small root metadata files may already be checked. Standard split GGUF weights are grouped together.

| Label | Meaning |
| --- | --- |
| Conseillé | Fits the estimated budget |
| Serré | Uses some of the reserve |
| Dépasse | Larger than currently free GPU memory |
| Incomplet | The shard count differs from the filename |
| ? | Memory or size unknown |

Linux amdgpu counters provide total and used VRAM for the card with the largest capacity. The budget subtracts 3 GiB from free memory by default. Each variant is assessed independently. Context length, runtime overhead and additional components can change actual memory use.

```sh
HFGET_RESERVE_GIB=5 hfget --search Mistral
HFGET_VRAM_GIB=16 hfget
hfget --disks
hfget --list bartowski/Meta-Llama-3.1-8B-Instruct-GGUF 13
hfget --verify "$HOME/models/Meta-Llama-3.1-8B-Instruct-GGUF"
```

The optional list limit is in decimal GB per group. HFGET_VRAM_GIB overrides free memory in GiB.

## Downloads and integrity

Files go into DESTINATION/repository-name. Choose different destinations for repositories with identical names. To resume, select the same files and destination. Partial downloads use .part files. Existing files that fail validation can be replaced. The downloader checks available space, FAT32 limits and external mount points.

Where available, SHA-256 is compared with Hugging Face metadata. Otherwise only size is checked against the server. Offline verification checks files against the local manifest.json and ignores extra files. Keep the manifest trustworthy. SHA256SUMS is also written.

For gated models, accept the license on Hugging Face and supply a read-only HF_TOKEN. HF_ENDPOINT changes the server receiving requests and potentially your token. Use only a trusted endpoint.

## Development

Run `cargo test --locked` or `nix build`. Network tests use a local HTTP server. Keep Cargo.toml, Cargo.lock and package.nix versions in sync when publishing an update.

MIT license · An independent project by [johlem.net](https://johlem.net)
