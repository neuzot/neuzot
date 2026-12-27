# Build from git archive --format=tar.gz --prefix=neuzot-<commit>/ <commit>.
%{!?commit:%{error:Pass the full Git commit with --define 'commit HASH'}}
%global shortcommit %{sub %{commit} 1 12}

# Keep the workspace's stripped release profile.
%undefine build_rustflags
%global debug_package %{nil}
%global _build_id_links none

Name:           neuzot-desktop
Version:        0.1.0
Release:        6.git%{shortcommit}%{?dist}
Summary:        Neuzot Wayland desktop session and shell
License:        LicenseRef-Neuzot
Source0:        neuzot-%{commit}.tar.gz

# Set --with rustup when using an existing rustup toolchain outside RPM.
%bcond rustup 0
%if %{without rustup}
BuildRequires:  cargo rust
%endif
BuildRequires:  git-core gzip gcc gcc-c++ make pkgconf-pkg-config systemd-rpm-macros
BuildRequires:  pkgconfig(openssl) pkgconfig(wayland-client) pkgconfig(wayland-server)
BuildRequires:  pkgconfig(wayland-protocols) pkgconfig(xkbcommon) pkgconfig(libseat)
BuildRequires:  pkgconfig(libinput) pkgconfig(libudev) pkgconfig(libsystemd)
BuildRequires:  pkgconfig(libdrm) pkgconfig(gbm) pkgconfig(egl) pkgconfig(gl)
BuildRequires:  pkgconfig(pixman-1) pkgconfig(vulkan) pkgconfig(fontconfig) pkgconfig(freetype2)
Requires:       neuzot-wallpaper
# Earlier PingDial only recognizes home and /usr/local compositors.
Conflicts:      neuzot-pingdial < 0.1.0-4
Requires:       bash coreutils python3 sed util-linux-core
Requires:       systemd dbus-tools dbus-daemon glib2 polkit pam
Requires:       xdg-desktop-portal xdg-desktop-portal-wlr xdg-utils
Requires:       grim slurp wl-clipboard
Requires:       libseat%{?_isa} libinput%{?_isa} libdrm%{?_isa} mesa-libgbm%{?_isa}
Requires:       libwayland-client%{?_isa} libwayland-server%{?_isa} libwayland-egl%{?_isa}
Requires:       libxkbcommon%{?_isa} libglvnd-egl%{?_isa} vulkan-loader%{?_isa}
Recommends:     mesa-dri-drivers mesa-libEGL xorg-x11-server-Xwayland
Recommends:     NetworkManager bluez pipewire wireplumber

%description
The compositor, shell, session services and their helpers ship together to
keep their private interfaces in sync. The display manager and personal
session settings are managed separately.
Source commit: %{commit}

%prep
archive_commit=$(gzip -dc "%{SOURCE0}" | git get-tar-commit-id)
test "$archive_commit" = "%{commit}"
%setup -q -n neuzot-%{commit}
test -f Cargo.lock
test -f smithay/Cargo.toml

%build
rustc --version
cargo --version
cargo build --release --offline --locked --workspace --bins \
    --exclude neuzot-pingdial --exclude neuzot-mouse --exclude neuzot-image-viewer \
    --target-dir "${CARGO_TARGET_DIR:-target}"

%install
for name in comp drawer memo store portal polkit notify tray lock keyhub keyhub-prompt \
            mouse-popup extract extractord native-host; do
    install -Dm0755 "${CARGO_TARGET_DIR:-target}/release/neuzot-$name" \
        "%{buildroot}%{_bindir}/neuzot-$name"
done
for name in autostart session profile ctl; do
    install -Dm0755 "Session/bin/neuzot-$name" "%{buildroot}%{_bindir}/neuzot-$name"
done
install -Dm0644 Application/TranslatePopup/settings/popup.json \
    "%{buildroot}%{_datadir}/neuzot/Application/TranslatePopup/popup.json"
install -Dm0755 Display/bin/neuzot-screenshot "%{buildroot}%{_bindir}/neuzot-screenshot"

install -Dm0755 "${CARGO_TARGET_DIR:-target}/release/neuzot-xremap" \
    "%{buildroot}%{_libexecdir}/neuzot/neuzot-xremap"
