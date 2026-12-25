"""HTTP tests for the FastAPI service (``/v1/text`` + ``/healthz``).

The text endpoints never touch the TF models, so these stay light. The LLM is
forced off via ``monkeypatch`` so the agent uses the deterministic offline
extractive path and no Ollama server is required.
"""

import dataclasses

from fastapi.testclient import TestClient

import htr_agent.agent as agent
from htr_agent.app import app

client = TestClient(app)


def _force_offline(monkeypatch) -> None:
    monkeypatch.setattr(agent, "_s", dataclasses.replace(agent._s, use_llm=False))


def test_healthz_ok():
    response = client.get("/healthz")
    assert response.status_code == 200
    assert response.json()["status"] == "ok"


def test_text_summary_falls_back_to_extractive(monkeypatch):
    _force_offline(monkeypatch)
    text = (
        "The quick brown fox jumps over the lazy dog. "
        "The dog slept deeply all afternoon. "
        "The fox ran away fast through the woods."
    )
    response = client.post("/v1/text", json={"text": text, "task": "summary"})
    assert response.status_code == 200
    body = response.json()
    assert isinstance(body["summary"], str) and body["summary"]
    assert body["llm_used"] is False


def test_text_keywords_returns_list(monkeypatch):
    _force_offline(monkeypatch)
    response = client.post(
        "/v1/text",
        json={"text": "python machine learning data model training", "task": "keywords"},
    )
    assert response.status_code == 200
    assert isinstance(response.json()["keywords"], list)


def test_text_correct_only_fixes_typos(monkeypatch):
    _force_offline(monkeypatch)
    response = client.post(
        "/v1/text", json={"text": "I wrold like recieve a pen", "task": "correct_only"}
    )
    body = response.json()
    assert body["raw"] == "I wrold like recieve a pen"
    assert "world" in body["corrected"] and "receive" in body["corrected"]
