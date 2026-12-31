#!/usr/bin/env bash
# Runs inside a disposable Fedora container. Only verified binaries leave it.
set -euo pipefail
target=${1:?expected neuzot-desktop or neuzot-bootc}
case "$target" in
    neuzot-desktop|neuzot-bootc) ;;
    *) exit 2 ;;
esac

dnf install -y git-core python3 rpm-build redhat-rpm-config tar gzip findutils
git config --global --add safe.directory '*'
revision=$(git rev-parse HEAD)
[[ "$revision" == "$GITHUB_SHA" ]]
count=$(git rev-list --count "$revision")
rpmspec --define "commit $revision" --define "commit_count $count" \
    -q --buildrequires os/rpm/*.spec | sort -u > /tmp/buildrequires
mapfile -t deps < /tmp/buildrequires
dnf install -y dbus-daemon "${deps[@]}"
dnf clean all

# Logs from tools which read private modules can contain source snippets.
# Keep them inside this disposable container, including on failure.
run_private() {
    local phase=$1
    shift
    echo "$phase"
    "$@" > /tmp/build.log 2>&1 || {
        echo "Failed: $phase" >&2
        return 1
    }
}

run_private 'RPM builder tests' python3 os/scripts/test-build-rpm.py
run_private 'Release preflight tests' python3 os/scripts/test-release-preflight.py
run_private 'Fetch locked crates' cargo fetch --locked --target x86_64-unknown-linux-gnu
export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/cargo-target
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
run_private 'Settings tests' cargo test --locked -p neuzot-boundaries --test boundaries 'settings::'
run_private 'Drawer tests' cargo test --locked -p neuzot-drawer --bin neuzot-drawer
run_private 'RPM build' python3 os/scripts/build-rpm.py --with-deps --out /tmp/rpmbuild "$target"
run_private 'Verify package set and provenance' python3 .github/stage-rpms.py "$target" /tmp/rpmbuild/RPMS /output
