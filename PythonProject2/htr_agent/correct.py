"""Dictionary/lexicon correction of recognized words.

A verbatim port of the notebook's ``lexicon_decide`` and helpers: the model only
learns letter shapes, so messy handwriting yields *almost*-words ("wrold"). The
corrector fixes them in three steps, safest to riskiest:

1. already a real word (training vocab or English dictionary) -> keep;
2. another beam hypothesis that IS a real word and within ``LEX_MARGIN`` log-prob
   of the top guess -> take it (uses what the model actually saw);
3. otherwise the closest dictionary word, if it changes at most ``LEX_MAX_EDIT``
   letters (1 for very short words).

Punctuation, numbers and short tokens are never touched. Depends only on the
bundled ``pyspellchecker`` and ``models/train_vocab.txt`` -- no TF, no network.
"""

from __future__ import annotations

import numpy as np
from spellchecker import SpellChecker

from .config import TRAIN_VOCAB_TXT, settings

_s = settings()
_spell = SpellChecker()  # bundled English word-frequency dictionary


def _load_train_vocab() -> set[str]:
    """The distinct words seen in training (lowercased). Best-effort."""
    if not TRAIN_VOCAB_TXT.exists():
        return set()
    text = TRAIN_VOCAB_TXT.read_text(encoding="utf-8", errors="ignore")
    return {token.lower() for token in text.split() if token}


_TRAIN_VOCAB: set[str] = _load_train_vocab()


def levenshtein(a: str, b: str) -> int:
    """Number of single-letter edits to turn a into b."""
    if a == b:
        return 0
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def split_punct(token: str) -> tuple[str, str, str]:
    """'word,' -> ('', 'word', ',')"""
    start, end = 0, len(token)
    while start < end and not token[start].isalnum():
        start += 1
    while end > start and not token[end - 1].isalnum():
        end -= 1
    return token[:start], token[start:end], token[end:]


def match_case(new: str, ref: str) -> str:
    if ref.isupper() and len(ref) > 1:
        return new.upper()
    if ref[:1].isupper():
        return new.capitalize()
    return new


def is_real_word(word: str) -> bool:
    """True if ``word`` is in the training vocabulary or the English dictionary."""
    w = word.lower()
    if not w:
        return True
    if w in _TRAIN_VOCAB or w in _spell:
        return True
    if "-" in w:  # hyphenated compound: every part must be a word
        parts = [p for p in w.split("-") if p]
        return bool(parts) and all(p in _TRAIN_VOCAB or p in _spell for p in parts)
    return False


def _checkable(core: str) -> bool:
    """Only plain alphabetic tokens (letters, ' and -) of a sensible length."""
    return (len(core) >= _s.lex_min_len
            and all(ch.isalpha() or ch in "'-" for ch in core))


def lexicon_decide(hyps, margin=None, max_edit=None) -> dict:
    """hyps: n-best ``[(text, log_prob), ...]`` from beam search, best first.

    Returns a dict with raw, final, is_real, changed, source, confidence and
    alternatives -- see the notebook's ``lexicon_decide`` for the contract.
    """
    margin = _s.lex_margin if margin is None else margin
    max_edit = _s.lex_max_edit if max_edit is None else max_edit

    if not hyps:
        return dict(raw="", final="", is_real=True, changed=False,
                    source="model", confidence=0.0, alternatives=[])

    texts = [t for t, _ in hyps]
    log_probs = np.array([lp for _, lp in hyps], dtype=np.float64)
    probs = np.exp(log_probs - log_probs.max())
    confidence = float(probs[0] / probs.sum())

    raw, raw_lp = hyps[0]
    result = dict(raw=raw, final=raw, is_real=True, changed=False,
                  source="model", confidence=confidence,
                  alternatives=texts[1:4])

    lead, core, trail = split_punct(raw)
    if not _checkable(core) or is_real_word(core):
        return result  # punctuation / number / short / already a word

    result["is_real"] = False

    # 1) another beam hypothesis that IS a real word and almost as likely
    for text, lp in hyps[1:]:
        _, second_core, _ = split_punct(text)
        if _checkable(second_core) and is_real_word(second_core) and (raw_lp - lp) <= margin:
            result.update(final=text, changed=True, source="beam")
            return result

    # 2) closest dictionary word, but only if it is a small change
    candidate = _spell.correction(core.lower())
    if candidate and candidate != core.lower():
        allowed = 1 if len(core) <= 4 else max_edit
        if levenshtein(core.lower(), candidate) <= allowed:
            result.update(final=f"{lead}{match_case(candidate, core)}{trail}",
                          changed=True, source="spellcheck")
    return result


def correct_words(all_hyps) -> tuple[str, str]:
    """Given a list of per-word n-best lists, return (raw_text, corrected_text)."""
    raw_parts: list[str] = []
    final_parts: list[str] = []
    for hyps in all_hyps:
        decision = lexicon_decide(hyps)
        raw_parts.append(decision["raw"])
        final_parts.append(decision["final"])
    return " ".join(raw_parts).strip(), " ".join(final_parts).strip()
