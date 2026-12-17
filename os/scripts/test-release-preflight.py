#!/usr/bin/env python3
"""Exercise the release-only gate with synthetic files."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("release-preflight.py")


class ReleasePreflightTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.d = Path(tmp.name)
        self.blueprint = self.d / "production.toml"
        self.blueprint.write_text('[[customizations.user]]\nname="review"\n')
        self.source = self.d / "snapshot.tar"
        self.source.write_bytes(b"synthetic source; not an archive")
        self.provenance = self.d / "release.json"
        self.disk = self.d / "disk.qcow2"
        self.disk.write_bytes(b"synthetic asset; not a bootable disk")
        self.manifest = self.d / "manifest.json"
        self.image_digest = "sha256:" + "a" * 64
        self.manifest.write_text(json.dumps({"sources": {"org.osbuild.containers-storage": {
            "items": {self.image_digest: {}},
        }}}))
        self.record = {
            "source_revision": "b" * 40,
            "source_snapshot_sha256": self.sha(self.source),
            "base_ref": "registry.invalid/base@sha256:"+"c"*64,
            "builder_ref": "registry.invalid/osbuild@sha256:"+"d"*64,
            "image_ref": "registry.invalid/neuzot@"+self.image_digest,
            "blueprint_sha256": self.sha(self.blueprint),
            "osbuild_manifest_sha256": self.sha(self.manifest),
            "disk_sha256": self.sha(self.disk),
        }

    @staticmethod
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def invoke(self, phase="inputs", *, serialize=True):
        if serialize:
            self.provenance.write_text(json.dumps(self.record))
        args = [
            sys.executable, str(SCRIPT), phase, "--blueprint", str(self.blueprint),
            "--provenance", str(self.provenance), "--source-snapshot", str(self.source),
        ]
        if phase == "artifacts":
            args.extend(("--osbuild-manifest", str(self.manifest), "--disk", str(self.disk)))
        return subprocess.run(args, capture_output=True, text=True, check=False, timeout=10)

    def rejected(self, result, reason):
        self.assertEqual(result.returncode, 1)
        self.assertIn(reason, result.stderr)
        self.assertNotIn("PASS", result.stdout)

    def test_both_phases_pass_and_do_not_change_inputs(self):
        before = {p.name: self.sha(p) for p in self.d.iterdir()}
        for phase in ("inputs", "artifacts"):
            with self.subTest(phase=phase):
                result = self.invoke(phase)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("not an attestation or boot test", result.stdout)
        self.assertEqual(before, {
            p.name: self.sha(p) for p in self.d.iterdir() if p != self.provenance
        })

    def test_fixture_and_empty_password_field_rejected_without_value(self):
        for value in ("DO-NOT-PRINT-SYNTHETIC", ""):
            with self.subTest(has_value=bool(value)):
                self.blueprint.write_text(f'[[customizations.user]]\npassword="{value}"\n')
                result = self.invoke()
                self.rejected(result, "user password field")
                self.assertNotIn("DO-NOT-PRINT-SYNTHETIC", result.stderr)

    def test_source_snapshot_mismatch(self):
        self.source.write_bytes(b"changed")
        self.rejected(self.invoke(), "source_snapshot_sha256 does not match")

    def test_mutable_builder_is_not_an_exact_reference(self):
        self.record["builder_ref"] = "registry.invalid/osbuild:latest"
        self.rejected(self.invoke(), "invalid builder_ref")

    def test_duplicate_provenance_key_is_ambiguous(self):
        self.provenance.write_text('{"source_revision":"one","source_revision":"two"}')
        self.rejected(self.invoke(serialize=False), "invalid provenance JSON")

    def test_candidate_digest_elsewhere_in_manifest_does_not_count(self):
        self.manifest.write_text(json.dumps({
            "sources": {"synthetic-other-source": {self.image_digest: {}}},
            "copy": self.image_digest,
        }))
        self.record["osbuild_manifest_sha256"] = self.sha(self.manifest)
        self.rejected(self.invoke("artifacts"), "unsupported OSBuild")

    def test_different_container_digest_rejected(self):
        self.manifest.write_text(json.dumps({"sources": {"org.osbuild.containers-storage": {
            "items": {"sha256:" + "1" * 64: {}},
        }}}))
        self.record["osbuild_manifest_sha256"] = self.sha(self.manifest)
        self.rejected(self.invoke("artifacts"), "candidate OCI digest is not")

    def test_disk_and_manifest_hashes_detect_changes(self):
        self.disk.write_bytes(b"changed disk")
        self.rejected(self.invoke("artifacts"), "disk_sha256 does not match")
        self.manifest.write_text(self.manifest.read_text() + "\n")
        self.rejected(self.invoke("artifacts"), "osbuild_manifest_sha256 does not match")

    def test_symlink_is_not_followed(self):
        linked = self.d / "linked"
        linked.symlink_to(self.source)
        self.source = linked
        self.rejected(self.invoke(), "input is not a regular file")


if __name__ == "__main__":
    unittest.main()
