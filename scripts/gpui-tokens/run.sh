#!/usr/bin/env bash
# Regenerates the GPUI app's theme tokens from the Svelte app's CSS: builds the
# CSS, resolves every token in headless Chromium, and writes tokens.rs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

(cd "$root" && npx vite build >/dev/null)
cp "$(ls -S "$root"/.svelte-kit/output/client/_app/immutable/assets/0.*.css | head -1)" "$work/app.css"
cp "$here/extract.html" "$work/"
chromium --headless=new --disable-gpu --allow-file-access-from-files \
  --dump-dom "file://$work/extract.html" 2>/dev/null |
  python3 -c '
import html, re, sys
m = re.search(r"<pre id=\"o\">(.*)</pre>", sys.stdin.read(), re.S)
sys.stdout.write(html.unescape(m.group(1)))' >"$work/tokens.json"
python3 "$here/generate.py" "$work/tokens.json" >"$work/tokens.rs"
rustfmt --edition 2024 "$work/tokens.rs"
mv "$work/tokens.rs" "$root/crates/memoire-gpui/src/theme/tokens.rs"
echo "wrote crates/memoire-gpui/src/theme/tokens.rs"
