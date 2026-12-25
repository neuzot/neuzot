# Neuzot user session

The OS image and the per-user installation share the launchers, control commands,
theme helpers and core services in `os/rootfs/usr`. The installer adapts the
binary prefix and service options for a user manager. The local session target,
optional services and extra tools live here. Edit these sources in Neuzot.
Files under the user's bin and systemd directories are installed copies.

## Check the installed session

From the repository root, run this as the desktop user. It compares file
contents and permissions against the current checkout without writing.
Exit status 0 means all files match. Status 1 indicates differences.

```sh
os/scripts/install-user-session.py
```

## Homes managed by nz

Use `nz update` for normal updates. It reads the session file list from the
same GitHub `main` revision it builds, then installs the binaries and session
files under one lock. It records the installation in
`${XDG_STATE_HOME:-$HOME/.local/state}/neuzot/nz-update/core.json` and stores
backups alongside it in `backup-*`. Local checkout edits only affect the check
above. The check may report differences when the checkout differs from `main`.

The standalone installer refuses `--apply` with exit status 2 when the target
home contains `.local/bin/nz` or `.local/state/neuzot/nz-update/`. For the
current home it also checks `$XDG_STATE_HOME/neuzot/nz-update/` when set.
It never starts a full update automatically.

## Standalone installation and staging

On a home without nz, run `os/scripts/install-user-session.py --apply` to
install the session from this checkout. Use `--home DIR` on both the install
and check commands to stage in a separate home.

The standalone installer writes to `~/.local/{bin,libexec/neuzot}`,
`~/.config/systemd/user` and the desktop and D-Bus entries in `~/.local/share`.
It backs up existing files it replaces under `~/.local/state/neuzot/session-backup-*`.
It leaves Rust binaries, personal settings, drop-ins, enablement and running
services alone. Run `systemctl --user daemon-reload` after installing into
your home to load unit definitions without restarting services. Session
changes take effect at the next login. The optional mouse, wheel and text extractor
units need their own dependencies and enablement. Xremap needs a local keyboard
configuration. The OS image keeps its own startup target and demo content.

## Local profiles

Run `neuzot-profile new default` once to snapshot the current desktop. The
first profile becomes active. Edit `~/.config/neuzot/profiles/default/session.env`
(or the equivalent under `$XDG_CONFIG_HOME`). Use plain, unquoted assignments
with one key per line. Blank lines and lines starting with `#` are ignored.
Only `${HOME}` expands. Shell expressions are never evaluated.

```dotenv
QT_FONT_DPI=120
GDK_DPI_SCALE=1.25
QT_QPA_PLATFORMTHEME=qt6ct
GTK_IM_MODULE=fcitx
QT_IM_MODULE=fcitx
XMODIFIERS=@im=fcitx
FCITX_ADDON_DIRS=/usr/lib64/fcitx5:${HOME}/.local/lib/fcitx5
```

Other supported settings are `QT_QPA_PLATFORM`, `GTK_USE_PORTAL`,
`MOZ_ENABLE_WAYLAND`, `ELECTRON_OZONE_PLATFORM_HINT`, `GLFW_IM_MODULE`,
`NEUZOT_X11_GTK_IM_MODULE` and `NEUZOT_SESSION_RESTORE`.
Keep secrets out of session variables. A profile is trusted local configuration.
Its keybindings can run commands.

```sh
neuzot-profile new work   # copy live settings and the active session.env
neuzot-profile use work   # schedule the switch for next login
neuzot-profile list       # show active and pending names
neuzot-profile cancel     # keep the current profile
neuzot-profile save       # refresh the active snapshot from the desktop
```

Each folder holds `session.env` and snapshots of `comp.json`, `keybinds.json`,
`mouse.json`, `current_wallpaper`, `ui.json` and `translate_popup.json` when
present. Change active desktop settings through the normal UI or live files.
The launcher saves those changes to the outgoing profile just before a switch.
Edit an inactive profile's snapshots to customize it before selection. Missing
files in the incoming profile leave live settings unchanged. An invalid JSON
object or unsupported environment key defers the switch. Ordinary logins only
read the active environment. The wallpaper file stores a path, not image data.

Edit active shortcuts in `$XDG_CONFIG_HOME/neuzot/keybinds.json` (default
`~/.config/neuzot/keybinds.json`). A profile switch can restore this file.
Ordinary logins ignore legacy `keybinds.pending` and `keybinds.base` files.

Account and provider configuration, credentials, calendar data, chat history
and unrelated home files stay outside the profile. Profiles stay on this
machine. Back up the profile directory privately after `neuzot-profile save`.
