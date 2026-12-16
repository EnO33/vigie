# Screenshots for interface PRs

`gh` cannot attach images to a PR body. Decision of the PO (epic #856, decision 3): no third-party
host. Screenshots live in this repository on an orphan branch `screenshots`, which is never merged
and never based on `main`. One directory per PR: `pr-<N>/<name>.png`.

## Procedure

1. Start the shell on a **fixture page** under Xvfb, with a throwaway profile
   (the shell reads `XDG_DATA_HOME` and `XDG_CONFIG_HOME`; `VIGIE_DATA_DIR` is not read):
   `export XDG_DATA_HOME="$(mktemp -d)" XDG_CONFIG_HOME="$(mktemp -d)"` then `xvfb-run -a -s "-screen 0 1280x800x24" bash -c '<start vigie-shell; wait for VIGIE_SPIKE_READY; capture>'`.
2. Capture: `tools/screenshots/capture.sh "Vigie" /tmp/home.png`
   (exit 2 without `DISPLAY` or without a matching window). Check: `identify /tmp/home.png`.
3. Open the PR first (the number is needed), then publish:
   `tools/screenshots/publish.sh <pr-number> /tmp/home.png [...]`.
   It prints one Markdown line per file.
4. Paste those lines in the PR body (`gh pr edit <N> --body-file ...`).
5. Check the rendering:
   `gh api repos/EnO33/vigie/pulls/<N> -H 'Accept: application/vnd.github.html+json' --jq .body_html | grep '<img'`.

`publish.sh` clones the `screenshots` branch (or starts an orphan one) in a temporary directory,
so your checkout is untouched; it never force-pushes. Override the target with
`VIGIE_SCREENSHOTS_REMOTE` (remote name or URL) and `VIGIE_SCREENSHOTS_RAW_BASE`.

## Guards (exit 1, nothing pushed)

- A file larger than 2 MiB (own policy; GitHub's hard limit is 100 MiB per file in a repository,
  docs.github.com "About large files on GitHub"; limits of raw.githubusercontent.com and of the image
  proxy: not verified).
- A file that is not a PNG (magic bytes).
- `XDG_DATA_HOME` or `XDG_CONFIG_HOME` unset, relative, or outside a temporary directory (a real
  profile: the app ignores relative values and falls back to `~/.local/share` / `~/.config`).
- A file name with characters outside letters, digits, `.`, `_`, `-`, or two files with the same name.

## Privacy rules

- Fixture pages only. Never real browsing.
- Never the "AI keys" view with a key typed in.
- Never history, never a real profile.
- Look at every PNG before publishing: the branch is public and history is not rewritten.

## Fallback

If the factory's hooks or branch rules refuse the push, open a `type:chore` `area:factory` issue for
the board with the exact refusal message. Meanwhile, describe the screen in words and give the
`capture.sh` command that reproduces it.

## Verification record

See the PR that introduced this file (#859): the `body_html` check is pasted there.
