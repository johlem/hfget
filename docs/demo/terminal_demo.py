#!/usr/bin/env python3
"""Turn tmux captures of a real terminal app into PNG, GIF and MP4 demos.

Needs: python3 with playwright (Chromium) and Pillow, ffmpeg, npm package @xterm/xterm.

  terminal_demo.py png   demo.json          still images for a README
  terminal_demo.py gif   demo.json          animation for a README
  terminal_demo.py sheet demo.json          contact sheet: look at it before the video
  terminal_demo.py video demo.json          1080p MP4 for x.com

A capture is NAME.ans, made with:  tmux capture-pane -p -e -t SESSION > 001_search.ans
Optional cursor, in NAME.cur:      tmux display -p -t SESSION '#{cursor_flag} #{cursor_x} #{cursor_y}'
Paths in demo.json are relative to that file. See demo.example.json.
"""
import asyncio, glob, io, json, os, subprocess, sys

from PIL import Image, ImageDraw, ImageFont

THEME = {"background": "#11151c", "foreground": "#d5dbe6", "black": "#11151c", "red": "#e5534b",
         "green": "#57c98a", "yellow": "#e6c15a", "blue": "#5a9cf0", "magenta": "#b98af0",
         "cyan": "#3fc6d8", "white": "#d5dbe6", "brightBlack": "#6a7487", "brightRed": "#ff7b72",
         "brightWhite": "#ffffff", "cursor": "#3fc6d8"}
BG, ACCENT, INK, MUTED = (9, 12, 17), (63, 198, 216), (236, 241, 248), (138, 150, 168)
W, H, FPS = 1920, 1080, 30
SCALE = 3  # frames are rendered at 3x, then reduced


def die(message):
    sys.exit(f"terminal_demo: {message}")


def load(path):
    base = os.path.dirname(os.path.abspath(path))
    with open(path, encoding="utf-8") as f:
        conf = json.load(f)
    at = lambda p: os.path.join(base, p)
    conf["captures"], conf["output"], conf["xterm"] = map(at, (conf["captures"], conf["output"], conf["xterm"]))
    os.makedirs(conf["output"], exist_ok=True)
    return conf


def match(conf, pattern):
    """Capture files for a glob such as '*_search', in name order."""
    found = sorted(glob.glob(os.path.join(conf["captures"], pattern + ".ans")))
    return found or die(f"no capture matches {pattern!r}")


def timeline(conf, shots):
    """[(file, seconds)]: the seconds of a shot are shared between its captures."""
    out = []
    for s in shots:
        files = match(conf, s["match"])
        out += [(f, s["seconds"] / len(files)) for f in files]
    return out


async def _render(conf, files, out_dir):
    from playwright.async_api import async_playwright
    x = conf["xterm"]
    if not os.path.isfile(f"{x}/lib/xterm.js"):
        die(f"xterm.js not found in {x}: run npm install @xterm/xterm")
    page_html = """<!doctype html><meta charset=utf-8><style>
body{margin:0;background:transparent}
#w{display:inline-block;background:#11151c;border-radius:10px;border:1px solid #2b3240;overflow:hidden}
#b{height:32px;background:#1b212c;display:flex;align-items:center;gap:8px;padding:0 14px;color:#8a94a6;font:13px sans-serif}
#b i{width:11px;height:11px;border-radius:50%;background:#3a4354}#b span{margin:auto;transform:translateX(-28px)}
#t{padding:10px 12px}.xterm-viewport{overflow:hidden!important}
</style><div id=w><div id=b><i></i><i></i><i></i><span></span></div><div id=t></div></div>"""
    async with async_playwright() as p:
        browser = await p.chromium.launch()
        for f in files:
            with open(f, encoding="utf-8") as h:
                text = h.read().rstrip("\n").replace("\n", "\r\n")
            end, cur = "\x1b[?25l", f[:-4] + ".cur"
            if os.path.isfile(cur):
                flag, cx, cy = open(cur).read().split()
                if flag == "1":
                    end = f"\x1b[{int(cy) + 1};{int(cx) + 1}H"
            page = await browser.new_page(viewport={"width": 2400, "height": 1600}, device_scale_factor=SCALE)
            await page.set_content(page_html)
            await page.add_style_tag(path=f"{x}/css/xterm.css")
            await page.add_script_tag(path=f"{x}/lib/xterm.js")
            await page.evaluate("""([s,name,cols,rows,theme])=>new Promise(done=>{
              document.querySelector('#b span').textContent=name;
              const t=new Terminal({cols,rows,theme,fontFamily:'DejaVu Sans Mono, monospace',fontSize:14,
                lineHeight:1,drawBoldTextInBrightColors:false,cursorBlink:false,cursorInactiveStyle:'block'});
              t.open(document.getElementById('t'));t.write(s,()=>setTimeout(done,120))})""",
                                [text + end, conf["name"], conf["cols"], conf["rows"], THEME])
            tmp = os.path.join(out_dir, "tmp.png")
            await page.locator("#w").screenshot(path=tmp, omit_background=True)
            os.replace(tmp, os.path.join(out_dir, os.path.basename(f)[:-4] + ".png"))
            await page.close()
        await browser.close()


