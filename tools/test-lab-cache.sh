#!/usr/bin/env bash
# Exercise the real launcher without building anything or using the user's cache.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/home" PATH="$tmp/bin:$PATH"
base="$HOME/.cache/neuzot-test"
cache="$base/managed-v1"
mkdir -p "$tmp/bin" "$base/xvfb" "$base/aaaaaaaaaaaa/target"
cat > "$tmp/bin/cargo" <<'STUB'
#!/usr/bin/env bash
set -eu
[[ $CARGO_INCREMENTAL == 0 && $CARGO_PROFILE_DEV_DEBUG == line-tables-only ]]
while [[ $1 != --target-dir ]]; do shift; done
[[ $2 == "$HOME/.cache/neuzot-test/managed-v1/"*/runner ]]
# A different launcher's cleaner cannot acquire the active directory.
if flock -xn "${2%/runner}" true; then exit 1; fi
STUB
cat > "$tmp/bin/du" <<'STUB'
#!/usr/bin/env bash
# A newer 8 GiB entry leaves too little budget for the next 8 GiB entry.
case "${!#}" in
    */000000000005|*/000000000004) printf '8388608\tcache\n' ;;
    *) exec /usr/bin/du "$@" ;;
esac
STUB
chmod +x "$tmp/bin/"*
for n in {1..5}; do
    dir="$cache/$(printf '%012d' "$n")"
    mkdir -p "$dir/runner" "$dir/target"
    touch -d "@$n" "$dir"
done
ln -s "$base/aaaaaaaaaaaa" "$cache/bbbbbbbbbbbb"
exec 7<"$cache/000000000001"
flock -s 7
tools/lab suites
for n in 1 3 5; do
    [[ -d $cache/00000000000$n/target && -d $cache/00000000000$n/runner ]]
done
for n in 2 4; do
    [[ ! -e $cache/00000000000$n/target && ! -e $cache/00000000000$n/runner ]]
done
flock -u 7
tools/lab suites
[[ ! -e $cache/000000000001/target && -d $base/aaaaaaaaaaaa/target && -d $base/xvfb ]]
echo 'PASS lab cache retention, budget, leases and legacy isolation'
