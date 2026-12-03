#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
IMAGE_REF="localhost/neuzot-0s:latest"
DISK_TYPE="qcow2"
ROOTFS="ext4"
OUT_DIR="$REPO_ROOT/os/out"
DRY_RUN=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --image) IMAGE_REF="$2"; shift 2 ;;
        --type) DISK_TYPE="$2"; shift 2 ;;
        --rootfs) ROOTFS="$2"; shift 2 ;;
        --out) OUT_DIR="$2"; shift 2 ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--image localhost/neuzot-0s:latest] [--type qcow2|iso|raw] [--rootfs ext4|btrfs|xfs] [--out os/out] [--dry-run]"
            exit 0
            ;;
        *) echo "Unknown arg: $1" >&2; exit 2 ;;
    esac
done

mkdir -p "$OUT_DIR"

TTY_FLAGS=()
if [[ -t 0 && -t 1 ]]; then
    TTY_FLAGS=(-it)
fi

CMD=(
    sudo podman run --rm "${TTY_FLAGS[@]}" --privileged --pull=newer --security-opt label=type:unconfined_t
    -v "$REPO_ROOT/os/config.toml:/config.toml:ro"
    -v "$OUT_DIR:/output"
    -v /var/lib/containers/storage:/var/lib/containers/storage
    quay.io/centos-bootc/bootc-image-builder:latest
    --type "$DISK_TYPE"
    --rootfs "$ROOTFS"
    "$IMAGE_REF"
)

echo "[neuzot-os] Command: ${CMD[*]}"
if [[ $DRY_RUN -eq 1 ]]; then
    echo "[neuzot-os] Dry-run mode: skipping execution."
    exit 0
fi

exec "${CMD[@]}"
