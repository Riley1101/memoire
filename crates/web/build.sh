#!/usr/bin/env bash
# Builds the editor for the web page: memoire_web.js, its .d.ts and
# memoire_web_bg.wasm, into the website's public/write/ (memoire-web beside
# this repo), or into the folder given.
#
#   crates/web/build.sh [out-dir]
#
# Needs the wasm32 target and wasm-bindgen-cli at the version in Cargo.lock:
#   rustup target add wasm32-unknown-unknown
#   cargo install wasm-bindgen-cli --version <that version> --locked
# wasm-opt (binaryen), when installed, makes it smaller still.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
out="${1:-$root/../memoire-web/public/write}"

want="$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/version = |"/, ""); print }' "$root/Cargo.lock")"
have="$(wasm-bindgen --version 2>/dev/null | awk '{ print $2 }')"
if [ "$have" != "$want" ]; then
    echo "wasm-bindgen-cli $want is needed (found: ${have:-none}):" >&2
    echo "  cargo install wasm-bindgen-cli --version $want --locked" >&2
    exit 1
fi

cd "$root"
cargo build --locked -p memoire-web --target wasm32-unknown-unknown --profile web
mkdir -p "$out"
wasm-bindgen --target web --out-dir "$out" \
    target/wasm32-unknown-unknown/web/memoire_web.wasm

if command -v wasm-opt >/dev/null; then
    wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int \
        "$out/memoire_web_bg.wasm" -o "$out/memoire_web_bg.wasm"
fi

wasm="$out/memoire_web_bg.wasm"
echo "$wasm: $(du -h "$wasm" | cut -f1), $(gzip -9c "$wasm" | wc -c | numfmt --to=iec) gzipped"
