# Installs the always-on HTR agent server WITHOUT Task Scheduler.
# Drops the hidden launcher (.vbs) into this user's Windows Startup folder,
# so at every logon the supervisor starts uvicorn on 0.0.0.0:8000 and keeps it
# alive. Use this when 'Register-ScheduledTask' returns "Access is denied"
# (happens for standard, non-elevated per-user logon tasks on some machines).
#
#   .\register_agent_startup.ps1            # install into shell:startup
#   .\register_agent_startup.ps1 -Remove    # take it out again
#   .\register_agent_startup.ps1 -StartNow  # also launch it right now (hidden)

param(
    [switch]$Remove,
    [switch]$StartNow
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$vbs = Join-Path $root "start_agent_hidden.vbs"
$startup = [Environment]::GetFolderPath("Startup")
$target = Join-Path $startup "InkfinityHtrAgent.vbs"

if ($Remove) {
    if (Test-Path $target) {
        Remove-Item $target -Force
        Write-Host "Removed startup entry: $target" -ForegroundColor Green
    } else {
        Write-Host "No startup entry present." -ForegroundColor Yellow
    }
    return
}

if (-not (Test-Path $vbs)) { throw "Missing $vbs" }
Copy-Item $vbs $target -Force
Write-Host "Installed startup entry: $target" -ForegroundColor Green
Write-Host "The agent server will start (hidden) at every logon." -ForegroundColor Green

if ($StartNow) {
    # Launch the supervisor now, hidden, without waiting for a re-logon.
    $sh = New-Object -ComObject WScript.Shell
    $sh.Run("wscript.exe `"$vbs`"", 0, $false)
    Write-Host "Launched now. Verify: http://127.0.0.1:8000/healthz (give it a few seconds)" -ForegroundColor Cyan
    Write-Host "Logs: $root\_agent_logs\agent.log" -ForegroundColor DarkGray
}
