"""Image preprocessing that reproduces the training pipeline exactly.

The encoder was trained on word images processed by ``preprocess_image``:
decode PNG as single-channel uint8 -> ``distortion_free_resize`` (aspect-preserving
resize into (h, w), center-pad, transpose to (w, h, 1), horizontal flip) -> float
in [0, 1] (white background ~1.0, dark ink ~0.0, black padding 0.0). Any deviation
here (orientation, the flip, the pad value) silently wrecks recognition, so this
file is a verbatim port from handwritten-text-recognition-1_3-fixed.ipynb.
"""

from __future__ import annotations

import numpy as np
import tensorflow as tf

from ..config import settings

_s = settings()


def distortion_free_resize(image, img_size):
    """Port of the notebook helper. ``img_size`` is ``(w, h)``."""
    w, h = img_size
    image = tf.image.resize(image, size=(h, w), preserve_aspect_ratio=True)
    pad_height = h - tf.shape(image)[0]
    pad_width = w - tf.shape(image)[1]

    if pad_height % 2 != 0:
        height = pad_height // 2
        pad_height_top, pad_height_bottom = height + 1, height
    else:
        pad_height_top = pad_height_bottom = pad_height // 2

    if pad_width % 2 != 0:
        width = pad_width // 2
        pad_width_left, pad_width_right = width + 1, width
    else:
        pad_width_left = pad_width_right = pad_width // 2

    image = tf.pad(image, paddings=[
        [pad_height_top, pad_height_bottom],
        [pad_width_left, pad_width_right],
        [0, 0],
    ])
    image = tf.transpose(image, perm=[1, 0, 2])
    image = tf.image.flip_left_right(image)
    return image


def prepare_from_array(arr: np.ndarray, img_wh=None) -> tf.Tensor:
    """A single-channel uint8 ``(H, W)`` crop -> the ``(w, h, 1)`` float tensor.

    ``arr`` must already be black-ink-on-white-background (what ``segment``
    produces), matching the IAM word images the model saw.
    """
    img_wh = img_wh or _s.image_wh
    image = tf.convert_to_tensor(arr, dtype=tf.uint8)
    if image.shape.rank == 2:
        image = image[..., None]
    image = distortion_free_resize(image, img_wh)
    return tf.cast(image, tf.float32) / 255.0


def prepare_from_bytes(png_bytes: bytes, img_wh=None) -> tf.Tensor:
    """Decode PNG bytes (any color type) to grayscale and prepare the tensor."""
    img_wh = img_wh or _s.image_wh
    image = tf.io.decode_png(tf.constant(png_bytes), channels=1)
    image = distortion_free_resize(image, img_wh)
    return tf.cast(image, tf.float32) / 255.0
