"""Custom Keras objects required to ``load_model`` the saved encoder/decoder.

The seq2seq architecture (see handwritten-text-recognition-1_3-fixed.ipynb)
uses a ``Lambda(dense_guard)`` layer and a ``LearnedPositionalEncoding`` layer,
so re-loading the ``.keras`` files in a fresh process needs these definitions to
be importable and passed via ``custom_objects`` (with ``safe_mode=False`` for the
Lambda layers). ``masked_sparse_ce`` and ``WarmupCosineSchedule`` are carried for
completeness (they belong to the compiled training graph, not inference).
"""

from __future__ import annotations

import math

import tensorflow as tf

from .config import settings

_s = settings()
# Training-only globals the loss closure referenced; harmless at inference.
VOCAB_SIZE = _s.num_chars + _s.num_specials  # 76 + 4 == 80
LABEL_SMOOTHING = 0.1
PAD_ID = _s.pad_id


def dense_guard(x):
    """Return a dense copy of x if it's a SparseTensor, otherwise x."""
    if isinstance(x, tf.SparseTensor):
        return tf.sparse.to_dense(x)
    return x


class LearnedPositionalEncoding(tf.keras.layers.Layer):
    def __init__(self, max_len, d_model, **kwargs):
        super().__init__(**kwargs)
        self.max_len = max_len
        self.d_model = d_model
        self.emb = tf.keras.layers.Embedding(max_len, d_model)

    def call(self, x):
        if isinstance(x, tf.SparseTensor):
            x = tf.sparse.to_dense(x)
        length = tf.shape(x)[1]
        positions = tf.range(length)
        return x + self.emb(positions)[None, :, :]

    def get_config(self):
        cfg = super().get_config()
        cfg.update({"max_len": self.max_len, "d_model": self.d_model})
        return cfg


class WarmupCosineSchedule(tf.keras.optimizers.schedules.LearningRateSchedule):
    """Linear warm-up to peak_lr, then cosine decay to min_lr."""

    def __init__(self, peak_lr, warmup_steps, total_steps, min_lr=1e-6):
        super().__init__()
        self.peak_lr = float(peak_lr)
        self.warmup_steps = int(warmup_steps)
        self.total_steps = int(total_steps)
        self.min_lr = float(min_lr)

    def __call__(self, step):
        step = tf.cast(step, tf.float32)
        warmup = tf.cast(self.warmup_steps, tf.float32)
        total = tf.cast(self.total_steps, tf.float32)
        warm_lr = self.peak_lr * (step + 1.0) / warmup
        progress = tf.clip_by_value(
            (step - warmup) / tf.maximum(total - warmup, 1.0), 0.0, 1.0)
        cos_lr = self.min_lr + 0.5 * (self.peak_lr - self.min_lr) * (
            1.0 + tf.cos(math.pi * progress))
        return tf.where(step < warmup, warm_lr, cos_lr)

    def get_config(self):
        return {"peak_lr": self.peak_lr, "warmup_steps": self.warmup_steps,
                "total_steps": self.total_steps, "min_lr": self.min_lr}


def masked_sparse_ce(y_true, y_pred):
    """y_true: (B, L) int32 ids; y_pred: (B, L, V) logits."""
    y_true = tf.cast(y_true, tf.int32)
    loss = tf.keras.losses.sparse_categorical_crossentropy(
        y_true, y_pred, from_logits=True)
    if LABEL_SMOOTHING > 0:
        smooth_pos = LABEL_SMOOTHING
        smooth_neg = LABEL_SMOOTHING / tf.cast(VOCAB_SIZE, loss.dtype)
        y_onehot = tf.one_hot(y_true, VOCAB_SIZE)
        y_smooth = y_onehot * (1 - smooth_pos) + smooth_neg
        logp = tf.nn.log_softmax(y_pred, axis=-1)
        loss = -tf.reduce_sum(y_smooth * logp, axis=-1)
    mask = tf.cast(tf.not_equal(y_true, PAD_ID), loss.dtype)
    loss = loss * mask
    return tf.reduce_sum(loss) / tf.maximum(tf.reduce_sum(mask), 1.0)


CUSTOM_OBJECTS = {
    "LearnedPositionalEncoding": LearnedPositionalEncoding,
    "dense_guard": dense_guard,
    "masked_sparse_ce": masked_sparse_ce,
    "WarmupCosineSchedule": WarmupCosineSchedule,
}
