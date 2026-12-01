---
name: plan-epic
description: Turns an epic, a roadmap idea or an issue that is too big into Vigie stories ready for an agent, linked as sub-issues, without waiting for human validation. Use for "/plan-epic", "break down this epic", and by the architect agent.
argument-hint: "<#epic, roadmap idea, or #n to break down>"
---

# plan-epic

Input: `$ARGUMENTS`.

1. **Facts first.** If the epic depends on unverified facts (API of a web engine, of an AI
   provider, of a crate), the first story is a research story that establishes them at the source
   and records them in `docs/knowledge/LOG.md`. The stories that depend on it are "Blocked by" it.
2. Specify: skill `mattpocock-skills:to-spec`; model: `mattpocock-skills:domain-modeling`;
   break down: `mattpocock-skills:to-tickets`. Respect the layers (`ecc:hexagonal-architecture`).
3. Structural decision (crate, engine, format) → an ADR in `docs/adr/` (`ecc:architecture-decision-records`),
   versions established by `check-versions`.
4. Create the stories (`type:story`, `area:*`, `prio:*`), each with Given/When/Then criteria,
   expected types and errors, a test plan, "Blocked by #m" links. Link each one to the epic:
   `factory/bin/link-sub-issue.sh <epic> <story>`.
5. `status:ready` label only for stories with no "to verify" fact and no open blocker.
6. No waiting for validation: the factory decides on its own. Trade-offs are written in the epic
   (option chosen, alternatives, reason drawn from `VISION.md`).
7. Report: links to the stories in delivery order.

Write everything in English. Older issues use the French "Bloquée par #m": treat it like "Blocked by #m".
