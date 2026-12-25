"""Offline, dependency-light abstractive fallbacks using scikit-learn only.

These are what the agent uses when the Ollama LLM is disabled or unreachable, so
the summarizer keeps working fully offline with nothing new to install (sklearn
is already in the environment). Both are extractive: they rank the real sentences
/ terms of the input rather than generating new wording.
"""

from __future__ import annotations

import re

import numpy as np
from sklearn.feature_extraction.text import TfidfVectorizer

_SENT_SPLIT = re.compile(r"(?<=[.!?\n])\s+")
# A tiny hand-rolled stopword set keeps the vectorizer from depending on an
# English stopwords corpus and stays harmless for other languages.
_STOPWORDS = frozenset(
    "a an and are as at be but by for from had has have he her his i if in into is it"
    " its me my no not of on or our she so that the their them then there these they"
    " this to us was we were what when which who will with you your".split()
)


def _sentences(text: str) -> list[str]:
    parts = [s.strip() for s in _SENT_SPLIT.split(text.strip()) if s and s.strip()]
    return parts


def summarize_extractive(text: str, max_sentences: int = 3) -> str:
    """Pick the ``max_sentences`` highest-TFIDF sentences and keep their order."""
    sentences = _sentences(text)
    if len(sentences) <= max_sentences:
        return " ".join(sentences) if sentences else text.strip()

    vectorizer = TfidfVectorizer(stop_words=sorted(_STOPWORDS) or None)
    try:
        matrix = vectorizer.fit_transform(sentences)
    except ValueError:  # every token was a stopword
        return " ".join(sentences[:max_sentences])

    scores = np.asarray(matrix.sum(axis=1)).ravel()
    top = scores.argsort()[::-1][:max_sentences]
    chosen = sorted(int(i) for i in top)
    return " ".join(sentences[i] for i in chosen)


def keywords_extractive(text: str, top: int = 6) -> list[str]:
    """Highest-TFIDF terms of the document, most salient first."""
    cleaned = text.strip()
    if not cleaned:
        return []
    vectorizer = TfidfVectorizer(
        stop_words=sorted(_STOPWORDS) or None, max_features=max(top * 3, 20))
    try:
        matrix = vectorizer.fit_transform([cleaned])
    except ValueError:
        return []
    scores = np.asarray(matrix.sum(axis=0)).ravel()
    terms = vectorizer.get_feature_names_out()
    order = scores.argsort()[::-1][:top]
    return [str(terms[i]) for i in order if scores[i] > 0]