def frames(conf, files):
    """Render the captures that are new or changed; return {capture: png}."""
    cache = os.path.join(conf["output"], ".frames")
    os.makedirs(cache, exist_ok=True)
    png = {f: os.path.join(cache, os.path.basename(f)[:-4] + ".png") for f in files}
    todo = [f for f, p in png.items() if not os.path.exists(p) or os.path.getmtime(p) < os.path.getmtime(f)]
    if todo:
        asyncio.run(_render(conf, todo, cache))
    return png


def shrink(path, k):
    im = Image.open(path).convert("RGBA")
    return im.resize((round(im.width * k / SCALE), round(im.height * k / SCALE)), Image.LANCZOS)


def make_png(conf):
    stills = {name: match(conf, pattern)[-1] for name, pattern in conf["stills"].items()}
    png = frames(conf, list(stills.values()))
    for name, f in stills.items():
        out = os.path.join(conf["output"], name + ".png")
        shrink(png[f], 2).save(out, optimize=True)
        print(out)


def make_gif(conf):
    shots = timeline(conf, conf["gif"])
    png = frames(conf, [f for f, _ in shots])
    ims = []
    for f, _ in shots:
        im = shrink(png[f], 1)
        page = Image.new("RGBA", im.size, "#0d1117")  # GIF has no soft transparency
        page.alpha_composite(im)
        ims.append(page.convert("RGB"))
    # One palette for all frames avoids flicker. Theme colours go in as large swatches,
    # otherwise a colour seen on a single screen is replaced by its nearest neighbour.
    pick, (w, h) = ims[:: max(1, len(ims) // 6)], ims[0].size
    colours = sorted(set(THEME.values()))
    strip = Image.new("RGB", (w, h * (len(pick) + 1)))
    for i, im in enumerate(pick):
        strip.paste(im, (0, i * h))
    for i, c in enumerate(colours):
        strip.paste(c, (i * w // len(colours), h * len(pick), (i + 1) * w // len(colours), h * (len(pick) + 1)))
    palette = strip.quantize(128)
    ims = [im.quantize(palette=palette, dither=0) for im in ims]
    out = os.path.join(conf["output"], "demo.gif")
    ims[0].save(out, save_all=True, append_images=ims[1:], loop=0, optimize=True,
                duration=[max(20, round(s * 1000)) for _, s in shots])
    print(out, f"{os.path.getsize(out) // 1024} KB, {sum(s for _, s in shots):.1f} s")


def font(size, bold=True, mono=False):
    want = ("DejaVu Sans Mono" if mono else "Inter Display") + (":bold" if bold else ":medium")
    path = subprocess.run(["fc-match", "-f", "%{file}", want], capture_output=True, text=True, check=True).stdout
    return ImageFont.truetype(path, size)


class Video:
    def __init__(self, conf):
        v = conf["video"]
        self.scenes, self.end, self.shots, t = v["scenes"], v["end"], [], 0
        self.start = []
        for i, sc in enumerate(self.scenes):
            self.start.append(t)
            for f, s in timeline(conf, sc["shots"]):
                self.shots.append((t, t + s, f, i))
                t += s
        self.t_end, self.total = t, t + self.end.get("seconds", 2.6)
        self.png, self.cache = frames(conf, [s[2] for s in self.shots]), {}
        self.f = {k: font(*a) for k, a in {"title": (92,), "sub": (54, False), "name": (150, True, True),
                                           "line": (66,), "url": (58,), "meta": (44, False), "note": (30, False)}.items()}

    @staticmethod
    def ease(x):
        return 1 - (1 - min(max(x, 0), 1)) ** 3

    def image(self, f):
        if f not in self.cache:
            if len(self.cache) > 3:
                self.cache.clear()
            self.cache[f] = Image.open(self.png[f]).convert("RGBA")
        return self.cache[f]

    def frame(self, t):
        page = Image.new("RGB", (W, H), BG)
        layer = Image.new("RGBA", (W, H), (0, 0, 0, 0))
        d = ImageDraw.Draw(layer)
        if t < self.t_end:
            _, _, f, i = next(s for s in self.shots if s[0] <= t < s[1])
            age, sc, im = t - self.start[i], self.scenes[i], self.image(f)
            place = lambda z: (z, 90 if im.width * z / SCALE > W - 180 else (W - im.width * z / SCALE) / 2)
            z, x = place(sc.get("zoom", 2.5))
            if i:  # the camera moves from the previous scene's framing
                z0, x0 = place(self.scenes[i - 1].get("zoom", 2.5))
                e = self.ease(age / 0.6)
                z, x = z0 + (z - z0) * e, x0 + (x - x0) * e
            k, x, y = z / SCALE, round(x), 236
            cw, ch = min(im.width, int((W - x) / k) + 2), min(im.height, int((H - y) / k) + 2)
            part = im.crop((0, 0, cw, ch)).resize((int(cw * k), int(ch * k)), Image.LANCZOS)
            page.paste(part, (x, y), part)
            e = self.ease(age / 0.35) if i else 1  # first frame is the thumbnail: title already there
            a, y = int(255 * e), 74 + int(18 * (1 - e))
            d.text((90, y), sc["title"], font=self.f["title"], fill=INK + (a,))
            if sc.get("subtitle"):
                x = 120 + self.f["title"].getlength(sc["title"])
                if x + self.f["sub"].getlength(sc["subtitle"]) > W - 40:
                    die(f"scene {i + 1}: title and subtitle are too long for one line")
                d.text((x, y + 39), sc["subtitle"], font=self.f["sub"], fill=ACCENT + (a,))
        else:
            e = self.ease((t - self.t_end) / 0.4)
            a, o, end = int(255 * e), int(20 * (1 - e)), self.end
            half = self.f["name"].getlength(end["name"]) / 2 + 60
            d.rectangle((W / 2 - half, 270 + o, W / 2 + half, 480 + o), fill=ACCENT + (a,))
            d.text((W / 2, 375 + o), end["name"], font=self.f["name"], fill=BG + (a,), anchor="mm")
            for key, y, c in (("line", 590, INK), ("url", 690, ACCENT), ("meta", 790, MUTED), ("note", 1010 - o, MUTED)):
                if end.get(key):
                    d.text((W / 2, y + o), end[key], font=self.f[key], fill=c + (a,), anchor="mm")
        page.paste(layer, (0, 0), layer)
        return page


def make_sheet(conf):
    v = Video(conf)
    ends = v.start[1:] + [v.t_end]
    times = [0] + [t for s, e in zip(v.start, ends) for t in ((s + e) / 2, e - 0.05)] + [v.total - 0.05]
    sheet = Image.new("RGB", (W, H // 2 * ((len(times) + 1) // 2)))
    for i, t in enumerate(times):
        sheet.paste(v.frame(t).resize((W // 2, H // 2), Image.LANCZOS), (i % 2 * W // 2, i // 2 * H // 2))
    out = os.path.join(conf["output"], "sheet.png")
    sheet.save(out)
    print(out, f"video: {v.total:.1f} s")


def make_video(conf):
    v = Video(conf)
    out, tmp = os.path.join(conf["output"], "demo.mp4"), os.path.join(conf["output"], "tmp.mp4")
    enc = subprocess.Popen(
        ["ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS),
         "-i", "-", "-vf", "scale=out_color_matrix=bt709", "-c:v", "libx264", "-preset", "veryfast", "-crf", "16",
         "-pix_fmt", "yuv420p", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
         "-movflags", "+faststart", tmp], stdin=subprocess.PIPE)
    for n in range(int(v.total * FPS)):
        enc.stdin.write(v.frame(n / FPS).tobytes())
    enc.stdin.close()
    if enc.wait():
        die("ffmpeg failed")
    os.replace(tmp, out)
    print(out, f"{v.total:.1f} s, {os.path.getsize(out) // 1024} KB")


if __name__ == "__main__":
    jobs = {"png": make_png, "gif": make_gif, "sheet": make_sheet, "video": make_video}
    if len(sys.argv) != 3 or sys.argv[1] not in jobs:
        print(__doc__, file=sys.stderr)
        sys.exit(2)
    jobs[sys.argv[1]](load(sys.argv[2]))
