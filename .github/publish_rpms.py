"""Publish a verified desktop bundle once, without replacing any release assets."""
import json
import os
from pathlib import Path
import subprocess


def should_publish(tag, rpms, releases):
    # stage-rpms.py checks each filename against name, version, release and arch
    # from the RPM header. Every desktop release contains the complete set.
    duplicate = False
    for release in releases:
        previous = release["tag_name"]
        if release["draft"]:
            if previous == tag:
                raise ValueError(f"{tag} already has an unpublished draft")
            continue
        assets = {a["name"]: a for a in release["assets"]}
        for name in rpms.keys() & assets.keys():
            asset = assets[name]
            if asset["state"] != "uploaded" or not asset.get("digest"):
                raise ValueError(f"cannot verify {name} on {previous}")
            if asset["digest"] != rpms[name]:
                raise ValueError(f"{name} differs from {previous}; use a new RPM Release")

        complete = assets.keys() == rpms.keys() | {"SHA256SUMS"}
        if previous == tag and not complete:
            raise ValueError(f"{tag} already has a different asset set")
        # Check the rest of the history for conflicts even after an exact match.
        if complete:
            duplicate = True
    return not duplicate


def publish(repo, tag, sha):
    # The workflow has verified SHA256SUMS and its file list against the artifact.
    rpms = {}
    for line in Path("SHA256SUMS").read_text().splitlines():
        digest, name = line.split()
        rpms[name] = f"sha256:{digest}"
    pages = json.loads(subprocess.check_output([
        "gh", "api", "--paginate", "--slurp", f"repos/{repo}/releases?per_page=100",
    ]))
    if not pages:
        raise ValueError("missing release history response")
    releases = (release for page in pages for release in page)
    if not should_publish(tag, rpms, releases):
        print("Identical desktop RPMs already published; skipping release.")
        return
    subprocess.run([
        "gh", "release", "create", tag, "--repo", repo, "--verify-tag",
        "--title", f"Neuzot {tag}",
        "--notes", (f"Fedora 45 x86_64 / noarch · unsigned desktop RPMs · {sha}\n\n"
                    f"[개인 비상업용 이용약관](https://github.com/{repo}/blob/{sha}/LICENSE)\n\n"
                    "각 RPM에 포함된 제3자 구성 요소에는 각각의 라이선스가 적용됩니다. "
                    "설치 후 `rpm -q --licensefiles neuzot-drawer`처럼 패키지 이름으로 "
                    "약관과 제3자 고지문 위치를 확인할 수 있습니다."),
        *sorted(rpms), "SHA256SUMS",
    ], check=True)


if __name__ == "__main__":
    publish(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_REF_NAME"], os.environ["GITHUB_SHA"])
