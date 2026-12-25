#!/usr/bin/env bash
# Builds a signed apt and dnf repository from a release's .deb and .rpm, as a
# static site. Signs with the only secret key in the GnuPG keyring.
#
# Usage: linux-repos.sh <dir with the .deb and .rpm> <out> <the site's address>
# Needs: apt-utils createrepo-c gnupg rpm
set -euo pipefail

files=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
url=${3%/}

key=$(gpg --batch --list-secret-keys --with-colons | awk -F: '$1 == "fpr" { print $10; exit }')
if [ -z "$key" ]; then echo "no secret key to sign with" >&2; exit 1; fi
gpg --batch --armor --export "$key" > "$out/memoire.asc"

mkdir -p "$out/apt/pool/main" "$out/apt/dists/stable/main/binary-amd64"
cp "$files"/*.deb "$out/apt/pool/main/"
cd "$out/apt"
apt-ftparchive packages pool/main > dists/stable/main/binary-amd64/Packages
gzip -9kn dists/stable/main/binary-amd64/Packages
release=$(mktemp)
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=Memoire \
  -o APT::FTPArchive::Release::Label=Memoire \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o APT::FTPArchive::Release::Architectures=amd64 \
  -o APT::FTPArchive::Release::Components=main \
  release dists/stable > "$release"
install -m 644 "$release" dists/stable/Release
gpg --batch --yes -u "$key" --clearsign -o dists/stable/InRelease dists/stable/Release
gpg --batch --yes -u "$key" --armor --detach-sign -o dists/stable/Release.gpg dists/stable/Release

mkdir -p "$out/rpm"
cp "$files"/*.rpm "$out/rpm/"
cd "$out/rpm"
# Debian's rpm looks for "gpg2", which isn't there.
rpmsign --define "_gpg_name $key" --define "__gpg $(command -v gpg)" --addsign ./*.rpm
createrepo_c --quiet .
gpg --batch --yes -u "$key" --armor --detach-sign -o repodata/repomd.xml.asc repodata/repomd.xml

cat > "$out/memoire.sources" <<EOF
Types: deb
URIs: $url/apt
Suites: stable
Components: main
Architectures: amd64
Signed-By: /etc/apt/keyrings/memoire.asc
EOF

cat > "$out/memoire.repo" <<EOF
[memoire]
name=Memoire
baseurl=$url/rpm
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=$url/memoire.asc
EOF
