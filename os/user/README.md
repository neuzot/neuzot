# Neuzot user session

The OS image and the per-user installation share the launchers, control commands,
theme helpers and core services in `os/rootfs/usr`. The installer adapts the
binary prefix and service options for a user manager. The local session target,
optional services and extra tools live here. Edit these sources in Neuzot.
Files under the user's bin and systemd directories are installed copies.

From the repository root, run the following as the desktop user.

```sh
os/scripts/install-user-session.py          # list differences, exit 1 on drift
os/scripts/install-user-session.py --apply  # back up and install
os/scripts/install-user-session.py          # verify
```

The installer writes to `~/.local/{bin,libexec/neuzot}`,
`~/.config/systemd/user` and the desktop and D-Bus entries in `~/.local/share`. It saves changed originals under
`~/.local/state/neuzot/session-backup-*`. It leaves Rust binaries, personal
settings, drop-ins, enablement and running services alone. Run
`systemctl --user daemon-reload` to load unit definitions without restarting
services. Session changes take effect at the next login. Use `--home DIR`
to stage in a temporary home. The optional mouse, wheel and text extractor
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

Account and provider configuration, credentials, calendar data, chat history
and unrelated home files stay outside the profile. Profiles stay on this
machine. Back up the profile directory privately after `neuzot-profile save`.
