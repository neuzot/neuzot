# Neuzot 0S Workspace Architecture & Isolation Rules

## Workspace map

Neuzot is a Wayland desktop built as a Rust workspace. [Cargo.toml](Cargo.toml) lists the workspace members. The [component guide](meta.md) covers the desktop services and the [OS image guide](os/README.md) covers the bootable system. The [development log](https://github.com/neuzot/devlog/tree/main/adr) collects the architecture decision records.

- `apps/neuzot-comp` is the Smithay compositor. `apps/neuzot-drawer` provides the desktop shell and launcher. The other apps run as separate processes.
- [`crates/neuzot-formats`](crates/neuzot-formats/src/lib.rs) owns the format registry, UTF-8 source ranges, syntax checks, structured previews and explicit formatting. The [Drawer memo worker](apps/neuzot-drawer/src/state/memo/analysis.rs) applies results only to the matching buffer. [Mermaid rendering](apps/neuzot-drawer/src/services/diagram.rs) runs in a separate resource-limited process. See [ADR-005](https://github.com/neuzot/devlog/blob/main/adr/ADR-005-memo-formats.md).
- `crates/neuzot-ui` owns the shared theme, glass shaders, layout, motion and icons. `crates/neuzot-input` handles text selection, editing and IME preedit. Its optional [shortcut loader](crates/neuzot-input/src/shortcuts.rs) validates configured shortcuts for the compositor and drawer using the same [command parser](crates/neuzot-proto/src/command.rs) as the compositor socket. `crates/neuzot-shell-common` provides shared preferences, compositor clients and the [desktop state client](crates/neuzot-proto/DESKTOP_API.md).
- [UX.md](UX.md) describes shell behavior and localization. [LAB.md](LAB.md) documents isolated testing and the evidence available for each check.

## Shell storage

[Shell paths](crates/neuzot-shell-common/src/paths.rs) resolve settings, application data and session state under `neuzot/` in their respective XDG directories. The [profile tool](os/rootfs/usr/local/bin/neuzot-profile) saves only its allowlist. AI sessions, login data and translation history stay outside desktop profiles.

For an existing installation, close the old shell and its helpers before switching versions. In each of `${XDG_CONFIG_HOME:-$HOME/.config}`, `${XDG_DATA_HOME:-$HOME/.local/share}` and `${XDG_STATE_HOME:-$HOME/.local/state}`, move the **contents** of `rice-shell/` into the sibling `neuzot/` directory, including hidden entries. Keep existing Neuzot files, stop on name conflicts and remove only empty directories. Keep a list of moved names until the new session is verified. To roll back, stop the new clients, move only those entries back and restore the previous binaries and session files. The compatibility socket in the runtime directory is independent of these files.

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
