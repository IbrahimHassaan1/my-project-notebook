' Runs the HTR agent supervisor completely hidden at logon.
' The supervisor (start_agent_server.ps1) keeps uvicorn on :8000 alive forever,
' restarting it if it crashes, and starts Ollama first if it isn't serving.
' Installed into shell:startup by register_agent_startup.ps1.
Dim sh
Set sh = CreateObject("WScript.Shell")
sh.CurrentDirectory = "C:\Users\ibrah\Downloads\Project Notebook\my-project-notebook\PythonProject2"
sh.Run "powershell.exe -NoProfile -ExecutionPolicy Bypass -File """ & sh.CurrentDirectory & "\start_agent_server.ps1"" -Hidden", 0, False
Set sh = Nothing
