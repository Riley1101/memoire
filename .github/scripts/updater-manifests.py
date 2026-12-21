#!/usr/bin/env python3
"""Writes a release's two updater manifests from its signed files.

- latest.json, in the Tauri updater's shape, for installs of the Tauri app
  (0.3.x and earlier). Each install looks for `<os>-<arch>-<bundle>`, then
  `<os>-<arch>`, so every kind of install it was shipped as needs its key: a
  Debian or RPM install sent an AppImage fails to update.
- latest-gpui.json, for the GPUI app's cargo-packager-updater, keyed as
  `updater.rs` asks (`<os>-<arch>-<format>`) and with each entry's format.

Usage: updater-manifests.py <version> <tag> <dir with the .sig files> <repo>
"""

import json
import pathlib
import sys
from datetime import datetime, timezone

version, tag, sig_dir, repo = sys.argv[1:5]
sigs = {p.name.removesuffix(".sig"): p.read_text().strip() for p in pathlib.Path(sig_dir).glob("*.sig")}

# (how the file is named, Tauri's keys, the GPUI app's key and format)
KINDS = [
    (lambda f: f == "memoire_aarch64.app.tar.gz", ["darwin-aarch64", "darwin-aarch64-app"], ("macos-aarch64-app", "app")),
    (lambda f: f == "memoire_x64.app.tar.gz", ["darwin-x86_64", "darwin-x86_64-app"], ("macos-x86_64-app", "app")),
    (lambda f: f.endswith(".AppImage"), ["linux-x86_64", "linux-x86_64-appimage"], ("linux-x86_64-appimage", "appimage")),
    (lambda f: f.endswith(".deb"), ["linux-x86_64-deb"], None),
    (lambda f: f.endswith(".rpm"), ["linux-x86_64-rpm"], None),
    (lambda f: f.endswith(".msi"), ["windows-x86_64", "windows-x86_64-msi"], ("windows-x86_64-wix", "wix")),
    (lambda f: f.endswith("-setup.exe"), ["windows-x86_64-nsis"], ("windows-x86_64-nsis", "nsis")),
]

tauri, gpui = {}, {}
for matches, tauri_keys, gpui_key in KINDS:
    found = [f for f in sigs if matches(f)]
    if len(found) != 1:
        sys.exit(f"expected one signed file for {tauri_keys[-1]}, found {found or 'none'}")
    file = found[0]
    entry = {
        "signature": sigs[file],
        "url": f"https://github.com/{repo}/releases/download/{tag}/{file}",
    }
    for key in tauri_keys:
        tauri[key] = entry
    if gpui_key:
        key, fmt = gpui_key
        gpui[key] = {**entry, "format": fmt}

published = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
for name, platforms in [("latest.json", tauri), ("latest-gpui.json", gpui)]:
    manifest = {"version": version, "notes": "", "pub_date": published, "platforms": platforms}
    pathlib.Path(name).write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"{name}: {', '.join(sorted(platforms))}")
