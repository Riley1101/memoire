#!/usr/bin/env python3
"""Fills in the Homebrew cask and the AUR package for a published release.

Reads packaging/homebrew/memoire.rb and packaging/aur/PKGBUILD, and writes
<out>/memoire.rb, and the AUR repository's files under <out>/aur.

Usage: package-manifests.py <version> <dir with the release's files> <out>

The directory holds both .dmg files and the .deb.
"""

import hashlib
import pathlib
import re
import shutil
import sys

version, files, out = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
if not re.fullmatch(r"\d+\.\d+\.\d+", version):
    sys.exit(f"{version} isn't a stable version")

root = pathlib.Path(__file__).resolve().parents[2]


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


values = {
    "VERSION": version,
    "SHA256_DMG_ARM": sha256(files / f"memoire_{version}_aarch64.dmg"),
    "SHA256_DMG_INTEL": sha256(files / f"memoire_{version}_x64.dmg"),
    "SHA256_DEB": sha256(files / f"memoire_{version}_amd64.deb"),
    "SHA256_LICENSE": sha256(root / "LICENSE.md"),
}


def fill(template):
    return re.sub(r"@([A-Z0-9_]+)@", lambda m: values[m[1]], (root / template).read_text())


def srcinfo(pkgbuild):
    """What `makepkg --printsrcinfo` prints; the AUR refuses a push without it."""

    def field(name):
        raw = re.search(rf"^{name}=(\(.*?\)|.*?)$", pkgbuild, re.M | re.S)[1]
        raw = raw.replace("${pkgver}", version)
        if raw.startswith("("):
            return [a or b for a, b in re.findall(r"'([^']*)'|\"([^\"]*)\"", raw)]
        return [raw.strip("'\"")]

    order = ["pkgdesc", "pkgver", "pkgrel", "url", "arch", "license", "depends",
             "provides", "conflicts", "noextract", "options", "source", "sha256sums"]
    lines = [f"pkgbase = {field('pkgname')[0]}"]
    lines += [f"\t{name} = {value}" for name in order for value in field(name)]
    return "\n".join([*lines, "", f"pkgname = {field('pkgname')[0]}"]) + "\n"


aur = out / "aur"
aur.mkdir(parents=True, exist_ok=True)
pkgbuild = fill("packaging/aur/PKGBUILD")
(out / "memoire.rb").write_text(fill("packaging/homebrew/memoire.rb"))
(aur / "PKGBUILD").write_text(pkgbuild)
(aur / ".SRCINFO").write_text(srcinfo(pkgbuild))
shutil.copy(root / "LICENSE.md", aur)
