# Registers a Windows Task Scheduler entry so the HTR agent server starts
# automatically at every logon and is restarted if it ever stops.
#
#   .\register_agent_task.ps1              # register (or re-register) the task
#   .\register_agent_task.ps1 -Unregister  # remove it again
#   .\register_agent_task.ps1 -StartNow    # also start it immediately
#
# The task runs start_agent_server.ps1 -Hidden (no console window; the
# supervisor loop inside that script already restarts uvicorn on crashes,
# and the task's RestartOnFailure setting restarts the supervisor itself).

param(
    [switch]$Unregister,
    [switch]$StartNow
)

$ErrorActionPreference = "Stop"
$taskName = "InkfinityHtrAgent"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$supervisor = Join-Path $root "start_agent_server.ps1"

if ($Unregister) {
    if (Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue) {
        Unregister-ScheduledTask -TaskName $taskName -Confirm:$false
        Write-Host "Task '$taskName' removed." -ForegroundColor Green
    } else {
        Write-Host "Task '$taskName' is not registered." -ForegroundColor Yellow
    }
    return
}

if (-not (Test-Path $supervisor)) { throw "Missing $supervisor" }

$action = New-ScheduledTaskAction `
    -Execute "powershell.exe" `
    -Argument "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$supervisor`" -Hidden" `
    -WorkingDirectory $root

$settings = New-ScheduledTaskSettingsSet `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -StartWhenAvailable `
    -MultipleInstances IgnoreNew `
    -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)

$trigger = New-ScheduledTaskTrigger -AtLogOn   # fires at every user logon

# Task principal: run as the current (interactive) user - no admin needed,
# and the server binds 0.0.0.0:8000 so LAN devices can reach it.
$principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive

Register-ScheduledTask -TaskName $taskName -Action $action -Settings $settings `
    -Trigger $trigger -Principal $principal -Force `
    -Description "Inkfinity HTR agent FastAPI server (uvicorn on :8000) - kept alive at all times." | Out-Null

Write-Host "Task '$taskName' registered - the agent server will start at every logon." -ForegroundColor Green

if ($StartNow) {
    Start-ScheduledTask -TaskName $taskName
    Write-Host "Task started now. Check http://127.0.0.1:8000/healthz" -ForegroundColor Cyan
    Write-Host "Logs: $root\_agent_logs\agent.err.log" -ForegroundColor DarkGray
}
