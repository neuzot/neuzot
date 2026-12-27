%{!?commit:%{error:Pass the full Git commit with --define 'commit HASH'}}
%global shortcommit %{sub %{commit} 1 12}

Name:           neuzot-wallpaper
Version:        0.1.0
Release:        2.git%{shortcommit}%{?dist}
Summary:        Wallpaper selection and adaptive colors for the Neuzot session
License:        LicenseRef-Neuzot
BuildArch:      noarch
Source0:        neuzot-%{commit}.tar.gz
BuildRequires:  git-core gzip systemd-rpm-macros
Requires:       bash coreutils findutils util-linux-core jq procps-ng gawk grep
Requires:       zenity
Recommends:     matugen ImageMagick pastel

%description
Select a wallpaper for the current user and optionally generate adaptive
colors. The session target owns startup. Explicit selections go under
~/Config/Appearance/Wallpaper. Earlier XDG selections remain readable.
Source commit: %{commit}

%prep
archive_commit=$(gzip -dc "%{SOURCE0}" | git get-tar-commit-id)
test "$archive_commit" = "%{commit}"
%setup -q -n neuzot-%{commit}

%install
cd Appearance/Wallpaper
install -Dm0755 bin/neuzot-wallpaper "%{buildroot}%{_bindir}/neuzot-wallpaper"
install -Dm0755 libexec/* -t "%{buildroot}%{_libexecdir}/neuzot"
install -Dm0644 install/neuzot-wallpaper.service -t "%{buildroot}%{_userunitdir}"

%check
for script in "%{buildroot}%{_bindir}/neuzot-wallpaper" "%{buildroot}%{_libexecdir}"/neuzot/*; do
    bash -n "$script"
done
grep -Fx "ExecStart=%{_bindir}/neuzot-wallpaper" "%{buildroot}%{_userunitdir}/neuzot-wallpaper.service"

%files
%{_bindir}/neuzot-wallpaper
%dir %{_libexecdir}/neuzot
%{_libexecdir}/neuzot/adaptive-theme
%{_libexecdir}/neuzot/fcitx5-theme
%{_libexecdir}/neuzot/widget-colors
%{_userunitdir}/neuzot-wallpaper.service
