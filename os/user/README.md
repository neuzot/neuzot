# Neuzot user session

The OS image and the desktop RPM share [launchers](../../Session/bin/),
[display commands](../../Display/bin/) and [units](../rootfs/usr/lib/systemd/user/).
The legacy installer adapts the executable prefix for a separate home. The local session target,
optional services and extra tools live here. Edit these sources in Neuzot.
Files under the user's bin and systemd directories are installed copies.

## Check the installed session

From the repository root, run this as the desktop user. It compares file
contents and permissions against the current checkout without writing.
One extra trailing blank line in legacy systemd units is ignored.
Exit status 0 means all files match. Status 1 indicates differences.

```sh
os/scripts/install-user-session.py
```

## Homes with a legacy installation record

Keep the old installation record and rollback files when retiring the updater.
The standalone installer refuses `--apply` with exit status 2 when it finds
a system session at `/usr/bin/neuzot-session` for the account’s login home,
`.local/bin/nz`, `.local/state/neuzot/nz-update/` or the equivalent current
user state directory under `$XDG_STATE_HOME`. Use an empty staging home to
check the session files. Leave the updater and its compatibility commands
outside the search path so they cannot reinstall home copies over a migration.

## Standalone installation and staging

Use `os/scripts/install-user-session.py --home DIR --apply` with an empty staging
directory for legacy comparisons. Omit `--apply` to check again. Existing home
units and D-Bus entries take precedence over system files. Preserve the complete
original set outside the search paths during a coordinated session switch.

Install the system wallpaper package before using the new target. It supplies
the launcher, theme helpers and user unit. Both targets start it once.
The standalone installer writes to `~/.local/bin`,
`~/.config/systemd/user` and the desktop and D-Bus entries in `~/.local/share`.
It backs up existing files it replaces under `~/.local/state/neuzot/session-backup-*`.
It leaves Rust binaries, personal settings, drop-ins, enablement and running
services alone. Run `systemctl --user daemon-reload` after installing into
your home to load unit definitions without restarting services. Session
changes take effect at the next login. The optional wheel and text extractor
units need their own dependencies and enablement. Xremap needs a local keyboard
configuration. The OS image enables automatic lock globally. On a host that
installs the RPM, opt in with `systemctl --user enable neuzot-idle.service`.
Use `neuzot-ctl idle on` to start it just for the current session.

## Desktop migration

[Image Viewer](../rpm/neuzot-image-viewer.spec) and [Wallpaper](../rpm/neuzot-wallpaper.spec)
can be staged separately. [Desktop](../rpm/neuzot-desktop.spec) needs Wallpaper and contains
the session, compositor, shell, portal, authentication helpers and text extractor.
It ships a Wayland session entry but leaves the host's greetd configuration alone.
The [image template](../rootfs/etc/greetd/config.toml) is for a clean image.
When PingDial is installed, use Mouse and PingDial release 4 or later before
switching to the Desktop RPM. Earlier PingDial releases cannot find the
translation popup when the compositor runs from `/usr/bin`.

1. Check `rpmkeys --checksig`, then `rpm -U --test` with the intended signed binary RPMs.
   Compare `rpm -qpl` with existing files, including unowned ones. Preserve local copies,
   file modes, symlinks, service enablement and both login entry points before installing.
2. For Image Viewer, check the home launcher and binary together. For Wallpaper, check
   the user unit, launcher and three helpers. Verify the new paths before moving legacy
   files out of the search path. Keep user settings and MIME defaults.
3. Switch Desktop from a tested recovery console with the graphical session stopped.
   Keep the compositor, Drawer, KeyHub, portal, popup, extractor and browser host together.
   Move shadowing home definitions out of the search path together, including
   the legacy session target, clipboard toast unit and both D-Bus activators.
   Reload the user manager. Restore only the per-user choices already in use.
   For example, `systemctl --user add-wants neuzot-session.target neuzot-fcitx5.service neuzot-xremap.service`
   retains existing local input helpers. Use `systemctl --user enable neuzot-clipboard-toast.service`
   for copy feedback. Use `systemctl --user reenable neuzot-text-extractor.service`
   to replace an existing link to the retired home unit. Verify the targets of the
   links in `neuzot-session.target.wants` before starting a graphical session.
   Update host login commands last. Preserve automatic login policy, authentication
   checks and personal overrides. Check the actual user units and executable paths.
4. If login, input, IPC or recovery fails, restore the previous set in the console.
   Undo only this transaction, restore displaced host entries and home files, reload the
   user manager and check the old login command before re-entry. Keep the previous
   working files until a fresh login and recovery are verified.

<a id="rpm-recovery"></a>

## Mouse and PingDial

[One RPM spec](../rpm/neuzot-mouse.spec) builds two independently installable
packages. Settings and previews work separately. Right-click gestures need
both packages and an enabled binding. Each package supplies a user service in
`/usr/lib/systemd/user` and a settings launcher in `/usr/share/applications`.
Existing home copies take precedence over the RPM units. Check `systemctl --user show -p FragmentPath -p ExecStart neuzot-mouse.service neuzot-pingdial.service`
before switching services. Installing the RPMs leaves per-user enablement unchanged.

| Package and installation sources | Settings command | Personal overrides |
|---|---|---|
| [neuzot-mouse](../../Input/Mouse/install/) | `/usr/bin/neuzot-mouse-settings` | `~/Config/Input/Bindings/mouse.json` |
| [neuzot-pingdial](../../Application/PingDial/install/) | `/usr/bin/neuzot-pingdial --settings` | `~/Config/Application/PingDial/pingdial.json` |

