"""Unlimited-OCR page recognizer (Baidu Unlimited-OCR via llama.cpp).

Speaks to a locally running ``llama-server`` that hosts the Unlimited-OCR GGUF
(the DeepSeek-OCR architecture) through its OpenAI-compatible ``/v1/chat/completions``
API, sending the whole page as a base64 PNG and reading back the parsed text. This
is a full-page recognizer: unlike the Keras word model it needs no segmentation and
handles connected handwriting much more robustly.

Everything is free and offline; the only requirement is that the llama-server is up
(see ``start_uocr_server.ps1``). If it is unreachable, :func:`recognize_page` raises
:class:`OCRUnavailable` and the agent transparently falls back to the Keras path.
"""

from __future__ import annotations

import base64
import io
import re

import requests

from ..config import settings

_s = settings()


class OCRUnavailable(RuntimeError):
    """Raised when the Unlimited-OCR server can't be reached or returns junk."""


# Unlimited-OCR emits layout detections. llama-server's default (skip_special_tokens)
# removes the <|det|>/<|/det|> delimiters but leaves the surviving form on each line:
#   "<category> [x1, y1, x2, y2]<recognized text>"
# (e.g. "title [33,92,209,172]Inkfinity"). We strip that prefix, drop pure
# image/figure placeholder lines, and clear any residual special tokens so the
# result is clean prose regardless of prompt/grounding mode.
_SPECIAL_RE = re.compile(r"<\|[^|]*\|>")
_BOX_PREFIX_RE = re.compile(
    r"^\s*[A-Za-z_][A-Za-z0-9_]*\s*\[\s*-?\d+(?:\.\d+)?\s*,\s*-?\d+(?:\.\d+)?"
    r"\s*,\s*-?\d+(?:\.\d+)?\s*,\s*-?\d+(?:\.\d+)?\s*\]\s*")
# Same shape as _BOX_PREFIX_RE but with capture groups so we can keep the
# grounding box (per-axis normalized to [0, 1000]) alongside the text.
_LINE_BOX_RE = re.compile(
    r"^\s*(?P<cat>[A-Za-z_][A-Za-z0-9_]*)\s*\[\s*"
    r"(?P<x1>-?\d+(?:\.\d+)?)\s*,\s*(?P<y1>-?\d+(?:\.\d+)?)\s*,\s*"
    r"(?P<x2>-?\d+(?:\.\d+)?)\s*,\s*(?P<y2>-?\d+(?:\.\d+)?)\s*\]\s*"
    r"(?P<text>.*)$")
_NONTEXT_RE = re.compile(r"\[\s*Non-Text\s*\]", re.IGNORECASE)
_PLACEHOLDER_CATS = {"image", "figure", "chart", "formula"}


def clean_output(raw: str) -> str:
    """Strip grounding boxes / special tokens / placeholders, keep the text."""
    raw = _SPECIAL_RE.sub("", raw)
    lines: list[str] = []
    for line in raw.splitlines():
        line = line.strip()
        if not line:
            continue
        m = _BOX_PREFIX_RE.match(line)
        if m:
            category = line[:m.end()].split()[0].lower()
            line = line[m.end():]
            # A box with no trailing text is a pure placeholder (image region).
            if not line.strip() and category in _PLACEHOLDER_CATS:
                continue
        line = _NONTEXT_RE.sub("", line).strip()
        if line:
            lines.append(line)
    return "\n".join(lines).strip()


def _downscale(png_bytes: bytes, max_dim: int) -> bytes:
    """Cap the longest side so CPU vision-token count (and latency) stays low.

    A full-page tablet capture (1200x1920) produces ~1100 image tokens and
    ~100 s of prompt-eval, blowing past the tablet client's 60 s HTTP timeout.
    Large, clear handwriting survives an aggressive downscale, so this trades a
    little resolution for responsiveness. Best-effort: on any failure we
    forward the original bytes untouched.
    """
    if max_dim <= 0:
        return png_bytes
    try:
        from PIL import Image

        img = Image.open(io.BytesIO(png_bytes))
        if max(img.size) <= max_dim:
            return png_bytes
        img.thumbnail((max_dim, max_dim))
        buf = io.BytesIO()
        img.convert("RGB").save(buf, format="PNG")
        return buf.getvalue()
    except Exception:  # noqa: BLE001 - downscaling is an optimization, never fatal
        return png_bytes


def _chat_raw(png_bytes: bytes) -> str:
    """Send one page image to the OCR server, return the raw model content."""
    png_bytes = _downscale(png_bytes, _s.uocr_max_image_dim)
    b64 = base64.b64encode(png_bytes).decode("ascii")
    payload = {
        "model": _s.uocr_model,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": _s.uocr_prompt},
                {"type": "image_url",
                 "image_url": {"url": f"data:image/png;base64,{b64}"}},
            ],
        }],
        "temperature": 0,
        "max_tokens": _s.uocr_max_tokens,
    }
    try:
        response = requests.post(
            f"{_s.uocr_url}/v1/chat/completions", json=payload,
            timeout=_s.uocr_timeout)
        response.raise_for_status()
        data = response.json()
        content = data["choices"][0]["message"]["content"]
    except (requests.RequestException, KeyError, IndexError, ValueError) as exc:
        raise OCRUnavailable(str(exc)) from exc
    return content or ""


def parse_lines(raw_content: str) -> list[dict]:
    """Turn raw OCR output into ordered ``{text, box}`` lines.

    ``box`` is ``[x1, y1, x2, y2]`` per-axis normalized to ``[0, 1000]`` (the
    grounding space Unlimited-OCR emits), or ``None`` for a line that carried no
    box. Placeholder/empty regions are dropped, matching :func:`clean_output`.
    """
    content = _SPECIAL_RE.sub("", raw_content)
    lines: list[dict] = []
    for line in content.splitlines():
        line = line.strip()
        if not line:
            continue
        m = _LINE_BOX_RE.match(line)
        if m:
            category = m.group("cat").lower()
            text = _NONTEXT_RE.sub("", m.group("text")).strip()
            if not text and category in _PLACEHOLDER_CATS:
                continue
            if not text:
                continue
            box = [float(m.group(k)) for k in ("x1", "y1", "x2", "y2")]
            lines.append({"text": text, "box": box})
        else:
            text = _NONTEXT_RE.sub("", line).strip()
            if text:
                lines.append({"text": text, "box": None})
    return lines


def recognize_page_with_boxes(png_bytes: bytes) -> tuple[str, list[dict]]:
    """One OCR pass -> ``(clean_text, lines)`` where lines carry their boxes."""
    content = _chat_raw(png_bytes)
    lines = parse_lines(content)
    text = "\n".join(line["text"] for line in lines).strip()
    return text, lines


def recognize_page(png_bytes: bytes) -> str:
    """Recognize a full page (PNG bytes) -> cleaned text via Unlimited-OCR."""
    return clean_output(_chat_raw(png_bytes))


def available() -> bool:
    """Cheap liveness probe against the llama-server /health endpoint."""
    try:
        return requests.get(f"{_s.uocr_url}/health", timeout=3).status_code == 200
    except requests.RequestException:
        return False
