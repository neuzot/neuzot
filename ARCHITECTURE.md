# Neuzot 0S Workspace Architecture & Isolation Rules

## Clean-Cut Isolation Principles
1. **Strict Unidirectional DAG:**
   - `apps/*` MUST NEVER depend on another `apps/*` crate in `Cargo.toml`.
   - `apps/*` may depend only on `crates/*` (`neuzot-proto`, `neuzot-ui`, `neuzot-input`).
   - Inter-app communication happens exclusively via D-Bus (`org.neuzot.*`, `org.freedesktop.*`) or Unix sockets.
   - Any compromised or experimental app can be cleanly excised by removing 1 line from root `Cargo.toml` `members` and deleting `apps/<name>/`.
2. **Zero-Runtime Contract Crate (`crates/neuzot-proto`):**
   - Depends solely on `serde` (no DB, GPU, Wayland, or async runtime dependencies).
3. **Process Fault Isolation:**
   - Binaries are deployed independently under `~/.local/bin/neuzot-*` and supervised individually by `systemd --user` (`neuzot-session.target`).
   - A crash in one daemon never takes down another daemon or the shell.
