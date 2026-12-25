# Neuzot 0S Workspace Architecture & Isolation Rules

## Workspace map

Neuzot is a Wayland desktop built as a Rust workspace. [Cargo.toml](Cargo.toml) lists the workspace members. The [component guide](meta.md) covers the desktop services and the [OS image guide](os/README.md) covers the bootable system. The [development log](https://github.com/neuzot/devlog/tree/main/adr) collects the architecture decision records.

- `apps/neuzot-comp` is the Smithay compositor. `apps/neuzot-drawer` provides the desktop shell and launcher. The other apps run as separate processes.
- [`crates/neuzot-formats`](crates/neuzot-formats/src/lib.rs) owns the format registry, UTF-8 source ranges, syntax checks, structured previews and explicit formatting. The [Drawer memo worker](apps/neuzot-drawer/src/state/memo/analysis.rs) applies results only to the matching buffer. [Mermaid rendering](apps/neuzot-drawer/src/services/diagram.rs) runs in a separate resource-limited process. See [ADR-005](https://github.com/neuzot/devlog/blob/main/adr/ADR-005-memo-formats.md).
- `crates/neuzot-ui` owns the shared theme, glass shaders, layout, motion and icons. `crates/neuzot-input` handles text selection, editing and IME preedit. Its optional [shortcut loader](crates/neuzot-input/src/shortcuts.rs) validates configured shortcuts for the compositor and drawer using the same [command parser](crates/neuzot-proto/src/command.rs) as the compositor socket. `crates/neuzot-shell-common` provides shared preferences, compositor clients and the [desktop state client](crates/neuzot-proto/DESKTOP_API.md).
- [UX.md](UX.md) describes shell behavior and localization. [LAB.md](LAB.md) documents isolated testing and the evidence available for each check.

## Clean-Cut Isolation Principles
1. **Strict Unidirectional DAG:**
   - `apps/*` MUST NEVER depend on another `apps/*` crate in `Cargo.toml`.
   - Within the workspace, applications may depend only on libraries in `crates/*`.
   - Inter-app communication happens exclusively via D-Bus (`org.neuzot.*`, `org.freedesktop.*`) or Unix sockets.
   - Any compromised or experimental app can be cleanly excised by removing 1 line from root `Cargo.toml` `members` and deleting `apps/<name>/`.
2. **Zero-Runtime Contract Crate (`crates/neuzot-proto`):**
   - Depends solely on `serde` (no DB, GPU, Wayland, or async runtime dependencies).
3. **Process Fault Isolation:**
   - Binaries are deployed independently under `~/.local/bin/neuzot-*` and supervised individually by `systemd --user` (`neuzot-session.target`).
   - A crash in one daemon never takes down another daemon or the shell.
