#!/usr/bin/env bash
# Creates (or updates) the state machine's labels. Idempotent.
set -euo pipefail

label() { gh label create "$1" --color "$2" --description "$3" --force >/dev/null; echo "label $1"; }

label type:epic   5319e7 "Product epic (product-owner)"
label type:story  1d76db "Story ready to code (architect)"
label type:bug    d73a4a "Defect"
label type:chore  c5def5 "Maintenance, dependencies, tooling"
label type:report fbca04 "Weekly report to the board"

label status:backlog           ededed "Not ready yet"
label status:ready             0e8a16 "Ready to be picked up"
label status:in-progress       1d76db "In progress"
label status:in-review         5319e7 "PR under review"
label status:changes-requested d93f0b "Back to the developer"
label status:blocked           b60205 "Blocked: architect arbitration"

label review:approved   0e8a16 "Quality review OK"
label security:approved 0e8a16 "Security audit OK"

label prio:p0 b60205 "Critical"
label prio:p1 d93f0b "Important"
label prio:p2 fbca04 "Normal"

label area:domain  bfd4f2 "crates/vigie-domain"
label area:app     bfd4f2 "crates/vigie-app"
label area:adapter bfd4f2 "crates/vigie-adapter-*"
label area:shell   bfd4f2 "crates/vigie-shell"
label area:factory bfd4f2 "Factory tooling (board)"

label factory:halt 000000 "Open issue = the factory pauses"
label board        6f42c1 "Human board PR: ignored by the factory, merged by the board"