Set the side-button hold delay (`side_ms`) and right-click gesture thresholds
in Mouse. Set the center dead zone and menu commands in PingDial.
`dial_enabled` in Mouse controls invocation. The PingDial user unit controls
startup at login. The same relative settings paths under `/usr/share/neuzot`
and `/etc/neuzot` supply defaults and host overrides, respectively.
The [translation popup](../../Application/TranslatePopup/README.md)
retains its own installation and settings.

Append `--list`, `--set KEY JSON` or `--reset KEY` to either settings command.
For example, `neuzot-pingdial --settings --set browser.r '"browser.next-tab"'`
changes the right slot for all supported browsers. To review the old
`mouse.json` before switching, run `cargo run --locked -p neuzot-pingdial
--example import-mouse` from the checkout with both definitions installed.
Append `-- --apply` only to import the reviewed differences. It does not
change the old file or enable services.

### Signed installation and recovery

From the repository root, use a committed revision with a bumped numeric
release and a populated Cargo cache. The build runs offline. Add
`--with rustup` to `rpmbuild` for a toolchain supplied by rustup.

```sh
commit=$(git rev-parse HEAD)
top=$(mktemp -d)
mkdir "$top/SOURCES"
git archive --format=tar.gz --prefix="neuzot-$commit/" "$commit" \
    Cargo.toml Cargo.lock Application Appearance Compositor Display Input Security Session Shared Shell Storage smithay os \
    > "$top/SOURCES/neuzot-$commit.tar.gz"
git show "$commit:os/rpm/neuzot-mouse.spec" > "$top/neuzot-mouse.spec"
rpmbuild -ba --define "_topdir $top" --define "commit $commit" "$top/neuzot-mouse.spec"
```

Sign both binary RPMs and the source RPM with the dedicated release key.
Keep each pair in its own directory under `os/out/rpm/` with the source RPM
in `SRPMS/`. Each package description records the source commit. Keep the
previous working pair accessible from a console.

For an approved installation, compare the full public key fingerprint with
the administrator's trusted copy before using `sudo rpmkeys --import`.
Set `release` to the chosen directory containing just the two binary RPMs,
then run each step only after the preceding command succeeds.

```sh
rpmkeys --checksig "$release"/*.x86_64.rpm
sudo dnf5 --disable-repo='*' --setopt=localpkg_gpgcheck=True install "$release"/*.x86_64.rpm
rpm -V neuzot-mouse neuzot-pingdial
```

Stop on a missing dependency, bad signature or file mismatch. For upgrades
and later downgrades, stop both services first. Use the corresponding
`upgrade` or `downgrade` operation with the two files from one directory.
Recheck package ownership, loaded unit paths and the running executables.

### First switch from the home installation

The old Drawer can overwrite newer translation settings. The compatible
session archive contains eight regular files for the existing session bin
directory. Switch the compositor, Drawer, translation popup, extractor client,
extractor daemon, browser native host, KeyHub and KeyHub prompt together.
Keep KeyHub's path and executable identity checks intact.

1. Verify the detached signatures of the session and recovery archives.
   Extract both into empty directories. Compare the recovery archive with the
   current home, including the Mouse unit, enablement link and launcher.
   Refresh and re-sign the recovery archive if the installation has changed.
   Preserve any personal settings being migrated separately.
2. Work from a tested console after the graphical session ends. Prevent
   automatic re-entry and check that no old processes or activation routes
   can restart during replacement. Leave the old Mouse executables available
   for recovery. Use absolute RPM paths while they remain on the search path.
   Move the home unit, enablement link and launcher out of their search paths.
3. Replace and verify all eight files before starting a session. The copies
   are separate writes. If interrupted, restore the entire previous set before
   login. Check file modes and SELinux labels. Reload the user manager and
   check `FragmentPath` and `ExecStart` before enabling the chosen RPM units
   for that user. At login check the running executables, input, Drawer,
   both translation actions and authentication.
4. To undo a first switch, stop the new services and undo only the enablement
   changes made for that user. With the session stopped, restore the verified
   home files, link, permissions and security labels. Reload units, confirm
   the original paths and resume the previous login. Keep personal settings
   and credentials untouched. Remove the RPMs only if no other account needs
   them.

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
present. The legacy `mouse.json` snapshot still includes the popup switch.
Profile changes leave Mouse and PingDial overrides under `~/Config` alone.
Change active desktop settings through the normal UI or live files.
The launcher saves those changes to the outgoing profile just before a switch.
Edit an inactive profile's snapshots to customize it before selection. Missing
files in the incoming profile leave live settings unchanged. An invalid JSON
object or unsupported environment key defers the switch. Ordinary logins only
read the active environment. The wallpaper file stores a path, not image data.

Use `neuzot-ctl settings shortcuts --path` to find the active bindings.
Run `neuzot-ctl settings shortcuts` to edit `~/Config/Input/Keyboard/keybinds.json`.
Before the first edit, an existing XDG file still takes priority over host and OS
defaults. Each source holds the complete binding list.

When switching profiles, the launcher restores snapshots to the
[personal settings paths](../../README.md#설정과-설치본-구별하기).
It keeps the previous XDG copies available for older releases. Restoring
an earlier RPM set also restores the older lookup rules. Save any changes
made in the new paths before switching back.
Ordinary logins ignore legacy `keybinds.pending` and `keybinds.base` files.

Account and provider configuration, credentials, calendar data, chat history
and unrelated home files stay outside the profile. Profiles stay on this
machine. Back up the profile directory privately after `neuzot-profile save`.
