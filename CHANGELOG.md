# Changelog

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
