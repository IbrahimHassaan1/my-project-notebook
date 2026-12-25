"""Load-time configuration: model artifacts, decode constants and service env.

Everything the agent needs to reproduce the notebook's inference behaviour is
read from ``models/htr_config.json`` (charset, image size, special ids) so the
service never re-derives the vocabulary from the IAM dataset. Paths are resolved
relative to this file so the package works no matter the current directory.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass, field
from functools import lru_cache
from pathlib import Path

PKG_DIR = Path(__file__).resolve().parent
PROJECT_DIR = PKG_DIR.parent
MODELS_DIR = PROJECT_DIR / "models"

CONFIG_JSON = MODELS_DIR / "htr_config.json"
TRAIN_VOCAB_TXT = MODELS_DIR / "train_vocab.txt"
ENCODER_KERAS = MODELS_DIR / "htr_encoder.keras"
DECODER_KERAS = MODELS_DIR / "htr_decoder.keras"

# Decoding + dictionary-correction constants, ported verbatim from
# handwritten-text-recognition-1_3-fixed.ipynb so accuracy matches training.
BEAM_WIDTH = 5
LEX_MARGIN = 3.0
LEX_MAX_EDIT = 2
LEX_MIN_LEN = 3


def _env_bool(name: str, default: bool) -> bool:
    raw = os.environ.get(name)
    if raw is None:
        return default
    return raw.strip().lower() in {"1", "true", "yes", "on"}


@dataclass(frozen=True)
class Settings:
    """Runtime settings for the whole agent (decode contract + service env)."""

    characters: tuple[str, ...]
    num_chars: int
    num_specials: int
    pad_id: int
    bos_id: int
    eos_id: int
    unk_id: int
    max_len: int
    image_wh: tuple[int, int]          # (w, h) fed to distortion_free_resize
    model_input_shape: tuple[int, int] # (H, W) the encoder/decoder expect
    beam_width: int = BEAM_WIDTH
    lex_margin: float = LEX_MARGIN
    lex_max_edit: int = LEX_MAX_EDIT
    lex_min_len: int = LEX_MIN_LEN

    # Ollama-backed LLM (optional). When disabled/unreachable the agent falls
    # back to a scikit-learn extractive summarizer so it always works offline.
    ollama_url: str = field(default_factory=lambda: os.environ.get("OLLAMA_URL", "http://127.0.0.1:11434"))
    ollama_model: str = field(default_factory=lambda: os.environ.get("OLLAMA_MODEL", "qwen2.5:1.5b"))
    use_llm: bool = field(default_factory=lambda: _env_bool("USE_LLM", True))
    llm_timeout: float = field(default_factory=lambda: float(os.environ.get("LLM_TIMEOUT", "120")))
    summary_sentences: int = field(default_factory=lambda: int(os.environ.get("SUMMARY_SENTENCES", "3")))

    # Baidu Unlimited-OCR (optional, full-page recognizer via llama.cpp server).
    # When enabled and the server is up, it replaces the Keras word-by-word path
    # for image input; otherwise the agent falls back to the Keras segmenter.
    use_unlimited_ocr: bool = field(default_factory=lambda: _env_bool("USE_UNLIMITED_OCR", False))
    uocr_url: str = field(default_factory=lambda: os.environ.get("UOCR_URL", "http://127.0.0.1:8081"))
    uocr_model: str = field(default_factory=lambda: os.environ.get("UOCR_MODEL", "Unlimited-OCR"))
    uocr_prompt: str = field(default_factory=lambda: os.environ.get("UOCR_PROMPT", "Free OCR."))
    uocr_max_tokens: int = field(default_factory=lambda: int(os.environ.get("UOCR_MAX_TOKENS", "1024")))
    uocr_timeout: float = field(default_factory=lambda: float(os.environ.get("UOCR_TIMEOUT", "180")))
    # Longest image side (px) sent to the OCR server. Full-page captures are
    # huge and CPU prompt-eval scales with image tokens (~95 ms/token), so we
    # downscale to keep the round trip inside the tablet client's 120 s HTTP
    # timeout. 0 disables.
    uocr_max_image_dim: int = field(default_factory=lambda: int(os.environ.get("UOCR_MAX_IMAGE_DIM", "1024")))

    @property
    def max_len_seq2seq(self) -> int:
        # Notebook: MAX_LEN_SEQ2SEQ = max_len + 2 (BOS + EOS headroom).
        return self.max_len + 2


@lru_cache(maxsize=1)
def settings() -> Settings:
    """Load the frozen settings once from ``htr_config.json``."""
    with open(CONFIG_JSON, "r", encoding="utf-8") as fh:
        cfg = json.load(fh)

    characters = tuple(cfg["characters"])
    specials = cfg["special_ids"]
    w, h = cfg["image_size"]  # stored as [128, 32] = IMAGE_SIZE = (w, h)

    return Settings(
        characters=characters,
        num_chars=len(characters),
        num_specials=cfg["num_specials"],
        pad_id=specials["pad"],
        bos_id=specials["bos"],
        eos_id=specials["eos"],
        unk_id=specials["unk"],
        max_len=cfg["max_len"],
        image_wh=(w, h),
        # distortion_free_resize transposes the (h, w) image, so the model
        # tensor is (w, h, 1) == (128, 32, 1).
        model_input_shape=(w, h),
    )
