# Keeps the Inkfinity HTR agent service permanently running on 0.0.0.0:8000.
#
# Unlike typing the uvicorn command in a terminal (dies when the window closes
# or the process crashes), this script:
#   1. makes sure Ollama is up (abstractive summaries need it),
#   2. starts uvicorn, and
#   3. restarts it automatically if it ever exits, so the server is *always open*.
#
# Usage:  .\start_agent_server.ps1            # foreground (watch logs)
#         .\start_agent_server.ps1 -Hidden    # no console window (for Task Scheduler)
#
# Register it to run at every logon with:  .\register_agent_task.ps1

param(
    [int]$Port = 8000,
    [switch]$Hidden
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

# Guard: if something already answers on the port, a server is up - don't
# spawn a duplicate (uvicorn would fail to bind and we'd restart-loop).
try {
    Invoke-WebRequest -Uri "http://127.0.0.1:$Port/healthz" -UseBasicParsing -TimeoutSec 3 | Out-Null
    Write-Host "Agent server is already up on :$Port - supervisor exiting." -ForegroundColor Yellow
    return
} catch { }

# Ollama must be on PATH for the LLM steps (known project convention).
$ollamaDir = "C:\Users\ibrah\AppData\Local\Programs\Ollama"
if ((Test-Path $ollamaDir) -and ($env:PATH -notlike "*$ollamaDir*")) {
    $env:PATH = "$ollamaDir;$env:PATH"
}

# Start Ollama if it isn't already serving.
try {
    Invoke-WebRequest -Uri "http://127.0.0.1:11434" -UseBasicParsing -TimeoutSec 2 | Out-Null
} catch {
    $ollama = Join-Path $ollamaDir "ollama.exe"
    if (Test-Path $ollama) {
        Write-Host "Ollama not running - starting 'ollama serve'..." -ForegroundColor Yellow
        Start-Process -FilePath $ollama -ArgumentList "serve" -WindowStyle Hidden
        Start-Sleep -Seconds 3
    }
}

# Optional companion: Unlimited-OCR backend (llama-server on :8081).
if ($env:USE_UNLIMITED_OCR -eq "1") {
    try {
        Invoke-WebRequest -Uri "http://127.0.0.1:8081/health" -UseBasicParsing -TimeoutSec 2 | Out-Null
    } catch {
        Write-Host "USE_UNLIMITED_OCR=1 but llama-server not on :8081 - starting it..." -ForegroundColor Yellow
        $uocr = Join-Path $root "start_uocr_server.ps1"
        $ws = if ($Hidden) { "Hidden" } else { "Normal" }
        Start-Process powershell -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$uocr`"" -WindowStyle $ws
    }
}

$python = Join-Path $root ".venv\Scripts\python.exe"
if (-not (Test-Path $python)) { $python = "python" }

$logDir = Join-Path $root "_agent_logs"
if (-not (Test-Path $logDir)) { New-Item -ItemType Directory -Path $logDir | Out-Null }

# In hidden mode there is no console, so capture everything to a transcript.
if ($Hidden) {
    Start-Transcript -Path (Join-Path $logDir "agent.log") -Append |
        Out-Null
}

Write-Host "HTR agent supervisor started - http://0.0.0.0:$Port (Ctrl+C to stop)" -ForegroundColor Cyan

# Supervision loop: run uvicorn as a direct blocking child so we reliably see
# its exit code, and restart it whenever it dies. The healthz guard at the top
# keeps a second supervisor from ever launching a duplicate server.
while ($true) {
    Write-Host ("[{0}] launching uvicorn on :{1}" -f (Get-Date -Format HH:mm:ss), $Port) -ForegroundColor DarkGray
    & $python -m uvicorn htr_agent.app:app --host 0.0.0.0 --port $Port
    $code = $LASTEXITCODE

    if ($code -eq 0) {
        # Clean exit normally means an intentional shutdown.
        Write-Host "uvicorn exited cleanly - supervisor stopping." -ForegroundColor Yellow
        break
    }

    Write-Host ("[{0}] uvicorn exited with code {1} - restarting in 3s..." -f (Get-Date -Format HH:mm:ss), $code) -ForegroundColor Red
    Start-Sleep -Seconds 3
}

if ($Hidden) { Stop-Transcript | Out-Null }
