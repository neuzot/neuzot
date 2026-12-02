#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DISK_PATH="$REPO_ROOT/os/out/qcow2/disk.qcow2"
HEADLESS=0
DRY_RUN=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --disk) DISK_PATH="$2"; shift 2 ;;
        --headless) HEADLESS=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--disk os/out/qcow2/disk.qcow2] [--headless] [--dry-run]"
            exit 0
            ;;
        *) echo "Unknown arg: $1" >&2; exit 2 ;;
    esac
done

CMD=(
    qemu-system-x86_64
    -enable-kvm
    -cpu host
    -m 4096
    -smp 4
    -drive "file=$DISK_PATH,format=qcow2,if=virtio"
    -nic "user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:2222-:22"
)

if [[ $HEADLESS -eq 1 ]]; then
    CMD+=(-nographic)
else
    CMD+=(-device virtio-vga-gl -display sdl,gl=on)
fi

echo "[neuzot-os] Command: ${CMD[*]}"
if [[ $DRY_RUN -eq 1 ]]; then
    echo "[neuzot-os] Dry-run mode: skipping execution."
    exit 0
fi

if [[ ! -f "$DISK_PATH" ]]; then
    echo "Disk image not found: $DISK_PATH (run ./os/scripts/build-disk.sh first)" >&2
    exit 1
fi

exec "${CMD[@]}"
