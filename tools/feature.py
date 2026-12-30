"""Look up a Neuzot feature or select a single locked Cargo target (Python 3.11+)."""

import argparse
from pathlib import Path
import shlex
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter
import tomllib


ROOT = Path(__file__).resolve().parents[1]


def manifest(directory):
    with (ROOT / directory / "Cargo.toml").open("rb") as source:
        return tomllib.load(source)


WORKSPACE = manifest(".")["workspace"]
FEATURES = WORKSPACE["metadata"]["neuzot"]


def owner(path, *, required=True):
    # A nested package such as ViewHost or Settings owns its own sources.
    for directory in Path(path).parents:
        if directory.as_posix() in WORKSPACE["members"]:
            return directory
    if required:
        raise SystemExit(f"No workspace member owns {path}")
    return None


def select(name):
    matches = [key for key, item in FEATURES.items()
               if name == key or name in item.get("aliases", [])]
    if len(matches) != 1:
        raise SystemExit(f"Unknown or ambiguous feature {name!r}. Choose from {', '.join(FEATURES)}")
    return FEATURES[matches[0]]


def cargo_args(item):
    args = ["--locked", "-p", item["package"]]
    if item.get("features"):
        args.extend(["--features", ",".join(item["features"])])
    return args


def build_command(item, release):
    target = ["--bin", item["bin"]] if "bin" in item else ["--lib"]
    return ["cargo", "build", *cargo_args(item), *target] + (["--release"] if release else [])


def run(command):
    print(shlex.join(command), flush=True)
    subprocess.run(command, cwd=ROOT, check=True)


def show(item, build):
    print(f"{item['package']}  ({owner(item['entry'])}/Cargo.toml)")
    for key in ("entry", "implementation", "contracts", "ipc", "adapters", "related"):
        if key in item:
            values = item[key] if isinstance(item[key], list) else [item[key]]
            for value in values:
                print(f"  {key:16} {value}")
    print(shlex.join(build))


def imports(item, dep_info):
    # rustc's per-crate Makefile rule lists source inputs, including #[path]
    # and include! files. Cargo's top-level .d also lists transitive crates.
    if dep_info.parent.name != "deps" or dep_info.suffix != ".d":
        raise SystemExit("Pass the production crate's deps/<crate>-<hash>.d, not the final target .d")
    with dep_info.open() as source:
        inputs = shlex.split(source.readline().partition(": ")[2])
    paths = {(ROOT / path).resolve() for path in inputs if path.endswith(".rs")}
    paths = {path.relative_to(ROOT) for path in paths if path.is_relative_to(ROOT)}
    member = owner(item["entry"])
    if not paths.intersection({Path(item["entry"]), member / "src/lib.rs"}):
        raise SystemExit(f"No crate root for {member} in {dep_info}")
    foreign = False
    for path in sorted(paths):
        other = owner(path, required=False)
        if other and other != member:
            print(f"{member} directly includes {path} (owned by {other})")
            foreign = True
    if foreign:
        raise SystemExit("Use the owning crate's public API or IPC instead of source inclusion.")
    print(f"{member}: no other workspace member's Rust sources in {dep_info}")


def impact(item, build):
    # Cargo knows about crates, not individual symbols or IPC peers.
    print("Local target:", shlex.join(build))
    if "bin" in item:
        print("Binary-only edits stop here. Code compiled into a library can reach consumers.")
    print("Potential rebuilds for library or contract edits (workspace defaults):")
    members = {owner(path) for path in item["contracts"] if path.endswith(".rs")}
    for member in sorted(members):
        package = manifest(member)["package"]["name"]
        run(["cargo", "tree", "--locked", "--workspace", "--edges", "normal,build",
             "--invert", package])


def timings(build):
    # Never clean the user's target. Keep the toolchain, registry and wrapper
    # caches intact. The second invocation has identical, unchanged inputs.
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with TemporaryDirectory(dir=target, prefix="timing-") as directory:
        for label in ("empty target", "incremental (unchanged)"):
            start = perf_counter()
            run([*build, "--target-dir", directory])
            print(f"{label}: {perf_counter() - start:.3f} s", flush=True)


def pins():
    # Read gitlinks from committed trees, including nested pins at the selected
    # child commit even when the child's working tree is on another revision.
    def visit(directory, revision):
        entries = subprocess.check_output(["git", "ls-tree", "-rz", revision], cwd=directory)
        for record in entries.split(b"\0"):
            if record.startswith(b"160000 "):
                header, path = record.split(b"\t", 1)
                child = directory / path.decode()
                commit = header.split()[-1].decode()
                print(commit, child.relative_to(ROOT))
                if not (child / ".git").exists():
                    raise SystemExit(f"Uninitialized submodule {child}. Nested pins unavailable.")
                visit(child, commit)

    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    print(head, ".")
    print("Reproduce in a clean checkout of this commit: git submodule update --init --recursive --checkout")
    visit(ROOT, head)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("list", help="list feature names, aliases and packages")
    commands.add_parser("pins", help="list direct and nested gitlinks at HEAD")
    sources = commands.add_parser("imports", help="find direct source inclusion across packages")
    sources.add_argument("feature")
    sources.add_argument("dep_info", type=Path, help="one production rustc deps/<crate>-<hash>.d")
    for action, help_text in (
        ("show", "locate the owner, contracts, adapters and plain Cargo command"),
        ("tree", "resolve production dependencies and report Cargo cycles"),
        ("impact", "show reverse dependencies of the contract packages"),
        ("build", "build one target using the shared workspace cache"),
        ("time", "measure two builds in a fresh temporary target directory"),
    ):
        command = commands.add_parser(action, help=help_text)
        command.add_argument("feature")
        if action != "tree":
            command.add_argument("--release", action="store_true")

    args = parser.parse_args()
    if args.action == "list":
        for key, item in FEATURES.items():
            print(", ".join([key, *item.get("aliases", [])]), "->", item["package"])
        return
    if args.action == "pins":
        return pins()

    item = select(args.feature)
    if args.action == "imports":
        return imports(item, args.dep_info)
    if args.action == "tree":
        return run(["cargo", "tree", *cargo_args(item), "--edges", "normal,build",
                    "--format", "{p} [{f}]"])
    build = build_command(item, args.release)
    if args.action == "show":
        show(item, build)
    elif args.action == "impact":
        impact(item, build)
    elif args.action == "build":
        run(build)
    elif args.action == "time":
        timings(build)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
    except OSError as error:
        sys.exit(str(error))
