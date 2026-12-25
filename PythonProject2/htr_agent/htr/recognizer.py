"""Model loading and seq2seq beam-search recognition.

The encoder/decoder ``.keras`` files are loaded once (memoized) with the custom
objects they need, then a word crop is run through the same beam search the
notebook used, returning an n-best list of ``(text, log_prob)``. Decoding maps a
token id to ``characters[id - num_specials]`` and stops on PAD/BOS/EOS, exactly
as ``ids_to_text`` does in the notebook.
"""

from __future__ import annotations

from functools import lru_cache

import numpy as np
import tensorflow as tf

from ..config import DECODER_KERAS, ENCODER_KERAS, settings
from ..keras_objects import CUSTOM_OBJECTS
from .preprocessing import prepare_from_array, prepare_from_bytes

_s = settings()


@lru_cache(maxsize=1)
def load_models() -> tuple:
    """Load (encoder, decoder) once per process. Call lazily so import is cheap."""
    encoder = tf.keras.models.load_model(
        ENCODER_KERAS, custom_objects=CUSTOM_OBJECTS, compile=False, safe_mode=False)
    decoder = tf.keras.models.load_model(
        DECODER_KERAS, custom_objects=CUSTOM_OBJECTS, compile=False, safe_mode=False)
    return encoder, decoder


def ids_to_text(ids) -> str:
    """Decode token ids to text, stopping at the first PAD/BOS/EOS."""
    chars: list[str] = []
    for raw in ids:
        token = int(raw)
        if token in (_s.pad_id, _s.bos_id, _s.eos_id):
            break
        char_index = token - _s.num_specials
        if 0 <= char_index < _s.num_chars:
            chars.append(_s.characters[char_index])
    return "".join(chars)


def beam_search(image_tensor: tf.Tensor, beam_width=None, max_len=None) -> list[tuple[str, float]]:
    """Return the n-best ``[(text, log_prob), ...]`` for one prepared image tensor."""
    encoder, decoder = load_models()
    beam_width = beam_width or _s.beam_width
    max_len = max_len or _s.max_len_seq2seq

    memory = encoder(tf.expand_dims(image_tensor, 0), training=False)  # (1, T, D)
    beams: list[tuple[list[int], float, bool]] = [([_s.bos_id], 0.0, False)]

    for _ in range(max_len):
        if all(finished for _, _, finished in beams):
            break
        active = [b for b in beams if not b[2]]
        active_tokens = tf.constant([b[0] for b in active], dtype=tf.int32)
        count = tf.shape(active_tokens)[0]
        mem = tf.repeat(memory, repeats=count, axis=0)
        logits = decoder([mem, active_tokens], training=False)
        log_probs = tf.nn.log_softmax(logits[:, -1, :], axis=-1)
        topk_lp, topk_ids = tf.math.top_k(log_probs, k=beam_width)

        new_beams: list[tuple[list[int], float, bool]] = []
        for i, (ids, lp, _) in enumerate(active):
            for k in range(beam_width):
                next_id = int(topk_ids[i, k].numpy())
                new_lp = lp + float(topk_lp[i, k].numpy())
                new_beams.append((ids + [next_id], new_lp, next_id == _s.eos_id))

        prev_finished = [b for b in beams if b[2]]
        all_beams = prev_finished + new_beams
        all_beams.sort(key=lambda b: b[1] / (len(b[0]) ** 0.6), reverse=True)
        beams = all_beams[:beam_width]

    return [(ids_to_text(ids[1:]), lp) for ids, lp, _ in beams]


def recognize_word_bytes(png_bytes: bytes) -> list[tuple[str, float]]:
    """Recognize a single word given as PNG bytes -> n-best hypotheses."""
    return beam_search(prepare_from_bytes(png_bytes))


def recognize_word_array(arr: np.ndarray) -> list[tuple[str, float]]:
    """Recognize a single word given as a uint8 grayscale crop -> n-best hypotheses."""
    return beam_search(prepare_from_array(arr))
