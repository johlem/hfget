# Changelog

## 0.9.0

- Press F12 to read release notes before deciding whether to update.
- Scroll with the arrow keys or Page Up and Page Down. Enter opens a separate installation prompt.
- Read the installed version’s notes offline when no update is offered.

## 0.8.0

- Check for newer stable GitHub releases in the background at interactive startup.
- Review with F12 and explicitly confirm or defer. Update checks never interrupt downloads.
- Use F9 to save your preference or run hfget --check-update for a manual check.

## 0.7.0

- Update official Linux x86_64 binaries from stable GitHub Releases with `hfget --update`.
- Check SHA-256 and the binary version before and after an atomic exchange. Restore the previous binary if post-install checks fail.
- Standalone 0.6.0 users need one manual upgrade. Nix profile updates are unchanged.

## 0.6.0

- Manage local llama-server, Ollama and vLLM system services from F11 with explicit confirmation.
- Compare free VRAM before and after each operation and inspect model arguments when visible.
- Switch between Capacity and Available with c in F5. Use s to persist your preference.
- Add service, model, diagnostic and capacity commands. See README.md for examples.

## 0.5.0

- Remember the last successful destination and manage local models from F10.
- Adopt Apache-2.0 for hfget.
