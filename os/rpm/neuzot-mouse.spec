# Build from git archive --format=tar.gz --prefix=neuzot-<commit>/ <commit>.
%{!?commit:%{error:Pass the full Git commit with --define 'commit HASH'}}
%global shortcommit %{sub %{commit} 1 12}
# Match the NZDIAL01 handshake in crates/neuzot-proto/src/pingdial.rs.
%global dial_protocol 1

# Keep the workspace's stripped release profile and produce two binary RPMs.
%undefine build_rustflags
%global debug_package %{nil}

Name:           neuzot-mouse
Version:        0.1.0
# Bump the numeric release for each shipped change. Git hashes do not sort by age.
Release:        3.git%{shortcommit}%{?dist}
Summary:        Neuzot mouse input and button settings
License:        LicenseRef-Neuzot
Source0:        neuzot-%{commit}.tar.gz

# Set --with rustup when using an existing rustup toolchain outside RPM.
%bcond rustup 0
%if %{without rustup}
BuildRequires:  cargo rust
%endif
BuildRequires:  git-core gzip gcc gcc-c++ make
BuildRequires:  pkgconf-pkg-config systemd-rpm-macros
BuildRequires:  pkgconfig(wayland-client) pkgconfig(xkbcommon)
Requires:       libxkbcommon%{?_isa} libglvnd-egl%{?_isa}
Requires:       libwayland-client%{?_isa} libwayland-egl%{?_isa}
Provides:       neuzot-mouse-ipc = %{dial_protocol}
Conflicts:      (neuzot-pingdial without neuzot-pingdial-ipc = %{dial_protocol})

%description
Mouse button mappings, optional gesture forwarding and a settings editor.
Source commit: %{commit}

%package -n neuzot-pingdial
Summary:        Neuzot radial menu and layout settings
Requires:       libxkbcommon%{?_isa} libglvnd-egl%{?_isa}
Requires:       libwayland-client%{?_isa} libwayland-egl%{?_isa}
Provides:       neuzot-pingdial-ipc = %{dial_protocol}
Conflicts:      (neuzot-mouse without neuzot-mouse-ipc = %{dial_protocol})

%description -n neuzot-pingdial
Wayland radial menu, window-specific commands and a layout editor.
Settings and previews run independently. Right-click gestures use neuzot-mouse.
Source commit: %{commit}

%prep
# Check the Git archive's own commit before trusting its directory name.
archive_commit=$(gzip -dc "%{SOURCE0}" | git get-tar-commit-id)
test "$archive_commit" = "%{commit}"
%setup -q -n neuzot-%{commit}
test -f Cargo.lock
test -f smithay/Cargo.toml

%build
rustc --version
cargo --version
# Isolate artifacts from any target-dir in the user's Cargo configuration.
cargo build --release --locked -p neuzot-mouse -p neuzot-pingdial --bins \
    --offline --target-dir "${CARGO_TARGET_DIR:-target}"

%install
for name in neuzot-mouse neuzot-mouse-settings neuzot-pingdial; do
    install -Dm0755 "${CARGO_TARGET_DIR:-target}/release/$name" "%{buildroot}%{_bindir}/$name"
done
for feature in Input/Mouse Application/PingDial; do
    install -Dm0644 "$feature"/install/*.service -t "%{buildroot}%{_userunitdir}"
    install -Dm0644 "$feature"/install/*.desktop -t "%{buildroot}%{_datadir}/applications"
done
for definition in Input/Bindings/settings/mouse.json Application/PingDial/settings/pingdial.json; do
    install -Dm0644 "$definition" "%{buildroot}%{_datadir}/neuzot/${definition%/settings/*}/${definition##*/}"
done

# Both packages may be installed alone. Only their common parent directory is shared.
%files
%{_bindir}/neuzot-mouse
%{_bindir}/neuzot-mouse-settings
%{_userunitdir}/neuzot-mouse.service
%{_datadir}/applications/org.neuzot.MouseSettings.desktop
%dir %{_datadir}/neuzot
%dir %{_datadir}/neuzot/Input
%dir %{_datadir}/neuzot/Input/Bindings
%{_datadir}/neuzot/Input/Bindings/mouse.json

%files -n neuzot-pingdial
%{_bindir}/neuzot-pingdial
%{_userunitdir}/neuzot-pingdial.service
%{_datadir}/applications/org.neuzot.PingDialSettings.desktop
%dir %{_datadir}/neuzot
%dir %{_datadir}/neuzot/Application
%dir %{_datadir}/neuzot/Application/PingDial
%{_datadir}/neuzot/Application/PingDial/pingdial.json
