# Start the Baidu Unlimited-OCR server (llama.cpp llama-server) on localhost:8081.
#
# Run this in its own terminal BEFORE starting uvicorn with USE_UNLIMITED_OCR=1.
# It hosts the Unlimited-OCR GGUF behind an OpenAI-compatible API that the
# htr_agent service talks to. First request loads/warms the model (CPU-bound,
# ~10-40s per page on a laptop GPU-less box). Everything stays local and free.
#
# Usage:  .\start_uocr_server.ps1 [-Port 8081] [-Threads N]

param(
    [int]$Port = 8081,
    [int]$Threads = 0,           # 0 = let llama.cpp choose (physical cores)
    [int]$Ctx = 8192,
    [switch]$Gpu               # offload to the (2GB) GPU if you actually have headroom
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$bin = Join-Path $root "_ocr_runtime\bin"
$models = Join-Path $root "_ocr_runtime\models"

$exe = Join-Path $bin "llama-server.exe"
$model = Join-Path $models "Unlimited-OCR-Q4_K_M.gguf"
$mmproj = Join-Path $models "mmproj-Unlimited-OCR-F16.gguf"

foreach ($p in @($exe, $model, $mmproj)) {
    if (-not (Test-Path $p)) { throw "Missing required file: $p" }
}

$argsList = @(
    "-m", $model,
    "--mmproj", $mmproj,
    "-c", $Ctx,
    "--host", "127.0.0.1",
    "--port", $Port,
    "--temp", "0"
)
if ($Threads -gt 0) { $argsList += @("-t", $Threads) }
if ($Gpu) { $argsList += @("-ngl", "99") } else { $argsList += @("-ngl", "0") }

Write-Host "Starting Unlimited-OCR on http://127.0.0.1:$Port  (Ctrl+C to stop)" -ForegroundColor Cyan
Write-Host ("args: " + ($argsList -join ' ')) -ForegroundColor DarkGray
& $exe @argsList
