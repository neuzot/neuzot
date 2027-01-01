"""Assign worktree files to reviewers and verify explicit, content-bound checklists."""

import argparse
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import NamedTemporaryFile
import tomllib


ROOT = Path(__file__).resolve().parents[2]


def git_files(repo, *flags):
    output = subprocess.check_output(["git", "ls-files", "-z", *flags], cwd=repo)
    return [os.fsdecode(item) for item in output.split(b"\0") if item]


def inventory(root, repo):
    """Git's recursive ls-files omits untracked files and uninitialized modules."""
    paths = set(git_files(repo, "--others", "--exclude-standard"))
    for record in git_files(repo, "--stage"):
        header, name = record.split("\t", 1)
        mode, _, stage = header.split()
        path = repo / name
        if stage != "0":
            raise ValueError(f"unmerged path: {path}")
        if mode == "160000":
            if path.is_symlink() or not (path / ".git").exists():
                raise ValueError(f"submodule unavailable: {path} (git submodule update --init --recursive)")
            yield from inventory(root, path)
        else:
            paths.add(name)
    for name in sorted(paths):
        path = repo / name
        if name.endswith("/") or path.parent.resolve() != path.parent:
            raise ValueError(f"cannot inventory nested repository or redirected directory: {path}")
        if not (path.is_symlink() or path.is_file() or not path.exists()):
            raise ValueError(f"unsupported file: {path}")
        yield path.relative_to(root).as_posix()


def assign(files, config):
    """A module stem covers both foo.rs and foo/**. No first-match priority."""
    if (not isinstance(config.get("owners"), dict) or not config["owners"]
            or not isinstance(config.get("cross", {}), dict) or set(config) - {"owners", "cross"}):
        raise ValueError("expected [owners.*] and optional [cross] tables")
    groups = {}
    owners = {}
    errors = []
    cross = config.get("cross", {})

    def add(base, name, rules, primary):
        if not re.fullmatch("[a-z0-9-]+", name) or (primary and name in cross):
            raise ValueError(f"invalid or conflicting scope: {name}")
        if not isinstance(rules, list) or not rules or not all(isinstance(r, str) and r for r in rules):
            raise ValueError(f"expected non-empty path list: {name}")
        group = groups.setdefault(name, set())
        for rule in rules:
            prefix = (Path(base) / rule).as_posix()
            matches = {p for p in files if p == prefix or p == prefix + ".rs"
                       or p.startswith(prefix + "/")}
            if not matches:
                errors.append(f"empty rule: {name} -> {prefix}")
            for path in sorted(matches):
                if primary and path in owners:
                    errors.append(f"duplicate: {path} ({owners[path]}, {name})")
                elif primary:
                    owners[path] = name
                elif path in group:
                    errors.append(f"duplicate in {name}: {path}")
            group.update(matches)

    for base, table in config["owners"].items():
        if not isinstance(table, dict) or not table:
            raise ValueError(f"expected scope table for {base}")
        for name, rules in table.items():
            add(base, name, rules, True)
    for name, rules in cross.items():
        add(".", name, rules, False)
    errors.extend(f"unassigned: {path}" for path in sorted(files - owners.keys()))
    if errors:
        raise ValueError("\n".join(errors))
    return groups


def snapshot(path):
    if path.is_symlink():
        kind, data = b"link", os.fsencode(os.readlink(path))
    elif not path.exists():
        return "deleted", 0
    else:
        kind = b"exec" if path.stat().st_mode & 0o100 else b"file"
        data = path.read_bytes()
    lines = 0 if b"\0" in data else len(data.splitlines())
    return hashlib.sha256(kind + b"\0" + data).hexdigest(), lines


def load_checklist(path):
    if path.parent.is_symlink() or path.is_symlink():
        raise ValueError(f"checklist must be local: {path}")
    if not path.exists():
        return {}
    records = {}
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        match = re.fullmatch(r"- \[([ xX])\] ([0-9a-f]{64}|deleted)  (.+)", line)
        if not match or match[3] in records:
            raise ValueError(f"invalid or duplicate checklist entry: {path}:{number}")
        records[match[3]] = (match[2], match[1] != " ")
    return records


def prepare(path, hashes, done):
    # Only explicit checkmarks for identical paths and content survive a refresh.
    path.parent.mkdir(exist_ok=True)
    with NamedTemporaryFile("w", encoding="utf-8", dir=path.parent, delete=False) as tmp:
        for name, digest in hashes.items():
            mark = "x" if name in done else " "
            tmp.write(f"- [{mark}] {digest}  {name}\n")
    os.replace(tmp.name, path)
    print(f"{path}\n검토한 행의 [ ]만 [x]로 바꾸세요. 경로와 해시는 그대로 둡니다.")


def run(root, args):
    config = tomllib.loads((root / "tools/review/scopes.toml").read_text())
    files = set(inventory(root, root))
    if any(p.splitlines() != [p] for p in files):
        raise ValueError("checklist paths cannot contain line breaks")
    groups = assign(files, config)
    cross = config.get("cross", {})
    print(f"{len(files)} paths, {len(groups) - len(cross)} primary scopes, {len(cross)} cross reviews")
    if args.command == "check":
        return 0
    if args.scope and args.scope not in groups:
        raise ValueError(f"unknown scope: {args.scope}")
    if args.scope:
        related = sorted(n for n, paths in groups.items() if n != args.scope
                         and paths & groups[args.scope])
        if related:
            print("Related reviews:", ", ".join(related))
    selected = [args.scope] if args.scope else sorted(groups)
    pending = 0
    for name in selected:
        checklist = root / ".review" / (name + ".md")
        records = load_checklist(checklist)
        snapshots = {p: snapshot(root / p) for p in sorted(groups[name])}
        hashes = {p: digest for p, (digest, _) in snapshots.items()}
        lines = sum(n for _, n in snapshots.values())
        done = {p for p, digest in hashes.items() if records.get(p) == (digest, True)}
        removed = records.keys() - hashes.keys()
        pending += len(hashes) - len(done) + len(removed)
        kind = "cross" if name in cross else "owner"
        print(f"{kind} {name:22} {len(done):3}/{len(hashes):3} reviewed  {lines:6} lines", end="")
        changed = {p for p in records.keys() & hashes.keys() if records[p][0] != hashes[p]}
        print(f"  {len(changed)} changed, {len(removed)} removed" if changed or removed else "")
        if args.command == "prepare":
            prepare(checklist, hashes, done)
        elif args.command == "show" or (args.command == "verify" and args.scope):
            for p, digest in hashes.items():
                status = "ok" if p in done else "changed" if p in changed else "todo"
                if args.command == "show" or status != "ok":
                    print(f"  {status:7} {p}" + (" (deleted)" if digest == "deleted" else ""))
            for p in sorted(removed):
                print(f"  removed {p}")
    if args.command == "verify" and pending:
        print(f"{pending} pending checklist entries", file=sys.stderr)
        return 1
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.set_defaults(scope=None)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check", help="require exactly one primary owner per file")
    commands.add_parser("list", help="show scope sizes and progress")
    commands.add_parser("show", help="list files and status").add_argument("scope")
    commands.add_parser("prepare", help="refresh a local checklist").add_argument("scope")
    commands.add_parser("verify", help="require completed reviews").add_argument("scope", nargs="?")
    args = parser.parse_args()
    try:
        return run(ROOT, args)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
