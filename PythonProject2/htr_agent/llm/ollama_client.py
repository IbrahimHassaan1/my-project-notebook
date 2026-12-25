"""Minimal Ollama HTTP client (abstractive summaries, keywords, rephrase, Q&A).

Talks to a locally running Ollama via its ``/api/chat`` endpoint using plain
``requests`` (already installed) -- no Python LLM library needed. Every call is
free and offline. If Ollama isn't running, :func:`chat` raises
:class:`LLMUnavailable` and the agent transparently falls back to the extractive
summarizer in :mod:`htr_agent.llm.extractive`.
"""

from __future__ import annotations

import re
from difflib import SequenceMatcher

import requests

from ..config import settings

_s = settings()


class LLMUnavailable(RuntimeError):
    """Raised when Ollama can't be reached or returns an unexpected payload."""


def chat(messages: list[dict], temperature: float = 0.2) -> str:
    payload = {
        "model": _s.ollama_model,
        "messages": messages,
        "stream": False,
        "options": {"temperature": temperature},
    }
    try:
        response = requests.post(
            f"{_s.ollama_url}/api/chat", json=payload, timeout=_s.llm_timeout)
        response.raise_for_status()
        data = response.json()
        content = (data.get("message") or {}).get("content", "")
        return content.strip()
    except (requests.RequestException, ValueError) as exc:
        raise LLMUnavailable(str(exc)) from exc


def available() -> bool:
    """Cheap liveness probe so the UI/agent can warn before a full request."""
    try:
        return requests.get(f"{_s.ollama_url}/api/tags", timeout=3).status_code == 200
    except requests.RequestException:
        return False


def summarize(text: str) -> str:
    return chat([
        {"role": "system", "content": "You summarize notes concisely in plain prose."},
        {"role": "user", "content": f"Summarize the following handwriting in 1-3 sentences:\n\n{text}"},
    ])


def rephrase(text: str) -> str:
    return chat([
        {"role": "system", "content": "Rewrite the user's text more clearly, keeping the meaning."},
        {"role": "user", "content": text},
    ])


def keywords(text: str) -> list[str]:
    raw = chat([
        {"role": "system", "content": "Return only comma-separated keywords, no sentences."},
        {"role": "user", "content": f"List up to 6 keywords for:\n\n{text}"},
    ])
    parts = re.split(r"[,\n;]+", raw)
    return [p.strip().strip(".") for p in parts if p.strip()][:6]


def answer(question: str, text: str) -> str:
    return chat([
        {"role": "system", "content": "Answer only from the provided notes."},
        {"role": "user", "content": f"Notes:\n\n{text}\n\nQuestion: {question}"},
    ])


_LINE_NUM_RE = re.compile(r"^\s*(\d+)\s*[.):]\s*(.*)$")


def _parse_numbered(text: str, count: int) -> list[str]:
    """Map a ``N. line`` block back to a positional list, tolerating gaps."""
    by_idx: dict[int, str] = {}
    for line in text.splitlines():
        m = _LINE_NUM_RE.match(line)
        if m:
            idx = int(m.group(1)) - 1
            if 0 <= idx < count:
                by_idx[idx] = m.group(2).strip()
    if not by_idx:
        return []
    return [by_idx.get(i, "") for i in range(count)]


def correct_lines(lines: list[str]) -> list[str]:
    """Fix OCR/spelling errors per line using context, preserving line order.

    Unlimited-OCR misreads stylized handwriting (e.g. "How" -> "Himow"). The
    small LLM reads the surrounding context and rescues these word errors far
    better than a fuzzy lexicon. Returns a list the same length as ``lines``
    (falling back to the original wherever the model omits a line), so callers
    can re-attach each corrected line to its grounding box.
    """
    if not lines:
        return lines
    numbered = "\n".join(f"{i + 1}. {t}" for i, t in enumerate(lines))
    out = chat([
        {"role": "system", "content": (
            "You clean up text transcribed from handwriting. Fix obvious "
            "misspellings, OCR letter errors, and missing word spacing (insert "
            "spaces between words). Keep every word that is already valid and "
            "preserve the meaning; never rephrase, reword, or translate. Keep "
            "exactly one output line per numbered input line, same order, none "
            "added or dropped. Return ONLY the numbered corrected lines.")},
        {"role": "user", "content": f"Correct each line:\n\n{numbered}"},
    ], temperature=0.0)
    fixed = _parse_numbered(out, len(lines))
    if not fixed:
        return lines
    # Guard against the small model "correcting" a line into a rephrase (e.g.
    # "How are you" -> "Here you are"). Accept a fix only when it stays close
    # to the original; otherwise keep the raw OCR text.
    result: list[str] = []
    for orig, cand in zip(lines, fixed):
        if not cand:
            result.append(orig)
            continue
        ratio = SequenceMatcher(None, orig.lower(), cand.lower()).ratio()
        result.append(cand if ratio >= 0.6 else orig)
    return result
