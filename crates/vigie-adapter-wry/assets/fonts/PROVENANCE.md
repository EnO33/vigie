# Bundled font provenance (story #894, ADR-0015 §2)

- Family: Inter, version 4.1 (SIL Open Font License 1.1, see `Inter-LICENSE.txt`, the zip's `LICENSE.txt` byte for byte).
- Source: `https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip`
- Zip SHA-256: `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`
- Inputs: `extras/ttf/Inter-Regular.ttf`, `extras/ttf/Inter-Bold.ttf`
- Tool: fonttools 4.69.1 (`pyftsubset`), brotli 1.2.1 (WOFF2 flavour), Python 3.13.5
- Reproduce: `tools/font/subset.sh` (by hand; refuses a zip whose SHA-256 differs)
- Options: `--unicodes=<ranges> --name-IDs=0,1,2,3,4,5,6,13,14 --flavor=woff2`
- Date: 2026-12-17

## Ranges

<!-- ranges:start -->
U+0000-007F
U+0080-00FF
U+0100-017F
U+2000-206F
U+20AC
U+2122
U+26A0
<!-- ranges:end -->

U+26A0 (the lost-tab mark in `chrome.html`) goes beyond the research range; see the PR for the decision.

## Outputs

<!-- sha256:start -->
| File | SHA-256 |
|---|---|
| `Inter-Regular.subset.woff2` | `e76844f5dd7e8056d711341868fb2825fc627100cb4c9031880519210dbbb3cc` |
| `Inter-Bold.subset.woff2` | `cdc4619450d534c457e9f8182db16f0c6819c2bb5a570684e36d9d369b577588` |
<!-- sha256:end -->
