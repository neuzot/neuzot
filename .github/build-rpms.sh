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
python3 .github/stage-rpms.py --specs "$target" > /tmp/specs 2>/tmp/build.log || {
    echo "Failed to plan RPMs for $target" >&2
    exit 1
}
mapfile -t specs < /tmp/specs
(( ${#specs[@]} > 0 ))
echo "Resolving build dependencies for ${#specs[@]} RPMs"
rpmspec --define "commit $revision" --define "commit_count $count" \
    -q --buildrequires "${specs[@]}" | sort -u > /tmp/buildrequires
mapfile -t deps < /tmp/buildrequires
dnf install -y dbus-daemon "${deps[@]}"
dnf clean all

# Logs from tools which read private modules can contain source snippets.
# Keep them inside this disposable container, including on failure.
run_private() {
    local phase=$1 start=$SECONDS
    shift
    echo "$phase"
    "$@" > /tmp/build.log 2>&1 || {
        echo "Failed: $phase ($((SECONDS - start))s)" >&2
        return 1
    }
    echo "Finished: $phase ($((SECONDS - start))s)"
}

run_private 'RPM builder tests' python3 os/scripts/test-build-rpm.py
run_private 'Release preflight tests' python3 os/scripts/test-release-preflight.py
run_private 'Fetch locked crates' cargo fetch --locked --target x86_64-unknown-linux-gnu
export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/cargo-target
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
run_private 'Settings tests' cargo test --locked -p neuzot-boundaries --test boundaries 'settings::'
run_private 'Drawer tests' cargo test --locked -p neuzot-drawer --bin neuzot-drawer
# Only structured progress uses FD 3. Keep both diagnostic streams private.
run_private 'RPM build' python3 os/scripts/build-rpm.py --with-deps --binary-only \
    --progress-fd 3 --out /tmp/rpmbuild "$target" 3>&1
run_private 'Verify package set and provenance' python3 .github/stage-rpms.py "$target" /tmp/rpmbuild/RPMS /output
