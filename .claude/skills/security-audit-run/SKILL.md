---
name: security-audit-run
description: Runs a full security audit of Vigie with the security-audit skill (Cloudflare) and opens issues for what it confirms. Use for "/security-audit-run", "full security audit", before a release, and at the end of each epic by the security-auditor agent.
argument-hint: "[quick|standard]"
---

# security-audit-run

Profile: `$ARGUMENTS`, `quick` if empty.

1. Load the `security-audit` skill in **full audit mode** with this profile. Target: this
   repository at the current `main` commit (clean tree; say so if it is not). Companion domains:
   `AI-AND-LLM.md` (prompt injection, page content treated as data, AI actions),
   `DESKTOP-MOBILE-AND-LOCAL-IPC.md` (desktop application, engine ↔ interface IPC, keychain),
   `CLIENT-SIDE.md` (untrusted web content, URL schemes), `MEMORY-SAFETY-AND-BINARY.md`
   (possible engine FFI), `SUPPLY-CHAIN-AND-RELEASE.md` (crates, Docker images, pinned plugins).
2. Output folder outside the repository: `~/security-audit-skill/vigie/run-<N>` (the skill's default).
   Never an audit file in the repository.
3. Scope to give the auditors: a desktop browser in Rust embedding a web engine; the AI runs
   with the user's API key (OS keychain) or a local model; no data leaves without an explicit
   action, and only towards the chosen provider; no Vigie server.
4. Nothing controlled by the target runs outside the sandbox the skill requires. No real API key
   during the audit: findings that need one stay `needs_validation`.
5. At the end, read `REPORT.md`. For each `confirmed` finding: a `type:bug` issue, severity in
   the title, Finding / To do sections, unless it already exists. `needs_validation` findings: a
   single summary issue. A finding exploitable against users: **no public issue**; open a private
   GitHub security advisory (`gh api repos/{owner}/{repo}/security-advisories -X POST ...`) and
   mention it in the weekly report.
6. Report: profile, the report's coverage statement, issues opened.
