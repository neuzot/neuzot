"""Check the release package set and RPM headers before copying any files."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile

# Changes to the desktop dependency graph must not silently publish new tools.
PUBLIC = {"neuzot-" + name for name in """
    desktop session drawer explorer memo terminal store portal polkit notify tray
    lock keyhub translate-popup text-extractor keyboard screenshot wallpaper comp
    filesystem ai-worker translation-service
""".split()}


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def verify_licenses(path, name, revision, sources):
    # Keep this check usable for downloaded binaries too. In CI compare the
    # payload digests against the pinned files prepared before rpmbuild.
    query = r"[%{FILENAMES}\t%{FILEFLAGS:fflags}\t%{FILEDIGESTS}\n]"
    files = {}
    rows = subprocess.check_output(["rpm", "-qp", "--qf", query, path], text=True)
    for row in rows.splitlines():
        filename, flags, digest = row.split("\t")
        if "l" in flags:
            files[filename] = digest
    docs = ("LICENSE", "THIRD-PARTY-NOTICES.txt")
    for doc in docs:
        digest = files.get(f"/usr/share/licenses/{name}/{doc}", "")
        if not re.fullmatch("[a-f0-9]{64}", digest) or digest == hashlib.sha256(b"").hexdigest():
            raise ValueError(f"{name}: missing or empty %license {doc}")
    if sources is None:
        return
    with tarfile.open(sources / f"{name}-{revision}.tar.gz") as archive:
        for doc in docs:
            entry = archive.getmember(f"neuzot-{revision}/{doc}")
            if not entry.isfile():
                raise ValueError(f"{name}: invalid source {doc}")
            data = archive.extractfile(entry).read()
            if hashlib.sha256(data).hexdigest() != files[f"/usr/share/licenses/{name}/{doc}"]:
                raise ValueError(f"{name}: packaged {doc} differs from source")


def verify(source, expected, revision, count, dist, sources=None):
    found = {}
    for path in sorted(source.glob("*/*.rpm")):
        if path.is_symlink() or not path.is_file() or path.parent.is_symlink():
            raise ValueError("expected a regular RPM file")
        subprocess.run(["rpm", "--checksig", "--nosignature", path], check=True)
        query = "%{NAME} %{VERSION} %{RELEASE} %{ARCH} %{SOURCERPM}\\n%{DESCRIPTION}"
        header, description = output("rpm", "-qp", "--qf", query, path).split("\n", 1)
        name, version, release, arch, srpm = header.split()
        if name not in expected or name in found:
            raise ValueError(f"unexpected or duplicate RPM: {name}")
        spec = expected[name]
        planned = (spec["release_template"].replace("%{commit_count}", str(count))
                   .replace("%{shortcommit}", revision[:12]).replace("%{?dist}", dist))
        if (version != spec["version"] or release != planned
                or arch not in {"x86_64", "noarch"} or arch != path.parent.name
                or not re.fullmatch(r"[0-9]+(\.[0-9]+)*", version)
                or not re.fullmatch(rf"[0-9]+\.{count}\.git{revision[:12]}{re.escape(dist)}", release)
                or srpm != f"{name}-{version}-{release}.src.rpm"
                or path.name != f"{name}-{version}-{release}.{arch}.rpm"
                or f"Source commit: {revision}" not in description.splitlines()):
            raise ValueError(f"wrong architecture, source or filename: {path.name}")
        verify_licenses(path, name, revision, sources)
        found[name] = path
    if missing := expected.keys() - found.keys():
        raise ValueError(f"missing RPMs: {sorted(missing)}")
    return found.values()


def release_plan(target):
    plan = json.loads(output("python3", "os/scripts/build-rpm.py", "--plan", "--with-deps", target))
    expected = set(plan["rpms"])
    if target == "neuzot-desktop":
        if expected != PUBLIC:
            raise ValueError(f"review changed public package set: {sorted(expected ^ PUBLIC)}")
    elif target != "neuzot-bootc":
        raise ValueError("unsupported build target")
    return plan


def main(target, source, dest):
    plan = release_plan(target)
    dist = output("rpm", "--eval", "%{?dist}")
    if target == "neuzot-desktop" and dist != ".fc45":
        raise ValueError("expected Fedora 45")
    files = verify(Path(source), plan["rpms"], plan["revision"], plan["commit_count"], dist,
                   Path(source).parent / "SOURCES")
    directory = Path(dest)
    if any(directory.iterdir()):
        raise ValueError("output directory must be empty")
    with (directory / "SHA256SUMS").open("x") as sums:
        for path in files:
            copy = directory / path.name
            shutil.copyfile(path, copy)
            with copy.open("rb") as f:
                digest = hashlib.file_digest(f, "sha256").hexdigest()
            print(f"{digest}  {copy.name}", file=sums)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--specs"]:
        for name in release_plan(sys.argv[2])["rpms"]:
            print(f"os/rpm/{name}.spec")
    else:
        main(*sys.argv[1:])
