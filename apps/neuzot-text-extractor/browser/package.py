"""Prepare unpacked extensions and host manifests without installing them."""

import argparse
import json
import shutil
from pathlib import Path

here = Path(__file__).resolve().parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("host", type=Path)
parser.add_argument("chromium_id", nargs="?")
parser.add_argument("--output", type=Path, default=here.parents[2] / "target/neuzot-text-extractor")
args = parser.parse_args()
host_path = args.host.resolve(strict=True)
for kind in ["firefox", "chromium"]:
    out = args.output / kind
    out.mkdir(parents=True, exist_ok=True)
    for script in ["content.js", "background.js"]:
        shutil.copy(here / script, out)
    manifest = dict(
        manifest_version=3,
        name="Neuzot Text Extractor",
        version="0.2.0",
        permissions=["nativeMessaging"],
        host_permissions=["https://*/*", "http://*/*"],
        content_scripts=[
            dict(matches=["https://*/*", "http://*/*"], js=["content.js"])
        ],
    )
    host = dict(
        name="org.neuzot.extractor",
        description=manifest["name"],
        type="stdio",
        path=str(host_path),
    )
    if kind == "firefox":
        manifest["background"] = dict(scripts=["background.js"])
        manifest["browser_specific_settings"] = dict(
            gecko=dict(id="extractor@neuzot.local")
        )
        host["allowed_extensions"] = ["extractor@neuzot.local"]
    else:
        manifest["background"] = dict(service_worker="background.js")
        if args.chromium_id:
            host["allowed_origins"] = [f"chrome-extension://{args.chromium_id}/"]
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2))
    if kind == "firefox" or args.chromium_id:
        (out.parent / f"{kind}-host.json").write_text(json.dumps(host, indent=2))
