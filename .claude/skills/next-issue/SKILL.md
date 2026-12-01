---
name: next-issue
description: Lists what the Vigie factory can take next — ready stories in dependency order, blocked ones and why, those reserved for the board — then hands the first one to work-issue. Use for "/next-issue", "what is the next issue", "what is ready".
---

# next-issue

1. Candidates: `gh issue list --state open --label type:story --label status:ready --json number,title,labels,body --limit 100`.
2. Order, **only from the GitHub state** (labels, epics, sub-issues), never from memory:
   1. `prio:p0`, then `p1`, then `p2`;
   2. at equal priority: oldest epics first, their sub-issues in the listed order
      (`gh api repos/{owner}/{repo}/issues/<epic>/sub_issues`).
3. Set aside, and list separately, a candidate that:
   - carries the `board` label, or names a protected file (see `docs/factory/FACTORY.md`);
   - is "Blocked by" (or, in older issues, "Bloquée par") an issue that is still open;
   - already has an open PR (`gh pr list --state open --search "<n> in:body"`);
   - is too big (more than ~300 estimated lines of diff): suggest `plan-epic`.
4. Output: the ready list in order, then the blocked ones (with the blocker), then the set-aside ones (with the reason).
5. Unless only a look was asked for, continue with `work-issue` on the first one.
