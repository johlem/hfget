# hfget

Find GGUF models on Hugging Face, compare their sizes with available AMD GPU memory, and download them to a local or external drive. The Rust terminal interface is in English.

![hfget demo: search for a model, pick a variant, download it and open the GPU monitor](docs/images/demo.gif)

## Screenshots

**Search** · GGUF repositories sorted by downloads (F4)

![Search results for Qwen3-14B with 40 GGUF repositories](docs/images/search.png)

**Select** · every variant compared with your GPU budget and free drive space

![Variants of Qwen3-14B-GGUF labelled Suggested, with file sizes and a summary of the destination drive](docs/images/select.png)

**Download** · live progress, speed and time left

![Download in progress with a progress bar, transfer speed and the list of queued files](docs/images/download.png)

**GPU monitor** · VRAM, temperatures, power and clocks (F5)

![Live GPU dashboard showing VRAM use, temperatures, power and clock speeds](docs/images/gpu.png)

*Captured from hfget 0.9.0 in a demo environment: file names and sizes come from Hugging Face; GPU readings and transfer speed are simulated, and the animation is shortened.*

## Startup update checks

Starting with 0.8.0, hfget checks the official GitHub Releases page in the background when the interactive downloader starts. The request sends no Hugging Face token, model name or destination. Offline failures are silent. No installer is downloaded or run without your confirmation.

- **F12** shows what changed in the new release. Scroll with ↑/↓, Page Up/Down or Home/End. Press **Enter** to review the installation prompt, then **y** to install and exit. **Esc** goes back and **n** defers until next launch. Run hfget again after updating.
- When no update is offered, F12 shows the installed version’s bundled changelog offline. For updates, hfget uses GitHub release notes, then the matching section of the tagged changelog if needed. If neither source is available, the release URL is shown.
- **F9 → u → s** toggles the startup check and saves the preference. To opt out before first launch, set `check_on_start = false` under `[updates]` in the configuration file or run `HFGET_NO_UPDATE_CHECK=1 hfget`.
- **hfget --check-update** checks manually without installing. **hfget --update** updates immediately. Ordinary CLI commands, standalone monitors and custom Nix update sources skip the background check.

The notification appears in search and selection screens, never over a running transfer. The standalone updater verifies the release again before installation. The personal Nix profile updater targets the reviewed tag without changing your saved source. Declarative NixOS installations should still be upgraded through their system configuration.

## Linux x86_64 · standalone download

