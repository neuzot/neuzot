#!/usr/bin/env python3
"""Check explicitly supplied release inputs without building or deploying."""
import argparse
import hashlib
import json
import os
import re
import stat
import sys
import tomllib

DIGEST = re.compile(r"[a-f0-9]{64}")
REVISION = re.compile(r"(?:[a-f0-9]{40}|[a-f0-9]{64})")
OCI_REF = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:/-]*@sha256:[a-f0-9]{64}")
METADATA_LIMIT = 1024 * 1024
CONTAINER_SOURCE = "org.osbuild.containers-storage"


class CheckError(ValueError):
    pass


def open_regular(path):
    # Refuse a leaf symlink, device or pipe before opening it. Check again
    # after open to detect a path replacement.
    before = os.stat(path, follow_symlinks=False)
    if not stat.S_ISREG(before.st_mode):
        raise CheckError("input is not a regular file")
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        after = os.fstat(fd)
        if (not stat.S_ISREG(after.st_mode)
                or (before.st_dev, before.st_ino) != (after.st_dev, after.st_ino)):
            raise CheckError("input changed while opening")
        return os.fdopen(fd, "rb")
    except BaseException:
        os.close(fd)
        raise


def read_metadata(path):
    with open_regular(path) as f:
        data = f.read(METADATA_LIMIT + 1)
    if len(data) > METADATA_LIMIT:
        raise CheckError("metadata exceeds the 1 MiB limit")
    return data


def hash_file(path):
    with open_regular(path) as f:
        start = os.fstat(f.fileno())
        digest = hashlib.file_digest(f, "sha256").hexdigest()
        end = os.fstat(f.fileno())
        if (start.st_size, start.st_mtime_ns, start.st_ctime_ns) != (
            end.st_size, end.st_mtime_ns, end.st_ctime_ns
        ):
            raise CheckError("input changed while reading")
        return digest


def no_duplicates(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise CheckError("duplicate JSON key")
        result[key] = value
    return result


def read_object(data, label):
    try:
        v = json.loads(data, object_pairs_hook=no_duplicates)
    except (ValueError, RecursionError):
        raise CheckError(f"invalid {label} JSON") from None
    if not isinstance(v, dict):
        raise CheckError(f"{label} must be a JSON object")
    return v


def check_blueprint(data):
    try:
        blueprint = tomllib.loads(data.decode("utf-8"))
    except ValueError:
        # A syntax error might otherwise quote a password from the input.
        raise CheckError("invalid release blueprint TOML") from None
    custom = blueprint.get("customizations", {})
    users = custom.get("user", []) if isinstance(custom, dict) else None
    if not isinstance(users, list) or any(not isinstance(u, dict) for u in users):
        raise CheckError("unexpected blueprint user structure")
    if any("password" in user for user in users):
        raise CheckError("release blueprint contains a user password field; omit it")


def require_match(record, key, pattern):
    value = record.get(key)
    if not isinstance(value, str) or not pattern.fullmatch(value):
        raise CheckError(f"missing or invalid {key}")
    return value


def check_hash(record, key, observed):
    if require_match(record, key, DIGEST) != observed:
        raise CheckError(f"{key} does not match the supplied file")


def check_inputs(args):
    blueprint_data = read_metadata(args.blueprint)
    check_blueprint(blueprint_data)
    evidence = read_object(read_metadata(args.provenance), "provenance")
    require_match(evidence, "source_revision", REVISION)
    for key in ("base_ref", "builder_ref", "image_ref"):
        require_match(evidence, key, OCI_REF)
    check_hash(evidence, "blueprint_sha256", hashlib.sha256(blueprint_data).hexdigest())
    check_hash(evidence, "source_snapshot_sha256", hash_file(args.source_snapshot))
    return evidence


def check_artifacts(args, evidence):
    manifest_data = read_metadata(args.osbuild_manifest)
    manifest = read_object(manifest_data, "OSBuild manifest")
    try:
        items = manifest["sources"][CONTAINER_SOURCE]["items"]
    except (KeyError, TypeError):
        raise CheckError("unsupported OSBuild container source structure") from None
    digest = evidence["image_ref"].rsplit("@", 1)[1]
    if not isinstance(items, dict) or digest not in items:
        raise CheckError("candidate OCI digest is not an OSBuild container input")
    check_hash(
        evidence, "osbuild_manifest_sha256", hashlib.sha256(manifest_data).hexdigest()
    )
    check_hash(evidence, "disk_sha256", hash_file(args.disk))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("inputs", "artifacts"))
    parser.add_argument("--blueprint", required=True)
    parser.add_argument("--source-snapshot", required=True)
    parser.add_argument("--provenance", required=True)
    parser.add_argument("--osbuild-manifest")
    parser.add_argument("--disk")
    args = parser.parse_args()
    if args.phase == "artifacts" and not (args.osbuild_manifest and args.disk):
        parser.error("artifacts requires --osbuild-manifest and --disk")
    if args.phase == "inputs" and (args.osbuild_manifest or args.disk):
        parser.error("provide artifact paths only with artifacts")

    try:
        evidence = check_inputs(args)
        if args.phase == "artifacts":
            check_artifacts(args, evidence)
    except CheckError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    except OSError:
        print("FAIL: could not read a required release input", file=sys.stderr)
        return 1
    print(f"PASS: release {args.phase} consistency only; not an attestation or boot test")
    return 0


if __name__ == "__main__":
    sys.exit(main())
