#!/usr/bin/env bash
# Drive the real hfget in tmux and save each screen in captures/.
# Usage: docs/demo/capture.sh [path/to/hfget]
set -euo pipefail
cd "$(dirname "$0")"
here=$PWD

if [[ ${1:-} != --inside ]]; then
  app=$(realpath -- "${1:-../../target/release/hfget}")
  [[ -x $app ]] || { echo "hfget not found: $app. Run cargo build --release first." >&2; exit 1; }
  for c in tmux python3 unshare; do
    command -v "$c" >/dev/null || { echo "$c is required" >&2; exit 1; }
  done
  # The simulated GPU and drive exist only in a private namespace: no root, no change to this machine.
  exec unshare --user --map-root-user --mount --pid --fork --kill-child "$here/capture.sh" --inside "$app"
fi

app=$2
port=8099
work=$(mktemp -d "$here/.work.XXXXXX")
trap 'tmux -S "$work/tmux" kill-server 2>/dev/null || true; umount -l "$drive/Models" 2>/dev/null || true; rm -rf "$work"' EXIT

# Simulated drive: hfget needs a mount under one of these folders.
drive=
for d in /mnt /media; do [[ -d $d ]] && { drive=$d; break; }; done
[[ $drive ]] || { echo "No /mnt or /media folder. Create it once: sudo mkdir /mnt" >&2; exit 1; }
mount -t tmpfs demo "$drive"
mkdir -p "$drive/Models" "$work/drive" "$work/home"
mount --bind "$work/drive" "$drive/Models"
if (( $(df --output=avail -B1 "$work" | tail -1) < 14000000000 )); then
  echo "14 GB of free space are needed during the capture" >&2; exit 1
fi

# Simulated GPU: idle Radeon RX 9070 series, 15.9 GiB.
mount -t tmpfs demo /sys/class
pci=/sys/class/pci/0000:03:00.0
mkdir -p "$pci/hwmon/hwmon3" /sys/class/drm/card1
ln -s "$pci" /sys/class/drm/card1/device
while read -r file value; do echo "$value" > "$pci/$file"; done <<'VALUES'
mem_info_vram_total 17095983104
mem_info_vram_used 1288490188
device 0x7550
gpu_busy_percent 7
mem_busy_percent 2
hwmon/hwmon3/name amdgpu
hwmon/hwmon3/temp1_input 41000
hwmon/hwmon3/temp2_input 47000
hwmon/hwmon3/temp3_input 58000
hwmon/hwmon3/power1_average 34000000
hwmon/hwmon3/fan1_input 0
hwmon/hwmon3/freq1_input 612000000
hwmon/hwmon3/freq2_input 772000000
VALUES

python3 mock_hub.py "$port" &
sleep 1
kill -0 $! 2>/dev/null || { echo "Port $port is already in use" >&2; exit 1; }

t() { tmux -S "$work/tmux" "$@"; }
n=0
shot() {  # shot NAME: save the screen and the cursor
  n=$((n + 1))
  local f; f=captures/$(printf %03d "$n")_$1
  t capture-pane -p -e -t demo > "$f.ans"
  t display -p -t demo '#{cursor_flag} #{cursor_x} #{cursor_y}' > "$f.cur"
}
key() { t send-keys -t demo "$@"; sleep 0.3; }
wait_for() {  # wait_for TEXT: stop if the screen never shows it
  for _ in $(seq 100); do
    t capture-pane -p -t demo | grep -qF -- "$1" && return
    sleep 0.1
  done
  echo "Screen never showed: $1" >&2; exit 1
}

rm -rf captures; mkdir captures
# A clean environment: no token, no personal setting and no personal path in the images.
env -i PATH="$PATH" TERM=xterm-256color LANG=C.UTF-8 HOME="$work/home" USER=alex \
  HFGET_DIR="$drive/Models/llm" HFGET_NO_UPDATE_CHECK=1 HF_ENDPOINT="http://127.0.0.1:$port" \
  tmux -S "$work/tmux" -f /dev/null new-session -d -s demo -x 100 -y 28 "$app"
t set -g status off
t resize-window -t demo -x 100 -y 28
wait_for "Destination folder"; sleep 0.5

shot form
for c in Q w e n 3 - 1 4 B; do key -l -- "$c"; shot type; done
key F4;    shot searching
wait_for "40 repositories";        shot results
key Down;  shot results
key Enter; wait_for "Summary"; sleep 0.3; shot select
for _ in $(seq 31); do key Down; shot scroll; done
key End;   shot toolarge
key Home;  key Space; shot selected
key F5;    wait_for "VRAM clock"; sleep 1; shot gpu
key Escape; key Enter
echo "Recording the download, about two minutes…"
for _ in $(seq 300); do
  shot dl
  grep -qF "Download verified" "captures/$(printf %03d $n)_dl.ans" && break
  sleep 0.9
done
f=captures/$(printf %03d $n)
grep -qF "Download verified" "${f}_dl.ans" || { echo "The download did not finish" >&2; exit 1; }
mv "${f}_dl.ans" "${f}_done.ans"; mv "${f}_dl.cur" "${f}_done.cur"
key q
echo "$n screens saved in docs/demo/captures/"
