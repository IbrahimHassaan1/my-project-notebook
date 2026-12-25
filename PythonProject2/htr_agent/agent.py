"""The agent orchestrator: recognize -> correct -> apply the requested task.

Entry point is :func:`run`, which accepts either a page/word image (PNG bytes) or
raw text, plus a task in ``{summary, keywords, rephrase, qa, correct_only}``.
Image input is segmented and recognized word-by-word, each word's n-best list is
lexicon-corrected, and the assembled text is summarized/keyworded/etc. via Ollama,
degrading transparently to the offline extractive path when the LLM is off or down.
Heavy TF-backed imports are done lazily so text-only callers stay light.
"""

from __future__ import annotations

from dataclasses import dataclass, field

from .config import settings
from .correct import lexicon_decide
from .llm import extractive, ollama_client

_s = settings()

TASKS = {"summary", "keywords", "rephrase", "qa", "correct_only"}


@dataclass
class AgentResult:
    raw: str
    corrected: str
    task: str
    summary: str = ""
    keywords: list[str] = field(default_factory=list)
    rephrase: str = ""
    answer: str = ""
    llm_used: bool = False
    word_count: int = 0
    # Recognized lines with their grounding boxes (per-axis normalized to
    # [0, 1000]); only populated by the full-page Unlimited-OCR backend.
    lines: list[dict] = field(default_factory=list)

    def to_dict(self) -> dict:
        return {
            "raw": self.raw,
            "corrected": self.corrected,
            "task": self.task,
            "summary": self.summary,
            "keywords": self.keywords,
            "rephrase": self.rephrase,
            "answer": self.answer,
            "llm_used": self.llm_used,
            "word_count": self.word_count,
            "lines": self.lines,
        }


def _recognize_image(png_bytes: bytes) -> tuple[str, str, int, list[dict]]:
    """Segment the page, recognize each word, lexicon-correct it.

    Returns ``(raw, corrected, word_count, lines)``; ``lines`` is only filled by
    the full-page Unlimited-OCR backend (each ``{text, box}``), empty otherwise.
    """
    # Preferred backend: Baidu Unlimited-OCR (full-page) when enabled and the
    # llama-server is up. It needs no segmentation and reads connected
    # handwriting far better than the IAM word model. Falls back transparently.
    if _s.use_unlimited_ocr:
        from .htr import unlimited_ocr  # lazy: stdlib/requests only

        if unlimited_ocr.available():
            try:
                raw, lines = unlimited_ocr.recognize_page_with_boxes(png_bytes)
            except unlimited_ocr.OCRUnavailable:
                raw, lines = "", []
            raw = raw.strip()
            if raw:
                # Unlimited-OCR misreads stylized handwriting ("How" -> "Himow").
                # We do NOT run the IAM fuzzy lexicon on it (that stage is for
                # the garbled Keras model and would damage good OCR), but we DO
                # give the LLM a context-aware pass to rescue word errors. It
                # corrects each line in place so the handwriting echo on the
                # tablet rewrites the *corrected* words, not the raw misreads.
                corrected = raw
                if _s.use_llm and lines:
                    try:
                        fixed = ollama_client.correct_lines(
                            [ln["text"] for ln in lines])
                        for ln, ft in zip(lines, fixed):
                            if ft:
                                ln["text"] = ft
                        corrected = "\n".join(
                            ln["text"] for ln in lines).strip() or raw
                    except ollama_client.LLMUnavailable:
                        corrected = raw
                return raw, corrected, len(raw.split()), lines

    from .htr import recognizer, segment  # lazy: pulls in TensorFlow only for images

    crops = segment.segment_page(png_bytes)
    if not crops:
        return "", "", 0, []

    raw_parts: list[str] = []
    final_parts: list[str] = []
    for crop in crops:
        decision = lexicon_decide(recognizer.recognize_word_array(crop))
        if decision["raw"]:
            raw_parts.append(decision["raw"])
        if decision["final"]:
            final_parts.append(decision["final"])
    raw = " ".join(raw_parts).strip()
    corrected = " ".join(final_parts).strip()
    return raw, corrected, len(crops), []


def _correct_text(text: str) -> str:
    """Lexicon-correct already-known words (single hypothesis per token)."""
    tokens = text.split()
    corrected = [lexicon_decide([(token, 0.0)])["final"] for token in tokens]
    return " ".join(word for word in corrected if word).strip()


def _apply_task(text: str, task: str, question: str | None) -> tuple[dict, bool]:
    """Run the task on ``text``; try the LLM, fall back to the offline path."""
    extra: dict = {}
    llm_used = False
    if task in {"summary", "keywords", "rephrase", "qa"} and _s.use_llm:
        try:
            if task == "summary":
                extra["summary"] = ollama_client.summarize(text)
            elif task == "keywords":
                extra["keywords"] = ollama_client.keywords(text)
            elif task == "rephrase":
                extra["rephrase"] = ollama_client.rephrase(text)
            elif task == "qa":
                extra["answer"] = ollama_client.answer(question or "What are the key points?", text)
            llm_used = True
        except ollama_client.LLMUnavailable:
            llm_used = False

    if not llm_used and task != "correct_only":
        if task == "summary":
            extra["summary"] = extractive.summarize_extractive(text, _s.summary_sentences)
        elif task == "keywords":
            extra["keywords"] = extractive.keywords_extractive(text)
        elif task == "rephrase":
            extra["rephrase"] = text
        elif task == "qa":
            extra["summary"] = extractive.summarize_extractive(text, _s.summary_sentences)
    return extra, llm_used


def run(*, png_bytes: bytes | None = None, text: str | None = None,
        task: str = "summary", question: str | None = None) -> AgentResult:
    """Recognize and/or process input and return an :class:`AgentResult`."""
    task = (task or "summary").lower()
    if task not in TASKS:
        task = "summary"

    word_count = 0
    lines: list[dict] = []
    if png_bytes is not None:
        raw, corrected, word_count, lines = _recognize_image(png_bytes)
    else:
        raw = (text or "").strip()
        corrected = _correct_text(raw) if raw else ""

    result = AgentResult(raw=raw, corrected=corrected, task=task,
                         word_count=word_count, lines=lines)
    source_text = corrected or raw
    if source_text and task != "correct_only":
        extra, llm_used = _apply_task(source_text, task, question)
        for key, value in extra.items():
            setattr(result, key, value)
        result.llm_used = llm_used
    return result
