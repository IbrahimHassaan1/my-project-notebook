# Installs the Inkfinity git hooks on Windows (E1-T2.2).
#
# Points git at tools/hooks via core.hooksPath. Git for Windows executes the
# hook with its bundled `sh`, so no chmod is needed here. Re-run after
# cloning; safe to repeat.

$ErrorActionPreference = 'Stop'

$root = git rev-parse --show-toplevel
Set-Location $root
git config core.hooksPath tools/hooks
Write-Host "Hooks installed (core.hooksPath=tools/hooks)."
Write-Host "Test with: git bash -c 'sh tools/hooks/pre-commit' or just make a commit."
