"""Manual end-to-end smoke test: load the real models and run one recognition.

Not part of pytest (loading TensorFlow + the ``.keras`` files is slow). Run from
the project root with the venv:  ``python -m htr_agent.smoke``

Verifies the two things most likely to be wrong in a fresh process:
1. the encoder/decoder ``.keras`` files load with our reconstructed custom objects;
2. the prepared image tensor actually matches the encoder's expected input shape.
"""

from __future__ import annotations

import numpy as np

from .config import settings
from .htr import recognizer


def main() -> None:
    settings_ = settings()
    encoder, decoder = recognizer.load_models()

    print("encoder inputs:", [(tuple(i.shape), i.dtype) for i in encoder.inputs])
    print("encoder output:", encoder.output_shape)
    print("decoder inputs:", [(tuple(i.shape), i.dtype) for i in decoder.inputs])
    print("decoder output:", decoder.output_shape)

    # A synthetic "word": dark vertical bars on a white background.
    crop = np.full((32, 120), 255, dtype=np.uint8)
    for x in (10, 30, 50, 70):
        crop[8:24, x:x + 8] = 0

    hypotheses = recognizer.recognize_word_array(crop)
    print("top hypotheses:", hypotheses[:3])

    assert hypotheses, "beam search returned no hypotheses"
    best_text = hypotheses[0][0]
    assert set(best_text) <= set(settings_.characters), "decoded characters outside charset"
    print("OK -- model loaded and recognized:", repr(best_text))


if __name__ == "__main__":
    main()
