# Neuzot 0S — Immutable `bootc` OS Image Pipeline

The Fedora bootc image builds the workspace with its local Smithay patch. It ships the compositor, the desktop services in `neuzot-session.target`, and two helpers alongside the drawer in `/usr/local/bin`. The drawer starts `neuzot-keyhub` and `neuzot-mouse-popup` on demand. Popup text extraction on the current compositor also needs the separate `neuzot-text-extractor.service`, which is outside this image.

New accounts use the compositor's built-in shortcuts. Super+Enter opens Foot, Super+Q closes a window and Super+Shift+E ends the session. Run `neuzot-ctl locus` to toggle Locus. An account's nonempty `~/.config/neuzot/keybinds.json` replaces the built-in bindings. The image leaves that file alone because the development keymap calls personal scripts absent from the image.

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
