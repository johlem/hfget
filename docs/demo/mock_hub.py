#!/usr/bin/env python3
"""Local stand-in for the Hugging Face API, used only to record the demo.

Repository names, file names and sizes were read from Hugging Face in December 2026.
File contents are zeros, so nothing is downloaded from the Internet.
"""
import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SPEED = 118e6  # bytes per second
COMMIT = "a04a82c4739b3ef5fa6da7d10261db2c67dd1985"
SELECTED = "Qwen3-14B-Q6_K.gguf"
# SHA-256 of 12121938304 zero bytes: the size of SELECTED, so hfget really verifies it.
ZEROS_SHA256 = "6222295020fe5356e4995b947d034eb6e1ae236115ebe9a039c272cfad5ab152"

REPOS = """
    Qwen/Qwen3-14B-GGUF
    unsloth/Qwen3-14B-GGUF
    bartowski/huihui-ai_Qwen3-14B-abliterated-GGUF
    SakuraLLM/Sakura-14B-Qwen3-v2.0beta1-GGUF
    mradermacher/Huihui-Qwen3-14B-abliterated-v2-GGUF
    lmstudio-community/Qwen3-14B-GGUF
    bartowski/mlabonne_Qwen3-14B-abliterated-GGUF
    bartowski/Qwen_Qwen3-14B-GGUF
    MaziyarPanahi/Qwen3-14B-GGUF
    ggml-org/Qwen3-14B-GGUF
    RootMonsteR/Qwen3-14B-Abliterated-GGUF
    mradermacher/Qwen3.8-14B-Instruct-Turbo-GGUF
    tvall43/Qwen3.6-14B-A3B-FableVibes-GGUF
    mradermacher/Huihui-Qwen3-14B-abliterated-v2-i1-GGUF
    mradermacher/Qwen3-14B-abliterated-GGUF
    TeichAI/Qwen3-14B-Claude-4.5-Opus-High-Reasoning-Distill-GGUF
    mradermacher/Tenet-14B-Qwen3-Unslop-v2-i1-GGUF
    Alcoft/soob3123_amoral-qwen3-14B-GGUF
    mradermacher/Qwen3-14B-Uncensored-GGUF
    mradermacher/Qwen3.8-14B-Instruct-Turbo-i1-GGUF
    BuildmindAI/Roleplay-Empire-v5-Qwen3-14B
    mradermacher/VellumMini-0.1-Qwen3-14B-i1-GGUF
    geoffmunn/Qwen3-14B-f16
    mradermacher/Qwen3-14B-abliterated-TIES-i1-GGUF
    unsloth/Qwen3-14B-128K-GGUF
    kevinhh1111/Qwen3-14B-abliterated-Q4_K_M-GGUF
    mr-andrey-isachenko/Tenet-Qwen3-14B-Abliterated-Unslop-v2-GGUF
    TeichAI/Qwen3-14B-GPT-5.2-High-Reasoning-Distill-GGUF
    SakuraLLM/Sakura-14B-Qwen3-v1.5-GGUF
    mr-andrey-isachenko/Tenet-14B-Qwen3-Unslop-v2
    mradermacher/Qwen3-14B-DarkFusion-test0-GGUF
    bartowski/Goekdeniz-Guelmez_Josiefied-Qwen3-14B-abliterated-v3-GGUF
    mradermacher/Qwen3-14B-Antic-i1-GGUF
    mradermacher/Qwen3-14B-heretic-GGUF
    mradermacher/VellumMini-0.1-Qwen3-14B-GGUF
    mradermacher/Qwen3-14B-NSFW-FDA-GGUF
    mradermacher/Vitus-Qwen3-14B-GGUF
    mradermacher/R3-Qwen3-14B-4k-GGUF
    mradermacher/InnerVerse-Qwen3-14B-v1-GGUF
    mradermacher/Qwen3-14B-KE-strict-r32-full-GGUF
""".split()

WEIGHTS = {f"Qwen3-14B-{quant}.gguf": int(size) for quant, size in (line.split() for line in """
    BF16 29543424160
    IQ4_NL 8541363584
    IQ4_XS 8135040384
    Q2_K 5753984384
    Q2_K_L 5936307584
    Q3_K_M 7321313664
    Q3_K_S 6657106304
    Q4_0 8543001984
    Q4_1 9389522304
    Q4_K_M 9001753984
    Q4_K_S 8573476224
    Q5_K_M 10514570624
    Q5_K_S 10263895424
    Q6_K 12121938304
    Q8_0 15698534784
    UD-IQ1_M 4064814464
    UD-IQ1_S 3827369344
    UD-IQ2_M 5425956224
    UD-IQ2_XXS 4470113664
    UD-IQ3_XXS 6013732224
    UD-Q2_K_XL 6067584384
    UD-Q3_K_XL 7593917824
    UD-Q4_K_XL 9159818624
    UD-Q5_K_XL 10546437504
    UD-Q6_K_XL 13285990784
    UD-Q8_K_XL 18754560384
""".strip().splitlines())}

SMALL = {".gitattributes": 3109, "README.md": 19970, "config.json": 754,
         "imatrix_unsloth.dat": 7709775, "params": 178, "template": 1482}


def tree():
    for path, size in WEIGHTS.items():
        oid = ZEROS_SHA256 if path == SELECTED else "0" * 64
        yield {"type": "file", "path": path, "size": size, "lfs": {"size": size, "oid": oid}}
    for path, size in SMALL.items():
        yield {"type": "file", "path": path, "size": size}


class Hub(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def head(self, length):
        self.send_response(200)
        self.send_header("Content-Length", str(length))
        self.end_headers()

    def do_GET(self):
        if "/resolve/" in self.path:
            return self.weights((WEIGHTS | SMALL)[self.path.rsplit("/", 1)[1]])
        time.sleep(0.6)  # leaves time to see the loading message
        if "search=" in self.path:
            answer = [{"id": r} for r in REPOS]
        elif "/revision/" in self.path:
            answer = {"sha": COMMIT}
        else:
            answer = list(tree())
        body = json.dumps(answer).encode()
        self.head(len(body))
        self.wfile.write(body)

    def weights(self, size):
        self.head(size)
        block, sent, start = bytes(1 << 20), 0, time.monotonic()
        try:
            while sent < size:
                n = min(len(block), size - sent)
                self.wfile.write(block[:n])
                sent += n
                time.sleep(max(0, sent / SPEED - (time.monotonic() - start)))
        except OSError:
            pass  # hfget was closed


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Hub).serve_forever()