install -Dm0644 Input/Keyboard/integration/neuzot-xremap.service -t "%{buildroot}%{_userunitdir}"
install -Dm0644 Shell/Notify/integration/neuzot-clipboard-toast.service -t "%{buildroot}%{_userunitdir}"
cd os/rootfs/usr
install -Dm0644 lib/systemd/user/*.service lib/systemd/user/*.target \
    -t "%{buildroot}%{_userunitdir}"
for dir in dbus-1/services applications wayland-sessions xdg-desktop-portal/portals; do
    install -Dm0644 "share/$dir"/* -t "%{buildroot}%{_datadir}/$dir"
done
install -Dm0644 share/xdg-desktop-portal/*.conf -t "%{buildroot}%{_datadir}/xdg-desktop-portal"

%check
# Every session entry must resolve to a binary from this package.
for entry in "%{buildroot}%{_userunitdir}"/*.service \
             "%{buildroot}%{_datadir}/dbus-1/services"/*.service \
             "%{buildroot}%{_datadir}/applications"/*.desktop \
             "%{buildroot}%{_datadir}/wayland-sessions"/*.desktop; do
    executable=$(sed -nE 's/^Exec(Start)?=([^[:space:]]+).*/\2/p' "$entry")
    if test "$entry" = "%{buildroot}%{_userunitdir}/neuzot-clipboard-toast.service"; then
        test "$executable" = "%{_bindir}/wl-paste"
        grep -q ' %{_bindir}/neuzot-notify$' "$entry"
        test -x "%{buildroot}%{_bindir}/neuzot-notify"
        continue
    fi
    case "$executable" in
        %{_bindir}/neuzot-*|%{_libexecdir}/neuzot/neuzot-xremap) test -x "%{buildroot}$executable" ;;
        *) echo "Unexpected executable in $entry: $executable" >&2; exit 1 ;;
    esac
done

%files
%{_bindir}/neuzot-comp
%{_bindir}/neuzot-drawer
%{_bindir}/neuzot-memo
%{_bindir}/neuzot-store
%{_bindir}/neuzot-portal
%{_bindir}/neuzot-polkit
%{_bindir}/neuzot-notify
%{_bindir}/neuzot-tray
%{_bindir}/neuzot-lock
%{_bindir}/neuzot-keyhub
%{_bindir}/neuzot-keyhub-prompt
%{_bindir}/neuzot-mouse-popup
%dir %{_datadir}/neuzot
%dir %{_datadir}/neuzot/Application
%dir %{_datadir}/neuzot/Application/TranslatePopup
%{_datadir}/neuzot/Application/TranslatePopup/popup.json
%{_bindir}/neuzot-extract
%{_bindir}/neuzot-extractord
%{_bindir}/neuzot-native-host
%{_bindir}/neuzot-autostart
%{_bindir}/neuzot-session
%{_bindir}/neuzot-profile
%{_bindir}/neuzot-ctl
%{_bindir}/neuzot-screenshot
%dir %{_libexecdir}/neuzot
%{_libexecdir}/neuzot/neuzot-xremap
%{_userunitdir}/neuzot-xremap.service
%{_userunitdir}/neuzot-clipboard-toast.service
%{_userunitdir}/neuzot-drawer.service
%{_userunitdir}/neuzot-idle.service
%{_userunitdir}/neuzot-notify.service
%{_userunitdir}/neuzot-polkit.service
%{_userunitdir}/neuzot-portal.service
%{_userunitdir}/neuzot-session.target
%{_userunitdir}/neuzot-store.service
%{_userunitdir}/neuzot-text-extractor.service
%{_userunitdir}/neuzot-tray.service
%{_datadir}/applications/org.neuzot.Memo.desktop
%{_datadir}/dbus-1/services/org.freedesktop.impl.portal.desktop.neuzot.service
%{_datadir}/dbus-1/services/org.neuzot.Store.service
%{_datadir}/wayland-sessions/neuzot.desktop
%{_datadir}/xdg-desktop-portal/neuzot-portals.conf
%{_datadir}/xdg-desktop-portal/portals/neuzot.portal
