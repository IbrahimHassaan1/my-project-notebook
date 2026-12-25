@echo off
rem Launcher used by Task Scheduler so the HTR agent server starts at logon.
rem Keeps quoted-path problems out of the task registration itself.
cd /d "%~dp0"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0start_agent_server.ps1" -Hidden
