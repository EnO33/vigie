# Image for the factory agents: up-to-date Rust toolchain, gate tools, Node (plugin hooks),
# Claude Code, gh, pinned plugins/skills (factory/plugins.lock).
# The `node:26` (LTS) and `rust:1` (stable) tags are tracked by Dependabot (docker ecosystem).
# Debian trixie (glibc 2.41): the prebuilt cargo-mutants 27 binaries require glibc >= 2.39.
FROM node:26-trixie-slim AS node

FROM rust:1-trixie

COPY --from=node /usr/local/bin/node /usr/local/bin/node

# gh 2.105.0 (2026-11-18); 2.106.0 of 2026-11-25: adoptable from 2026-12-02.
# GitHub's apt repository only keeps the latest version: the release .deb, SHA-256 read from
# the asset's `digest` and cross-checked with gh_2.105.0_checksums.txt. Verified on 2026-11-26.
ARG GH_VERSION=2.105.0
ARG GH_DEB_SHA256=1dac939af3e84fb3861927c984b357531341be9403b889e4aa86e8822145a09d
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git jq \
 && curl -fsSLo /tmp/gh.deb \
      "https://github.com/cli/cli/releases/download/v${GH_VERSION}/gh_${GH_VERSION}_linux_amd64.deb" \
 && echo "${GH_DEB_SHA256}  /tmp/gh.deb" | sha256sum -c - \
 && apt-get install -y --no-install-recommends /tmp/gh.deb \
 && rm -rf /tmp/gh.deb /var/lib/apt/lists/* \
 && gh --version | grep -q "gh version ${GH_VERSION} "

# Web engines and measurement (epic #11, issue #13; then the Vigie shell). trixie versions read
# with apt-cache policy on 2026-11-27:
#   libwebkit2gtk-4.1-dev 2.54.3-1~deb13u1, libgtk-3-dev 3.24.49-3: wry (WebKitGTK, GTK 3)
#   libnss3 2:3.110-1+deb13u5, libasound2t64 1.2.14-1+deb13u1: the only libcef.so dependencies
#     (CEF 156.0.31) still missing, according to ldd; libraries opened with dlopen at run time
#     are not covered by this check
#   xvfb 2:21.1.16-1.3+deb13u4, xauth 1:1.1.2-1.1: virtual display (xvfb-run)
#   strace 6.13+ds-1: network measurement for tools/spike-moteur/measure.sh, no added capability
#   gnome-keyring 48.0-1, libsecret-tools 0.21.7-1: a Secret Service (gnome-keyring-daemon) and
#     secret-tool, for the keychain measurements of epic #199 (#202, ADR-0009). Read with
#     apt-cache policy on 2026-12-01 (Debian 13.8).
#   openbox 3.6.1-12+b2: a window manager under Xvfb, for the keyboard-focus regression test of
#     #247 (ADR-0011): without a WM, focus follows the pointer and the bug does not show. Pulls
#     ~20 packages (imlib2, ghostscript libraries). Read with apt-cache policy on 2026-12-02;
#     `xvfb-run -a sh -c 'openbox & sleep 1; kill -0 $!'` exits 0 (#257).
#   at-spi2-core 2.56.2-1+deb13u2, python3-pyatspi 2.46.1-1: an AT-SPI client, to read what
#     WebKitGTK exposes to assistive technology (epic #704, #720). Pulls libatk-adaptor,
#     python3-gi and the girepository libraries. Read with apt-cache policy on 2026-12-15
#     (Debian 13.8); under `xvfb-run -a dbus-run-session`, the session bus activates
#     org.a11y.Bus by itself and pyatspi lists a GTK window and its label.
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev libgtk-3-dev libnss3 libasound2t64 xvfb xauth strace \
      gnome-keyring libsecret-tools openbox at-spi2-core python3-pyatspi \
 && rm -rf /var/lib/apt/lists/*

# Toolchain aligned with rust-toolchain.toml (channel = "stable")
RUN rustup toolchain install stable --profile minimal --component clippy,rustfmt,llvm-tools-preview \
 && rustup default stable

# Gate tools, as prebuilt binaries, pinned versions (skill check-versions:
# latest stable published >= 7 days ago). Verified on 2026-11-26:
#   cargo-binstall 1.27.0 (2026-11-11)   1.28.0 of 2026-11-21: too recent
#   cargo-deny     0.22.0 (2026-11-19)   0.22.1 of 2026-11-24: adoptable from 2026-12-01
#   cargo-llvm-cov 0.9.1  (2026-09-06)   0.9.2 of 2026-11-20: adoptable from 2026-11-27
#   cargo-mutants  27.1.0 (2026-06-02)
ARG BINSTALL_VERSION=1.27.0
RUN curl -L --proto '=https' --tlsv1.2 -sSf \
      "https://raw.githubusercontent.com/cargo-bins/cargo-binstall/v${BINSTALL_VERSION}/install-from-binstall-release.sh" \
    | BINSTALL_VERSION="${BINSTALL_VERSION}" bash \
 && cargo binstall -y --locked cargo-deny@0.22.0 cargo-llvm-cov@0.9.1 cargo-mutants@27.1.0 \
 && cargo binstall -V && cargo deny --version && cargo llvm-cov --version && cargo mutants --version

# Non-root user: Claude Code refuses the no-permissions mode as root
# The mount points of the named volumes (docker-compose.yml) exist in the image, owned by
# `factory`: Docker copies these rights on first mount, otherwise the volume belongs to root.
RUN useradd -m -u 1000 factory \
 && mkdir -p /usr/local/cargo/registry /workspace/target \
 && chown -R factory:factory /usr/local/cargo /usr/local/rustup /workspace
USER factory
ENV PATH="/home/factory/.local/bin:${PATH}" \
    FACTORY_AGENT=1

# Claude Code 2.1.326 = official "stable" channel (2026-11-16); "latest" 2.1.332 of 2026-11-24.
# Verified on 2026-11-26 (downloads.claude.ai/claude-code-releases/{stable,latest} + npm dates).
ARG CLAUDE_CODE_VERSION=2.1.326
RUN curl -fsSL https://claude.ai/install.sh | bash -s "${CLAUDE_CODE_VERSION}" \
 && claude --version | grep -q "^${CLAUDE_CODE_VERSION} "

# Plugins and skills, at the exact SHA of factory/plugins.lock
COPY --chown=factory:factory factory/plugins.lock factory/bin/install-plugins.sh /tmp/plugins/
RUN bash /tmp/plugins/install-plugins.sh /tmp/plugins/plugins.lock

WORKDIR /workspace
COPY --chown=factory:factory docker/entrypoint.sh /usr/local/bin/factory-entrypoint
ENTRYPOINT ["factory-entrypoint"]
