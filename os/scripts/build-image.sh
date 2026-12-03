#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
IMAGE_TAG="localhost/neuzot-0s:latest"
FEDORA_VERSION="44"
NO_CACHE=0
DRY_RUN=0
ROOTFUL=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --tag) IMAGE_TAG="$2"; shift 2 ;;
        --fedora) FEDORA_VERSION="$2"; shift 2 ;;
        --no-cache) NO_CACHE=1; shift ;;
        --rootful) ROOTFUL=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--tag localhost/neuzot-0s:latest] [--fedora 44] [--rootful] [--no-cache] [--dry-run]"
            exit 0
            ;;
        *) echo "Unknown arg: $1" >&2; exit 2 ;;
    esac
done

CMD=(podman build -f "$REPO_ROOT/os/Containerfile" --build-arg "FEDORA_VERSION=$FEDORA_VERSION" -t "$IMAGE_TAG")
if [[ $ROOTFUL -eq 1 ]]; then
    CMD=(sudo "${CMD[@]}")
fi
if [[ $NO_CACHE -eq 1 ]]; then
    CMD+=(--no-cache)
fi
CMD+=("$REPO_ROOT")

echo "[neuzot-os] Command: ${CMD[*]}"
if [[ $DRY_RUN -eq 1 ]]; then
    echo "[neuzot-os] Dry-run mode: skipping execution."
    exit 0
fi

exec "${CMD[@]}"