On a 64-bit Intel or AMD Linux PC, download [hfget-linux-x86_64](https://github.com/johlem/hfget/releases/latest/download/hfget-linux-x86_64) and [its SHA-256 checksum](https://github.com/johlem/hfget/releases/latest/download/hfget-linux-x86_64.sha256) into the same folder. No Nix, Rust or administrator rights are needed. Check your architecture with `uname -m` (expected: `x86_64`).

From that folder:

```sh
sha256sum -c hfget-linux-x86_64.sha256 &&
chmod +x hfget-linux-x86_64 &&
./hfget-linux-x86_64
```

To install the verified binary for your account, run `install -Dm755 hfget-linux-x86_64 "$HOME/.local/bin/hfget"`. Run `~/.local/bin/hfget` or simply `hfget` if that directory is on PATH. If you have the standalone 0.6.0 release, repeat the download, verification and installation once to get the new updater.

### Standalone updates since 0.7.0

Run `hfget --update` (or `./hfget-linux-x86_64 --update` if you kept the original filename). Use your own account, with a writable installation directory. The official x86_64 musl binary uses GitHub Releases directly, even on a machine that has Nix installed. No shell, Nix or Rust is needed for updates. Custom flake sources apply only to Nix installations.

The updater selects a newer stable X.Y.Z tag, checks the exact asset name and SHA-256 file, and checks GitHub’s asset digest when available. It runs version and help checks before and after an atomic exchange on the same filesystem. If the second check fails it exchanges the old file back. If rollback itself fails it reports the backup path. A crash or power loss can interrupt these checks. Unsupported filesystems, insufficient permissions or unavailable release files can prevent updates. The checksum protects against corruption and relies on the same GitHub release for trust. It is not a separate publisher signature.

The standalone build uses static musl linking. GPU diagnostics depend on Linux driver counters. Service management requires systemd and systemctl, and Ollama details can use the optional ollama CLI. These tools are not required to search and download models.

Maintainers: publishing a GitHub Release for a vX.Y.Z tag on main triggers the Linux build. For releases made using GITHUB_TOKEN, run **Actions → Linux release binary → Run workflow** on main with the existing tag. Existing assets are never overwritten.

## AI Service Manager (0.6.0)

Press **F11** or run `hfget --service-manager` if your terminal uses F11 for fullscreen. The manager queries local system-level units named llama-server.service, ollama.service and vllm.service. It does not control unrelated processes, containers or user units.

- Select a service with ↑/↓. Press **a** to start, **u** to stop or **r** to restart. Check the service name, then press **y** to confirm. Esc cancels.
- Stopping or restarting interrupts **all** requests to the unit, including clients like DeckRamen. systemctl handles authorization. No boot settings are changed. Do not run hfget as root.
- A before/after measurement shows free VRAM immediately around the operation. Loading can continue after systemd reports success. Watch the live reading for the final effect.
- Model names, context size and device are inferred from readable process arguments, including workers in the service cgroup. These are configuration hints. Ollama also uses the local ollama ps command on port 11434 when installed. Access restrictions can hide details.

In **F5**, press **c** to switch between Capacity and Available, then **s** to save. Capacity estimates the idle GPU budget without stopping any service. Actual GPU use stays visible. On a 15.9 GiB card with a 3 GiB reserve, capacity is about 12.9 GiB even if only 1.7 GiB is currently free.

Read-only commands:

```sh
hfget --services
hfget --loaded
hfget --diagnose-vram
hfget --capacity
```

Interactive service commands require the exact confirmation shown. Unload stops the whole unit. Reload performs a restart and can start an inactive unit.

```sh
hfget --unload llama-server
hfget --reload llama-server
```

## Remember a destination

After all selected files and both reports are saved, hfget records one destination in `$XDG_STATE_HOME/hfget/last-destination.json` (default `~/.local/state/hfget/`). It stores the base folder and mount identity, without a list of models. On startup, an explicit argument wins, followed by HFGET_DIR, a matching remembered folder, then the configured directory. The folder must still exist on the same mount path. If no filesystem UUID is available, the fallback requires the same live mount and directory in the same boot.

Run `hfget --clear-history` or press F10 on the home screen, then c, type CLEAR and press Enter. Clearing the history leaves settings and files intact. A later successful download saves a new destination.

## Review and remove local models

1. On the home screen, set the destination to the **parent** folder containing your repositories. Press F10 (an empty field uses ~/models).
2. Select a repository and press Enter to review its files and size. This includes **every variant** in that repository folder. Only complete hfget folders with matching manifest sizes and reports are listed. Untracked files, links and partial downloads are excluded. This check does not rehash weights.
3. Press d, type TRASH and press Enter to rename the folder to a hidden sibling named .hfget-trash-REPOSITORY. This keeps all data on the same drive and frees no space.
4. Review the TRASH entry. Press r and type RESTORE to recover it, or press d and type DELETE for permanent deletion. Press Enter to confirm or Esc to cancel.

Permanent deletion cannot be undone. Close other programs writing to the folder first. A filesystem error during deletion can leave a partially deleted folder. Files still held open by running processes may continue using space. The manager does not overwrite existing destinations.

## GPU monitor and resource troubleshooting

Press F5 to open the dashboard inside hfget, including during downloads. Esc returns to the previous screen. Use the arrow keys or Page Up and Page Down to scroll. F1 shows the controls.

| Key | Command | What it shows |
| --- | --- | --- |
| F5 | `hfget --monitor` | Live VRAM gauge, utilization, temperatures, clocks, power and fan speed. Use `hfget --gpu` for a snapshot. |
| F6 | `hfget --gpu-processes` | Visible DRM clients sorted by VRAM and likely AI processes identified by name |
| F7 | Open a repository first | GGUF estimates for the current model variants |
| F8 | `hfget --doctor` | VRAM discrepancies, RAM, swap, top resident processes, CPU load averages, drive space and filesystem warnings |
| F9 | Settings | Change estimation mode, reserve, polling interval and dashboard theme |

Monitoring is read-only. No sudo or external GPU utility is required. The dashboard reads Linux amdgpu sysfs, hwmon and /proc. Missing sensors show n/a. The PCI device ID may identify only a product family. Results depend on kernel support and permissions. Review process names and paths before sharing reports.

If GPU activity is low but VRAM use is high, check F6 for idle inference services. The same DRM client is counted once. Shared buffers, inaccessible processes and driver allocations can cause discrepancies. A gap above 1 GiB is flagged for investigation and does not establish a leak. Check other user sessions and services before closing applications.

### Personal settings

On F7 or F9 press m to cycle modes and +/- to adjust the reserve. Press s to persist settings. F9 also offers r for the refresh interval and t for the dashboard theme. The default **available** mode uses current free VRAM. **Capacity** assumes an idle card and is useful for browsing while another model is loaded. **Hybrid** adds available system RAM minus a 4 GiB margin to the available GPU budget. This is a rough file-size estimate for partial offload, with no speed or context guarantee.

Optional settings file at `~/.config/hfget/config.toml` or under XDG_CONFIG_HOME. Use simple one-line values as shown. Environment overrides take precedence. English and download integrity checks are always enabled.

```toml
[gpu]
mode = "available"
reserve_gib = 3
refresh_seconds = 1

[interface]
theme = "dark"

[downloads]
directory = "~/models"
```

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
2. Use Tab to edit the destination on the form. F2 cycles through mounted external drives. F3 selects ~/models. Set HFGET_DIR to change the default. Examples use your mounted drive when available. BACKUP is a placeholder. The destination field also accepts $USER or ${USER} as a path component, for example `/run/media/$USER/BACKUP/llm`.
3. Press Space to toggle a variant, x to clear all selections and Enter to download. Small root metadata files may already be checked. Standard split GGUF weights are grouped together.

| Label | Meaning |
| --- | --- |
| Suggested | Fits the estimated budget |
| Hybrid | May fit with partial CPU offload |
| Tight | Uses some of the reserve |
| Too large | Outside the selected estimate |
| Incomplete | The shard count differs from the filename |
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

## License

Copyright (c) 2026 JOHLEM. Starting with version 0.5.0, hfget is licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE) for attribution. Earlier copies distributed under MIT retain their original terms. Downloaded models are governed by their own licenses.

An independent project by [johlem.net](https://johlem.net)
