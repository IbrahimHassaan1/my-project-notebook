"""Tests for preprocessing geometry and id->text decoding.

These do not call ``load_models`` (no inference), so they stay quick and avoid
needing the GPU; they only guard the parts that silently break recognition if
wrong: the tensor orientation/range and the id offset.
"""

import numpy as np

from htr_agent.config import settings
from htr_agent.htr.preprocessing import prepare_from_array
from htr_agent.htr.recognizer import ids_to_text

_s = settings()


def test_prepare_from_array_shape_and_range():
    array = np.random.default_rng(0).integers(0, 256, size=(80, 50)).astype(np.uint8)
    tensor = prepare_from_array(array)
    # distortion_free_resize transposes to (w, h, 1) == (128, 32, 1).
    assert tuple(tensor.shape) == (_s.image_wh[0], _s.image_wh[1], 1)
    values = tensor.numpy()
    assert values.min() >= 0.0 and values.max() <= 1.0


def test_ids_to_text_stops_at_specials():
    characters = _s.characters
    hi_ids = [
        _s.num_specials + characters.index("H"),
        _s.num_specials + characters.index("i"),
        _s.eos_id,
        _s.num_specials + characters.index("X"),  # must be ignored (after EOS)
    ]
    assert ids_to_text(hi_ids) == "Hi"


def test_ids_to_text_ignores_out_of_range():
    assert ids_to_text([_s.pad_id]) == ""
    assert ids_to_text([9999]) == ""
