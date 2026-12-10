# Neuzot 0S — Immutable `bootc` OS Image Pipeline

Builds a bootable, immutable **Neuzot 0S** image (`quay.io/fedora/fedora-bootc`) embedding all 8 Rust workspace binaries (`neuzot-comp`, `neuzot-drawer`, `neuzot-store`, `neuzot-portal`, `neuzot-polkit`, `neuzot-notify`, `neuzot-tray`, `neuzot-lock`), Zero GTK/Qt Wayland desktop runtime, `greetd`/`tuigreet`, and system-wide `systemd --user` session units (`neuzot-session.target`).

## Quickstart

```bash
# 1. Run offline pipeline verification harness
./os/scripts/verify-os.sh

# 2. Build the bootc OCI container image (multi-stage Cargo release + fedora-bootc)
./os/scripts/build-image.sh --tag localhost/neuzot-0s:latest

# 3. Convert the OCI image into a bootable QCOW2 VM disk
./os/scripts/build-disk.sh --image localhost/neuzot-0s:latest --type qcow2

# 4. Boot Neuzot 0S in QEMU/KVM (SSH forwarded on 127.0.0.1:2222)
./os/scripts/run-vm.sh
```
