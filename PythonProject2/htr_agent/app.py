"""FastAPI service exposing the handwriting corrector + summarizer agent.

Endpoints (the exact contract the Inkfinity Flutter ``HtrAgentClient`` calls):

* ``GET  /healthz``        liveness + whether the LLM is reachable
* ``POST /v1/agent``       multipart image + ``task`` -> raw, corrected, summary, ...
* ``POST /v1/recognize``   multipart image -> raw + corrected only
* ``POST /v1/text``        JSON ``{text, task, question}`` -> agent output

Run with: ``uvicorn htr_agent.app:app --host 0.0.0.0 --port 8000`` (from the
PythonProject2 directory). CORS is open because this is a trusted-LAN dev tool.
"""

from __future__ import annotations

from fastapi import FastAPI, File, HTTPException, Query, UploadFile
from fastapi.middleware.cors import CORSMiddleware
from pydantic import BaseModel

from . import agent
from .config import settings
from .llm import ollama_client

_s = settings()

app = FastAPI(title="Inkfinity HTR Agent", version="1.0.0")
app.add_middleware(
    CORSMiddleware,
    allow_origins=["*"],
    allow_methods=["*"],
    allow_headers=["*"],
)


@app.get("/healthz")
def healthz() -> dict:
    llm_ready = False
    if _s.use_llm:
        try:
            llm_ready = ollama_client.available()
        except Exception:  # never let a probe take the service down
            llm_ready = False
    ocr_backend = "keras"
    ocr_ready = False
    if _s.use_unlimited_ocr:
        ocr_backend = "unlimited-ocr"
        try:
            from .htr import unlimited_ocr
            ocr_ready = unlimited_ocr.available()
        except Exception:
            ocr_ready = False
    return {"status": "ok", "use_llm": _s.use_llm, "llm_ready": llm_ready,
            "model": _s.ollama_model, "ocr_backend": ocr_backend,
            "ocr_ready": ocr_ready}


@app.post("/v1/agent")
async def v1_agent(
    image: UploadFile = File(...),
    task: str = Query("summary"),
    question: str | None = Query(None),
) -> dict:
    data = await image.read()
    if not data:
        raise HTTPException(status_code=400, detail="empty image")
    return agent.run(png_bytes=data, task=task, question=question).to_dict()


@app.post("/v1/recognize")
async def v1_recognize(image: UploadFile = File(...)) -> dict:
    data = await image.read()
    if not data:
        raise HTTPException(status_code=400, detail="empty image")
    result = agent.run(png_bytes=data, task="correct_only")
    return {"raw": result.raw, "corrected": result.corrected,
            "word_count": result.word_count}


class TextRequest(BaseModel):
    text: str
    task: str = "summary"
    question: str | None = None


@app.post("/v1/text")
def v1_text(request: TextRequest) -> dict:
    return agent.run(text=request.text, task=request.task,
                     question=request.question).to_dict()
