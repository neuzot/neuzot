# Neuzot 0S — Immutable `bootc` OS Image Pipeline

The Fedora bootc image builds the workspace with its local Smithay patch. It ships the compositor, the desktop services in `neuzot-session.target`, and two helpers alongside the drawer in `/usr/bin`. The drawer starts `neuzot-keyhub` and `neuzot-mouse-popup` on demand. Popup text extraction uses the included `neuzot-text-extractor.service`, enabled per user. The [session sources](../Session/bin/) and [system units](rootfs/usr/lib/systemd/user/) are shared with the desktop RPM. Only the image supplies the greetd template. Preserve each host's actual login policy when switching.

New accounts use the compositor's built-in shortcuts. Super+Enter opens Foot, Super+Q closes a window and Super+Shift+E ends the session. An account's nonempty `~/.config/neuzot/keybinds.json` replaces the built-in bindings. The image leaves that file alone because the development keymap calls personal scripts absent from the image.

## Per-user installation and profiles

See [User session](user/README.md) for local installation, profile selection and
the shared source for launchers and systemd units. The image includes
`neuzot-profile`. Accounts without an active profile keep the built-in defaults.

## Session recovery

The image starts at the greetd login prompt on VT 1. After authentication, `neuzot-autostart` imports the new display environment, then asks the compositor to restore once. A standalone or nested compositor leaves the saved session alone by default.

For GTK apps on XWayland, the compositor publishes the configured
`GTK_IM_MODULE` as the X11-only `Gtk/IMModule` setting before its X11 display
is advertised. This works independently of the app's launch parent, including
Drawer launches and restored windows. An X11 GTK app's own `GTK_IM_MODULE`
still takes precedence. Leave both variables unset to keep GTK defaults; set
`NEUZOT_X11_GTK_IM_MODULE` before compositor startup to choose an X11-only
policy, or set it empty to disable publication. No native Wayland GTK
environment, Fcitx service, or active IME is changed by this setting.


The compositor samples managed windows every 500 ms and flushes on a clean exit. A crash can lose changes since the last successful write. The private file `${XDG_STATE_HOME:-$HOME/.local/state}/neuzot/session/last.json` contains app IDs, the active workspace, layout, window order, focus, floating rectangles, snap, maximization, fullscreen, tile ratios and scroller state. Titles, commands, arguments, environment variables and window contents stay out of the file. A malformed checkpoint is kept as `rejected-*.json`. A second session cannot write to the same profile while the first owns it.

GIO launches installed desktop entries matching a saved ID or a unique startup class. Hidden, terminal-mode, missing and ambiguous entries are skipped. Up to 128 placements and 32 launches are considered. Existing windows are reused. Each app receives one launch, except Foot and Kitty, which open fresh shells for individual windows. Additional windows, documents, unsaved changes and tabs depend on the application's own recovery support. During the first 15 seconds, windows with the same ID claim placements in saved order. If every launch fails and no eligible window appears, the previous checkpoint survives an empty logout.

- `neuzot-ctl session status` shows whether recovery is active, how many windows were requested, placed, pending or expired, and whether the writer reported a failure.
- `neuzot-ctl session disable` skips both reading and writing from the next login and retains the previous file. `neuzot-ctl session enable` removes the `${XDG_CONFIG_HOME:-$HOME/.config}/neuzot/session.disabled` marker. Set `NEUZOT_SESSION_RESTORE=0` in the session environment to skip one login.

## Long-running jobs

Run noninteractive work in a named systemd user service from the start. The first command enables lingering for the account, so the user manager can stay up after the last logout. This affects all of the account's user services and may require authorization.

```bash
neuzot-ctl job enable
neuzot-ctl job start build --artifact target/release/example -- cargo build --release
neuzot-ctl job list
neuzot-ctl job status build
neuzot-ctl job runs build
neuzot-ctl job inspect RUN_ID       # use the ID printed by start or runs
neuzot-ctl job logs RUN_ID
neuzot-ctl job stop build
```

Each job starts in the current directory with the caller's PATH and no terminal input. The service removes display and compositor variables. A duplicate running name is rejected. Each explicit invocation gets a different run ID. Its private output and small state record remain under `$XDG_STATE_HOME/neuzot/jobs` (default `~/.local/state/neuzot/jobs`) even when systemd unloads the unit. `logs build` selects the newest recorded run of that name; an exact run ID is unambiguous.

