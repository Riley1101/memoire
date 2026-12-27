# Contributing to Memoire

Thanks for looking. Memoire is a local-first writing app, written in Rust and drawn with
[GPUI](https://www.gpui.rs). It is MIT-licensed, and issues and pull requests are welcome.

The most useful contribution is usually a bug report with the file that caused it.

## Before you start

- **[Rust](https://rustup.rs)**. `rust-toolchain.toml` pins the version.
- **macOS:** Xcode, for the Metal compiler. With only the command line tools, add
  `--features gpui_platform/runtime_shaders` to the `cargo` commands below.
- **Linux:** `cmake`, `libdbus-1-dev`, `libfontconfig-dev`, `libfreetype-dev`,
  `libwayland-dev`, `libx11-xcb-dev`, `libxkbcommon-dev` and `libxkbcommon-x11-dev`.
- **Windows:** the Visual Studio C++ build tools.

## Running it

```sh
cargo run -p memoire-gpui
cargo run -p memoire-gpui -- path/to/writing.md
```

Add `--release` when you are profiling editor responsiveness.

The browser build is made by `crates/web/build.sh`.

### Dropbox app key

Dropbox sync needs an app key, which is baked in at build time:

```sh
DROPBOX_APP_KEY=your_app_key cargo build --release -p memoire-gpui
```

Create the app at [dropbox.com/developers/apps](https://www.dropbox.com/developers/apps)
with the `files.content.read`, `files.content.write` and `account_info.read` scopes, and
register `http://localhost:53682/` as a redirect URI. Login uses PKCE, so there is no
client secret to keep; the refresh token is stored in the OS keyring, or on macOS in
an encrypted file (see `crates/memoire-core/src/secret.rs`).

## Before you open a pull request

```sh
cargo fmt
cargo clippy -p memoire-gpui -p memoire-core -p memoire-ai -p editor-core --all-targets
cargo test -p memoire-gpui -p memoire-core -p memoire-ai -p editor-core
```

## How the code is laid out

```text
crates/
  editor-core/    the document engine: model, commands, history, Markdown
  memoire-core/   the library, version history, codex, search, import, export, sync
  ai/             the companion: prompts, tools, providers, what it costs
  memoire-gpui/   the app: screens, editor view, theme, updater
  web/            the app in a web page (WebAssembly)
vendor/           patched GPUI crates; see vendor/README.md
scripts/          version bump, icon generator, benchmarks, screenshots
```

Two conventions worth knowing before you write anything:

- **Colours come from the theme** (`crates/memoire-gpui/src/theme/`). Do not hardcode colour
  values in a screen: it will look wrong in another flavour or in dark mode.
- **The core has no UI in it.** `editor-core`, `memoire-core` and
  `memoire-ai` don't depend on GPUI.

Icons are generated: add the Lucide name to `scripts/gpui-icons/names.txt` and follow the
usage note in `scripts/gpui-icons/generate.py`.

## Style

rustfmt decides formatting. Write comments that explain *why*, not *what*.

## Commits and pull requests

Commit subjects in this repo are short and imperative — `Add backlink`, `Fix DOCX text boxes`,
`Serialize matrix jobs per platform in release workflow`. Match that. No prefix convention is
enforced.

Work on a branch and open a pull request against `main`; that is how everything here has landed so
far. Keep one pull request to one concern — a feature and a refactor in the same diff take an order
of magnitude longer to review.

In the description, cover what changed and why, and how you verified it by hand.

## Reporting bugs

Open an issue at [github.com/Riley1101/memorie/issues](https://github.com/Riley1101/memorie/issues)
with:

- your OS and app version (the version is in **Settings → Updates**)
- what you expected and what happened instead
- the steps that get there from a fresh launch
- the Markdown file that triggered it, if it is safe to share — for anything involving export,
  import, or a crash on open, that file is the whole bug report

Memoire keeps your writing in plain Markdown on your own disk. Please redact before attaching, and
never paste an access token into an issue.

## Releasing (maintainers)

```sh
node scripts/release.js patch    # or minor, major, or an exact version
```

This bumps the version in `Cargo.toml` and `Cargo.lock` and commits it (`--dry-run`,
`--no-git` and `--push` are available). Push, then run the release workflow by hand:

```sh
gh workflow run release.yml --ref main -f prerelease=true   # a draft prerelease to test
gh workflow run release.yml --ref main                      # the stable release, as a draft
```

It builds and signs every platform and writes the updater manifests. Publish the draft on
GitHub; installed apps only see the update once it's published.

### Package managers

Once the release is published, hand it to Homebrew, apt and dnf:

```sh
gh workflow run packages.yml --ref main
```

It takes the latest published release. The cask and `PKGBUILD` are filled in from
`packaging/`; edit them there, not in the tap or the AUR. Each target needs setting up once,
and is skipped until its secret is set:

- **apt and dnf**: in the repo's settings, set Pages' source to **GitHub Actions**. Make a
  signing key with no passphrase, `gpg --quick-gen-key "Memoire packages" rsa4096 sign never`,
  and save `gpg --armor --export-secret-keys "Memoire packages"` as `PACKAGES_GPG_PRIVATE_KEY`.
  Back it up: if it's replaced, everyone has to add the repository again.
- **Homebrew**: create a public `homebrew-tap` repository with a first commit, add a deploy key
  with write access, and save its private half as `HOMEBREW_TAP_DEPLOY_KEY`.
- **AUR**: add an SSH key to an AUR account and save its private half as `AUR_SSH_PRIVATE_KEY`.
  The first push creates `memoire-bin`. On hold: the AUR had closed new registrations in
  December 2026. Add it to the README once the package is up.

### Update signing

Updates are signed, and the app refuses any update it can't verify. The public key is
`PUBKEY` in `crates/memoire-gpui/src/updater.rs`; the private key and its password are the
repo secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (named
from the 0.3 app). Keep the private key safe: if it's lost or replaced, existing installs
can't receive updates anymore.

## Security

Do not open a public issue for a vulnerability. Report it privately to the maintainer through
GitHub instead — the repo handles GitHub tokens and file paths, and a public report is a working
exploit until it is patched.
