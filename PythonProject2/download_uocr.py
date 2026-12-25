"""Resumable downloader for the Unlimited-OCR GGUF files.

Uses plain `requests` (already in the venv) with HTTP Range resume so a torn
download does not have to restart from zero. Writes into _ocr_runtime/models.
"""
import sys
import time
from pathlib import Path

import requests

BASE = "https://huggingface.co/sahilchachra/Unlimited-OCR-GGUF/resolve/main"
OUT = Path(__file__).parent / "_ocr_runtime" / "models"
OUT.mkdir(parents=True, exist_ok=True)

FILES = [
    "mmproj-Unlimited-OCR-F16.gguf",
    "Unlimited-OCR-Q4_K_M.gguf",
]


def download(name: str) -> None:
    dst = OUT / name
    url = f"{BASE}/{name}"
    for attempt in range(1, 40):
        pos = dst.stat().st_size if dst.exists() else 0
        headers = {"Range": f"bytes={pos}-"} if pos else {}
        try:
            with requests.get(url, headers=headers, stream=True,
                              timeout=120, allow_redirects=True) as r:
                if r.status_code not in (200, 206):
                    print(f"[{name}] unexpected status {r.status_code}", flush=True)
                    time.sleep(5)
                    continue
                total = int(r.headers.get("content-length", 0)) + pos
                mode = "ab" if pos and r.status_code == 206 else "wb"
                if mode == "wb":
                    pos = 0
                with dst.open(mode) as f:
                    for chunk in r.iter_content(chunk_size=1 << 20):
                        if chunk:
                            f.write(chunk)
                            pos += len(chunk)
                            if pos % (32 << 20) < (1 << 20):
                                pct = 100 * pos / total if total else 0
                                print(f"[{name}] {pos>>20} MB ({pct:.0f}%)",
                                      flush=True)
            if pos >= total and total:
                print(f"[{name}] DONE {pos} bytes", flush=True)
                return
        except Exception as e:  # noqa: BLE001 - keep resuming on any net error
            print(f"[{name}] attempt {attempt} err: {e}", flush=True)
            time.sleep(5)
    print(f"[{name}] GAVE UP", flush=True)
    sys.exit(1)


if __name__ == "__main__":
    for fn in FILES:
        download(fn)
    print("ALL MODELS DOWNLOADED", flush=True)
