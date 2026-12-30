# Recording the demo

These scripts record the images and the animation of the README from the real hfget. Run them again when a screen changes.

What is simulated: the GPU, the drive and the transfer speed. File names and sizes come from Hugging Face, file contents are zeros and nothing is downloaded from the Internet.

| File | Role |
| --- | --- |
| `capture.sh` | Drives hfget in tmux and saves each screen |
| `mock_hub.py` | Local stand-in for the Hugging Face API |
| `demo.json` | Order, duration and titles |
| `terminal_demo.py` | Turns the screens into PNG, GIF and MP4 |

## Requirements

Linux with unprivileged user namespaces and a `/mnt` or `/media` folder, tmux, ffmpeg, npm, Python 3 with Pillow and Playwright (Chromium), and the DejaVu Sans Mono and Inter fonts. The capture needs 14 GB of free space while it runs, then deletes its files. No administrator rights are needed.

## Record

From the root of the repository:

```sh
cargo build --release --locked
docs/demo/capture.sh
npm install --prefix docs/demo @xterm/xterm
python3 docs/demo/terminal_demo.py png docs/demo/demo.json
python3 docs/demo/terminal_demo.py gif docs/demo/demo.json
```

Look at the files in `docs/demo/out/`, then copy the ones you want to `docs/images/`. For a video, check the contact sheet first:

```sh
python3 docs/demo/terminal_demo.py sheet docs/demo/demo.json
python3 docs/demo/terminal_demo.py video docs/demo/demo.json
```
