# Assets

| File | Used by | Source |
| --- | --- | --- |
| `icon.png` | apple-touch-icon | copy of `src-tauri/icons/icon.png` (512 × 512) |
| `icon-256.png` | favicon, nav wordmark | the same icon, downscaled to 256 × 256 |
| `og-image.png` | `og:image` / social cards (1200 × 630) | the Paper page-style screenshot on the window frame colour |
| `shots/*-light.webp`, `shots/*-dark.webp` | home page hero, page-style tabs and tour | real app screenshots, one per theme |
| `pages.css` | privacy, support and changelog pages | hand-written |

The home page shows the `-light` or `-dark` screenshot to match the visitor's theme.

## Retaking the screenshots

The shots are the GPUI app's web build (`crates/web`) in Chrome, with the demo
book in `scripts/shots/library` (*The Salt Atlas* and *Field Notes*), captured
with Playwright at 1440 × 900 at 1.25× (1800 px wide) and written as WebP at
full size and 900 px. `scripts/shots/capture.mjs` seeds the library, its
history and the settings into a fresh browser profile for every shot, so a run
gives the same pictures each time:

```sh
crates/web/build.sh /tmp/shots/site/write
PLAYWRIGHT=/path/to/node_modules/playwright/index.mjs \
  node scripts/shots/capture.mjs /tmp/shots/site        # or: … codex
```

It writes `style-*` (each page style), `inspector`, `palette`, `library`,
`codex` and `history`, light and dark. `grid` and `revise` are the Tauri app's,
kept until the website stops using them. Retake them whenever the app's look
changes.
