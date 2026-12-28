#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if command -v wslpath >/dev/null && command -v cmd.exe >/dev/null; then
    WINDOWS_HOME="$(cmd.exe /d /c 'echo %USERPROFILE%' | tr -d '\r')"
    export PATH="/mnt/c/Program Files/nodejs:$(wslpath -u "$WINDOWS_HOME")/.cargo/bin:$PATH"
fi

cd "$ROOT_DIR"

if [ ! -d node_modules ]; then
    pnpm install --frozen-lockfile
fi

pnpm dev
