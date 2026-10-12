#!/bin/sh
# Installs the Inkfinity git hooks (E1-T2.2).
#
# Points git at tools/hooks via core.hooksPath so the tracked, reviewed
# pre-commit hook runs on this clone. Re-run after cloning; safe to repeat.

set -eu

root=$(git rev-parse --show-toplevel)
cd "$root"
git config core.hooksPath tools/hooks
chmod +x tools/hooks/pre-commit tools/hooks/install.sh
echo "Hooks installed (core.hooksPath=tools/hooks)."
echo "Test with: sh tools/hooks/pre-commit  — or just make a commit."
