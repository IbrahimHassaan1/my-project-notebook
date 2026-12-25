"""Best-effort page segmentation: split a handwritten page into word crops.

The HTR model is word-level (IAM single-word crops), so a whole page has to be
cut into words first. This uses classical layout analysis rather than a
detection model, to stay dependency-light and fully offline:

1. grayscale -> Otsu threshold -> a boolean "ink" mask (auto-detect polarity);
2. horizontal projection to find text lines (merging small vertical gaps);
3. vertical projection within each line to find words (merging intra-word gaps).

Crops are rendered black-ink-on-white to match the training images and drop the
faint paper ruling. Returned in reading order (top->bottom, left->right). This is
explicitly a v1 heuristic; quality can be raised without touching callers.
"""

from __future__ import annotations

import io

import numpy as np
from PIL import Image


def _otsu_threshold(gray: np.ndarray) -> int:
    """Between-class-variance Otsu threshold computed from a 256-bin histogram."""
    hist, _ = np.histogram(gray, bins=256, range=(0, 256))
    total = int(gray.size)
    sum_total = float(np.dot(np.arange(256), hist))
    sum_bg = 0.0
    w_bg = 0
    best_t, best_var = 0, -1.0
    for t in range(256):
        w_bg += int(hist[t])
        if w_bg == 0:
            continue
        w_fg = total - w_bg
        if w_fg == 0:
            break
        sum_bg += t * float(hist[t])
        mean_bg = sum_bg / w_bg
        mean_fg = (sum_total - sum_bg) / w_fg
        var = w_bg * w_fg * (mean_bg - mean_fg) ** 2
        if var > best_var:
            best_var, best_t = var, t
    return best_t


def _runs(mask: np.ndarray, gap: int, min_len: int) -> list[tuple[int, int]]:
    """Contiguous ``True`` runs of a 1-D boolean mask, merged across gaps <= ``gap``."""
    indices = np.flatnonzero(mask)
    if indices.size == 0:
        return []
    runs: list[tuple[int, int]] = []
    start = prev = int(indices[0])
    for raw in indices[1:]:
        i = int(raw)
        if i - prev > gap + 1:
            runs.append((start, prev + 1))
            start = i
        prev = i
    runs.append((start, prev + 1))
    return [(a, b) for a, b in runs if (b - a) >= min_len]


def _bbox(sub: np.ndarray) -> tuple[int, int, int, int]:
    rows = np.flatnonzero(sub.any(axis=1))
    cols = np.flatnonzero(sub.any(axis=0))
    if rows.size == 0 or cols.size == 0:
        return 0, 1, 0, 1
    return int(rows[0]), int(rows[-1]) + 1, int(cols[0]), int(cols[-1]) + 1


def segment_page(
    png_bytes: bytes,
    line_gap: int | None = None,
    word_gap: int | None = None,
    min_word_px: int = 6,
    pad: int = 6,
) -> list[np.ndarray]:
    """Return a list of uint8 ``(h, w)`` word crops (black ink on white)."""
    image = Image.open(io.BytesIO(png_bytes)).convert("L")
    gray = np.asarray(image, dtype=np.uint8)
    if gray.size == 0:
        return []

    threshold = _otsu_threshold(gray)
    ink = gray <= threshold
    if ink.mean() > 0.5:  # majority "ink" means polarity is inverted; fix it
        ink = ~ink

    height, width = ink.shape
    if line_gap is None:
        line_gap = max(4, height // 40)
    if word_gap is None:
        word_gap = max(10, width // 40)

    crops: list[np.ndarray] = []
    for r0, r1 in _runs(ink.sum(axis=1) > 0, gap=line_gap, min_len=2):
        band = ink[r0:r1]
        for c0, c1 in _runs(band.sum(axis=0) > 0, gap=word_gap, min_len=min_word_px):
            word = band[:, c0:c1]
            y0, y1, x0, x1 = _bbox(word)
            tight = word[y0:y1, x0:x1]
            if tight.size == 0:
                continue
            rendered = np.where(tight, 0, 255).astype(np.uint8)
            rendered = np.pad(rendered, pad, mode="constant", constant_values=255)
            crops.append(rendered)
    return crops