`--artifact` records a path only: Neuzot does not read, copy, validate or import that file. The record does not save the command, environment or terminal contents. Output may still contain anything printed by the command. Each run retains up to 2 MiB of combined stdout and stderr, followed by a truncation notice if more output is discarded. Inspection reports truncation or an incomplete capture. Neuzot admits at most 64 saved run records and never deletes older records automatically. When the record limit is reached, no new managed service is started until existing records are reviewed and space is freed. Existing larger logs are not rewritten. Jobs end on reboot: the last run may display as interrupted, never as automatically restarted. Existing terminal processes are unaffected. If no other service needs lingering, `loginctl disable-linger "$UID"` reverses the account setting.

## GitHub Actions

The [Neuzot OS workflow](../.github/workflows/os.yml) runs the offline OS
checks and release preflight tests on pull requests targeting `main`.
Pushes to `main` and manual runs on `main` also build the bootc image and
check the resulting QCOW2 with `qemu-img check`.

Download the artifact from the workflow run within three days. Extract it
and run `sha256sum -c disk.qcow2.sha256` alongside the disk. The runner
replaces the local VM blueprint with empty customizations, so the disk
has no test login. Provision an account before interactive use. This is a
build artifact without a boot test or release qualification.

## Quickstart

```bash
# 1. Run offline pipeline verification harness
./os/scripts/verify-os.sh

# 2. Build the bootc OCI container image (multi-stage Cargo release + fedora-bootc)
./os/scripts/build-image.sh --rootful --tag localhost/neuzot-0s:latest

# 3. Convert the OCI image into a bootable QCOW2 VM disk
./os/scripts/build-disk.sh --image localhost/neuzot-0s:latest --type qcow2

# 4. Boot Neuzot 0S in QEMU/KVM (SSH forwarded on 127.0.0.1:2222)
./os/scripts/run-vm.sh
```

## Offline release qualification (separate from local QEMU)

The Quickstart above is a development VM flow. Its disk builder hardcodes
`os/config.toml`, which is a QEMU fixture containing a test password, and
may pull or run privileged tools. Do not use that blueprint for a public
image. The following Python 3.11+ preflight is separate: it never invokes
the disk builder, changes a system, fetches an image, or produces a release.

Prepare an explicit production blueprint with **no** `customizations.user`
`password` field (keep installation authentication in the approved production
installer policy). Export the exact build source to an ordinary archive from a
clean checkout. For an uncommitted candidate use an explicitly curated,
disposable source snapshot containing the intended changes; do not archive an
active home directory, Git metadata, build cache, or local credentials.
The source revision is the full Git commit anchoring the snapshot; the archive's
SHA-256 identifies the exact bytes, including candidate changes if present.

Use a separate evidence JSON with these fields (schematic placeholders, not
passing values):

```json
{
  "source_revision": "<full Git revision>",
  "source_snapshot_sha256": "<source archive SHA-256>",
  "blueprint_sha256": "<production blueprint SHA-256>",
  "base_ref": "<registry/base@sha256:digest>",
  "builder_ref": "<registry/image-builder@sha256:digest>",
  "image_ref": "<registry/neuzot@sha256:digest>",
  "osbuild_manifest_sha256": "<generated manifest SHA-256>",
  "disk_sha256": "<generated disk SHA-256>"
}
```

Use the base, builder, and candidate image digests that the approved builder
actually consumed. Record digests from its outputs, not from mutable tags.
The last two fields are only required when using the `artifacts` phase.

```bash
python3 os/scripts/release-preflight.py inputs \
  --blueprint production.toml --source-snapshot candidate.tar --provenance release.json

# After separate approved disk conversion:
python3 os/scripts/release-preflight.py artifacts \
  --blueprint production.toml --source-snapshot candidate.tar --provenance release.json \
  --osbuild-manifest manifest-qcow2.json --disk disk.qcow2

python3 os/scripts/test-release-preflight.py
```

The artifact phase requires the candidate digest in the OSBuild manifest's
container-source map and compares the actual manifest and disk hashes. The
preflight verifies local consistency, not the truth of recorded provenance
or the absence of credentials elsewhere. Signing and signature verification,
real installation, boot, and an A → B → A trial on the same disposable disk
with original-file hash checks are independent gates.
