"""Exercise release decisions without credentials or network access."""
import json
import subprocess
import unittest
from unittest.mock import patch

from publish_rpms import publish, should_publish


TAG = "v0.1.0"
RPM = "neuzot-desktop-0.1.0-10.362.git1078b59428ef.fc45.noarch.rpm"
DIGEST = "sha256:" + "a" * 64


def release(tag=TAG, digest=DIGEST):
    return {"tag_name": tag, "draft": False, "assets": [
        {"name": RPM, "state": "uploaded", "digest": digest},
        {"name": "SHA256SUMS", "state": "uploaded", "digest": "sha256:" + "b" * 64},
    ]}


class PublishTests(unittest.TestCase):
    def test_new_package_build_or_version(self):
        for tag, name in [
            ("v0.1.0+rpm.1", RPM.replace("362.git1078b59428ef", "363.git0123456789ab")),
            ("v0.1.1", RPM.replace("0.1.0", "0.1.1")),
            ("v0.2.0", RPM.replace("0.1.0", "0.2.0")),
        ]:
            with self.subTest(tag=tag):
                self.assertTrue(should_publish(tag, {name: DIGEST}, [release()]))

    def test_identical_bundle_skipped_even_on_another_tag(self):
        for tag in (TAG, "v0.1.1"):
            self.assertFalse(should_publish(tag, {RPM: DIGEST}, [release()]))

    def test_collision_on_any_package_blocks_entire_bundle(self):
        for tag in (TAG, "v0.1.1"):
            with self.assertRaisesRegex(ValueError, "differs"):
                should_publish(tag, {RPM: DIGEST, "other.rpm": DIGEST},
                               [release(digest="sha256:" + "c" * 64)])

    def test_missing_digest_is_not_a_match(self):
        with self.assertRaisesRegex(ValueError, "cannot verify"):
            should_publish(TAG, {RPM: DIGEST}, [release(digest=None)])

    def test_never_replace_incomplete_release_or_draft(self):
        for old in (release(), release() | {"draft": True}):
            old["assets"].pop()
            with self.assertRaisesRegex(ValueError, "already has"):
                should_publish(TAG, {RPM: DIGEST}, [old])

    @patch("publish_rpms.Path.read_text", return_value=f"{DIGEST[7:]}  {RPM}\n")
    @patch("publish_rpms.subprocess.check_output")
    @patch("publish_rpms.subprocess.run")
    def test_only_create_after_checking_all_pages(self, create, read, _):
        def run():
            publish("neuzot/neuzot", TAG, "1" * 40)

        read.side_effect = subprocess.CalledProcessError(1, "gh")
        with self.assertRaises(subprocess.CalledProcessError):
            run()
        read.side_effect = None
        read.return_value = json.dumps([[release()], [release("v0.0.1", "sha256:" + "c" * 64)]])
        with self.assertRaisesRegex(ValueError, "differs"):
            run()
        read.return_value = json.dumps([[release()]])
        run()
        create.assert_not_called()
        read.return_value = "[[]]"
        run()
        create.assert_called_once()
        command = create.call_args.args[0]
        self.assertEqual(command[:4], ["gh", "release", "create", TAG])
        self.assertIn("--verify-tag", command)
        self.assertEqual(command[-2:], [RPM, "SHA256SUMS"])


if __name__ == "__main__":
    unittest.main()
