"""Tests for page segmentation -- pure numpy/PIL, no model load."""

import io

import numpy as np
from PIL import Image

from htr_agent.htr.segment import _otsu_threshold, _runs, segment_page


def _png(gray: np.ndarray) -> bytes:
    buf = io.BytesIO()
    Image.fromarray(gray, mode="L").save(buf, format="PNG")
    return buf.getvalue()


def test_runs_merges_small_gaps_and_splits_large_ones():
    mask = np.array([True, True, False, True, True])
    assert _runs(mask, gap=1, min_len=1) == [(0, 5)]
    assert _runs(mask, gap=0, min_len=1) == [(0, 2), (3, 5)]


def test_otsu_separates_two_modes():
    # Real page pixels are noisy/antialiased, so the between-class variance has a
    # unique interior maximum (a flat two-valued image would plateau at the edge).
    rng = np.random.default_rng(0)
    ink = rng.normal(30, 10, 600)
    background = rng.normal(220, 10, 400)
    sample = np.clip(np.concatenate([ink, background]), 0, 255).astype(np.uint8)
    assert 45 < _otsu_threshold(sample) < 200


def test_blank_page_yields_no_words():
    blank = np.full((100, 200), 255, dtype=np.uint8)
    assert segment_page(_png(blank)) == []


def test_two_words_are_split_in_reading_order():
    page = np.full((60, 240), 255, dtype=np.uint8)
    page[20:40, 20:60] = 0      # word 1
    page[20:40, 120:180] = 0    # word 2 (large gap -> separate crop)
    crops = segment_page(_png(page))
    assert len(crops) == 2
    assert all(c.dtype == np.uint8 and c.ndim == 2 for c in crops)
    # left word crop should be narrower than the right one (40 vs 60 px, + pad)
    assert crops[0].shape[1] < crops[1].shape[1]


def test_two_lines_are_both_returned():
    page = np.full((120, 200), 255, dtype=np.uint8)
    page[10:30, 20:120] = 0    # line 1
    page[70:90, 20:120] = 0    # line 2 (big vertical gap -> separate line band)
    crops = segment_page(_png(page))
    assert len(crops) == 2
