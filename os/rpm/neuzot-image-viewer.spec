# Build from git archive --format=tar.gz --prefix=neuzot-<commit>/ <commit>.
%{!?commit:%{error:Pass the full Git commit with --define 'commit HASH'}}
%global shortcommit %{sub %{commit} 1 12}

# Keep the workspace's stripped release profile and ship only the two listed files.
%undefine build_rustflags
%global debug_package %{nil}
%global _build_id_links none

Name:           neuzot-image-viewer
Version:        0.1.0
# Bump the numeric release for each shipped change. Git hashes do not sort by age.
Release:        2.git%{shortcommit}%{?dist}
Summary:        Neuzot image viewer for PNG and JPEG files
License:        LicenseRef-Neuzot
Source0:        neuzot-%{commit}.tar.gz

# Set --with rustup when using an existing rustup toolchain outside RPM.
%bcond rustup 0
%if %{without rustup}
BuildRequires:  cargo rust
%endif
BuildRequires:  git-core gzip gcc gcc-c++ make desktop-file-utils
BuildRequires:  pkgconf-pkg-config pkgconfig(wayland-client) pkgconfig(xkbcommon)
Requires:       libxkbcommon%{?_isa} libglvnd-egl%{?_isa}
Requires:       libwayland-client%{?_isa} libwayland-egl%{?_isa}

%description
View local PNG and JPEG images in a standalone Wayland window.
Source commit: %{commit}

%prep
# Check the Git archive's own commit before trusting its directory name.
archive_commit=$(gzip -dc "%{SOURCE0}" | git get-tar-commit-id)
test "$archive_commit" = "%{commit}"
%setup -q -n neuzot-%{commit}
test -f Cargo.lock
test -f smithay/Cargo.toml
test -f Application/ImageViewer/Cargo.toml
test -f Application/ImageViewer/install/org.neuzot.ImageViewer.desktop

%build
rustc --version
cargo --version
cargo build --release --locked -p %{name} --bin %{name} \
    --offline --target-dir "${CARGO_TARGET_DIR:-target}"

%install
install -Dm0755 "${CARGO_TARGET_DIR:-target}/release/%{name}" "%{buildroot}%{_bindir}/%{name}"
desktop-file-install --dir="%{buildroot}%{_datadir}/applications" \
    Application/ImageViewer/install/org.neuzot.ImageViewer.desktop
test -x "%{buildroot}%{_bindir}/%{name}"
grep -Fx "TryExec=%{_bindir}/%{name}" "%{buildroot}%{_datadir}/applications/org.neuzot.ImageViewer.desktop"

%files
%{_bindir}/%{name}
%{_datadir}/applications/org.neuzot.ImageViewer.desktop
