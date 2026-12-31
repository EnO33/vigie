# Vigie

AI-assisted browser: **serverless, zero telemetry, BYOK**. Written in Rust.

- **Your data stays on your machine.** No Vigie server, no account, no telemetry, no "phone home".
- **Your AI, your key.** The AI runs with your own API key (Anthropic, OpenAI, Mistral) or a
  local model (Ollama), and only on an explicit action from you.
- **The web is hostile.** Page content is data, never an instruction. Any action proposed by the
  AI requires your confirmation.

Vigie is a code name. The full product vision is in [VISION.md](VISION.md).

## Status

Early development (`0.1.0`), Linux only for now. Milestones M1 (browser shell) and M2 (BYOK AI) are
done, milestone M3 (design) is under way:

| Feature | State |
|---|---|
| Web engine (WebKitGTK through [wry](https://github.com/tauri-apps/wry)) | ✅ done |
| Vertical tab bar | ✅ done |
| URL bar: address or search, nothing sent while typing | ✅ done |
| Local history (SQLite, on your machine only, searchable, erasable for good) | ✅ done |
| AI keys in the OS keychain (never on disk, never shown back) | ✅ done |
| AI providers with streamed answers: Anthropic, OpenAI, Mistral, Ollama | ✅ done |
| AI panel: a conversation with the provider you choose; page content is never sent | ✅ done |
| Design system: one set of tokens, bundled font, contrast checked by tests | ✅ done |
| Themes: system, light, dark, high contrast, sage; accent colour; pages on a card | ✅ done |
| Compact mode (hidden sidebar) and display density | 🚧 in progress ([#1100](https://github.com/EnO33/vigie/issues/1100)) |
| Pinned essentials, motion | ⏳ planned (M3) |
| Chat with the content of your tabs | ⏳ planned (M4) |

The order of the next milestones is in [docs/ROADMAP.md](docs/ROADMAP.md).

## Try it

Vigie uses WebKitGTK on X11. On Windows, use WSL2 with an Ubuntu distribution (WSLg displays
the window on your desktop).

On Debian or Ubuntu:

```bash
sudo apt install -y build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev git curl
curl https://sh.rustup.rs -sSf | sh -s -- -y && . ~/.cargo/env
git clone https://github.com/EnO33/vigie ~/vigie && cd ~/vigie
GDK_BACKEND=x11 cargo run -p vigie-shell -- https://example.org
```

`rust-toolchain.toml` pins the toolchain channel: rustup installs it on the first build.
`GDK_BACKEND=x11` is needed where GTK would otherwise pick Wayland (WSLg, Wayland desktops).

AI keys go to the OS keychain through the Secret Service (GNOME Keyring or another provider).
Without one, Vigie browses normally and the "Clés IA" view says that no keychain is available:
there is no plain-text fallback.

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+A` | Open or close the AI panel |
| `Ctrl+Shift+S` | Compact mode: reveal the sidebar |

### Configuration

Optional, in `$XDG_CONFIG_HOME/vigie/config.toml` (by default `~/.config/vigie/config.toml`):

```toml
[search]
# Search engine used when the URL bar input is not an address.
# Must be https and contain {query}. Without it, nothing is searched.
template = "https://duckduckgo.com/?q={query}"

[history]
# Local history, on by default. false: nothing is recorded.
enabled = true

[ai]
# Provider preselected in the AI panel: anthropic, openai, mistral or ollama.
default_provider = "ollama"

[ai.ollama]
# Each provider has its own table with an optional model; without it, Vigie uses its default.
model = "gemma3:4b"
# Ollama only: http on a loopback address.
endpoint = "http://127.0.0.1:11434"
```

The theme, accent, background, card, compact mode and density are chosen in the "Appearance" view.
Vigie saves them in `appearance.toml`, in the same folder.

## Architecture

Hexagonal architecture, enforced by `cargo xtask arch`:

```
crates/vigie-domain          pure domain types: no I/O, no async, no clock
crates/vigie-app             use cases + ports (traits)
crates/vigie-adapter-wry     web engine and interface view: wry / WebKitGTK
crates/vigie-adapter-config  config.toml reader, appearance.toml storage
crates/vigie-adapter-sqlite  local history storage
crates/vigie-adapter-keyring AI keys in the OS keychain
crates/vigie-adapter-llm     AI providers over HTTP: Anthropic, OpenAI, Mistral, Ollama
crates/vigie-adapter-portal  OS light/dark setting (XDG portal)
crates/vigie-shell           the binary: composition root
xtask/                       architecture gate
```

Strict Rust: no `unwrap`, `expect`, `panic`, `as` casts, `unsafe` or `#[allow]` outside tests;
typed errors everywhere; newtypes for every domain concept. Details in
[docs/engineering/RUST_STRICT.md](docs/engineering/RUST_STRICT.md).

| Document | Content |
|---|---|
| [VISION.md](VISION.md) | Product vision and non-negotiable principles |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Milestones and epics |
| [docs/adr/](docs/adr/) | Architecture decision records |
| [docs/engineering/RUST_STRICT.md](docs/engineering/RUST_STRICT.md) | Strict Rust rules and how they are enforced |
| [docs/engineering/FRESHNESS.md](docs/engineering/FRESHNESS.md) | Keeping dependencies and APIs current |
| [docs/factory/FACTORY.md](docs/factory/FACTORY.md) | How the project is built (see below) |

## How it is built

Vigie is built and maintained by an **autonomous software factory** of AI agents (product owner,
architect, developer, reviewer, security auditor, dependency steward, tech watch). The GitHub
backlog is their only shared memory, and every change must pass objective gates before merging:
format, strict lints, tests, architecture rules, supply chain (`cargo deny`), coverage ≥ 80 %,
mutation testing on the diff, protected-file integrity. When nothing is ready to code, the
product owner triages the backlog (at most every 2 hours): it closes what is done or obsolete, and
makes the most useful issues ready for the developer. A human (the "board") owns the vision,
the rules and the final say. See [docs/factory/FACTORY.md](docs/factory/FACTORY.md).

### Running the factory

1. Create the GitHub repository and push this code. Enable Dependabot.
2. Branch rule on `main`: required status check `factory/gates`, no direct push,
   **bypass allowed for administrators** (this is how you merge your `board` PRs).
   Interaction limit `collaborators_only` on the repository: its maximum duration is 6 months,
   **renew it every 6 months** (next due date: 2027-05-26).
3. A fine-grained GitHub token **from your account**, limited to the repository (contents, issues,
   pull requests, commit statuses). Only your account will appear on GitHub.
4. `claude setup-token` → `CLAUDE_CODE_OAUTH_TOKEN`.
5. `cp .env.example .env` and fill it in (including your GitHub noreply address).
6. Labels: `bash factory/bin/setup-labels.sh` (once, with your own `gh`).
7. `git config core.hooksPath .githooks` in your clone (rejects AI attributions on your side too).
8. `docker compose up -d --build`, then `docker compose logs -f`.

Pause: open an issue with the `factory:halt` label. Resume: close it.
Changing a protected rule: a PR with the `board` label, merged by you.
`factory/orchestrator.sh` is loaded when the container starts: restart the container after
changing it.

### From Zed

Open the project in Zed, then **Shift+Alt+T** (`task: spawn`) and type `Vigie`.
Main tasks: full gates (Docker), tests, strict clippy, start / logs / stop the factory, pause and
resume (`factory:halt`), `/check-versions`. rust-analyzer shows the strict clippy lints directly
(`.zed/settings.json`). Prerequisites: Git for Windows (Git Bash), Docker Desktop, `gh` logged
in, rustup.

On Windows without Visual Studio Build Tools, rust-analyzer needs the GNU toolchain (MinGW linker
included, ~1 GB), enabled for this folder only:

```bash
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal --component clippy,rustfmt,rust-src
rustup override set stable-x86_64-pc-windows-gnu   # in the project folder
```

The override stays on your machine (not in the repository); the factory and the "(Docker)" tasks
use the Linux toolchain of the image. This toolchain cannot build `vigie-shell` (GTK and
WebKitGTK are Linux-only): use WSL2 to run the browser.

### Checking locally

```bash
factory/bin/in-agent-image.sh bash factory/gates.sh --local   # inside the agents' image
```

## License

[MPL-2.0](https://www.mozilla.org/MPL/2.0/) (declared in `Cargo.toml`).

The bundled Inter font (v4.1, Latin subset) is under the [SIL Open Font License 1.1](crates/vigie-adapter-wry/assets/fonts/Inter-LICENSE.txt).
