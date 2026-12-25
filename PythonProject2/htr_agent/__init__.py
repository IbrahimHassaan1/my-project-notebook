"""Handwriting corrector + summarizer agent.

A fully-offline pipeline that turns a handwritten page (or raw text) into
recognized, spell/lexicon-corrected text and then summarizes it with either a
local Ollama LLM or a scikit-learn extractive fallback. Served as a FastAPI
service consumed by the Inkfinity Flutter shell.
"""

__all__ = ["agent", "app", "config", "correct", "keras_objects"]
