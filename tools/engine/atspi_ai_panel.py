"""AT-SPI view of the AI panel in the real shell (story #721). Needs python3-pyatspi and an accessibility bus.
  atspi_ai_panel.py tree                 prints `CONTROL <role> <name>` for every control of the panel, `MISSING <name>` for each one absent
  atspi_ai_panel.py status               prints `STATUS <text>`: the text of the status line of the panel in the tree (what a reader could fetch)
  atspi_ai_panel.py listen <seconds>     prints LISTENING once registered, then after <seconds> one `EVENTS <where> <type> <n>` line per
                                         kind of event, `BUSY <0|1>` (state `busy` seen on the streaming list item) and `TOTAL <n>`
<where> is `status` (the status line of the panel), `stream` (inside the conversation list), `vanished` (the node was gone before it could be placed), `other` (anything else)."""
import os
import sys
import threading
from collections import Counter

import pyatspi

# (label, accessible role name, accessible name) of the controls of the panel (chrome.html, section #ai, a `landmark` in the tree).
# The conversation list is a `panel` while empty (role observed on WebKitGTK; see the report for its role once it holds turns).
CONTROLS = [
    ("provider", "combo box", "Provider"),
    ("conversation", "panel", "Conversation"),
    ("field", "entry", "Message"),
    ("send", "button", "Send"),
    ("stop", "button", "Stop"),
    ("new", "button", "New conversation"),
    ("keys", "button", "Open AI keys"),
]
EVENTS = ["object:text-changed", "object:property-change", "object:children-changed", "object:state-changed", "object:announcement"]


def application():
    desktop = pyatspi.Registry.getDesktop(0)
    for i in range(desktop.childCount):
        app = desktop.getChildAtIndex(i)
        if app is not None and app.name == "vigie-shell":
            return app
    sys.exit("atspi: no application named vigie-shell on the accessibility bus")


def nodes(root):
    stack = [root]
    while stack:
        node = stack.pop()
        yield node
        for i in range(node.childCount):
            child = node.getChildAtIndex(i)
            if child is not None:
                stack.append(child)


def ancestors(node):
    out = []
    while node is not None and len(out) < 12:
        out.append(node)
        node = node.parent
    return out


def where(chain):
    if any(n.name == "Conversation" for n in chain):  # inclusive: the container itself is the source of its children-changed
        return "stream"
    # inclusive: the text of a live region is a child of the `status bar` node
    if any(n.getRoleName() == "status bar" for n in chain) and any(n.name == "AI" for n in chain):
        return "status"
    return "other"


def tree():
    panel = [n for n in nodes(application()) if n.name == "AI" and n.getRoleName() == "landmark"]
    if not panel:
        sys.exit("atspi: the AI panel is not in the tree (open it first)")
    found = {(n.getRoleName(), n.name) for n in nodes(panel[0])}
    for label, role, name in CONTROLS:
        if (role, name) in found:
            print(f"CONTROL {label} {role} {name}")
        else:
            print(f"MISSING {label} (wanted {role} {name!r})")


def status():
    bars = [b for p in nodes(application()) if p.name == "AI" and p.getRoleName() == "landmark" for b in nodes(p) if b.getRoleName() == "status bar"]
    texts = []
    for node in (n for bar in bars for n in nodes(bar)):
        try:
            texts.append(node.queryText().getText(0, -1))
        except NotImplementedError:  # a node without the Text interface
            texts.append(node.name or "")
    print("STATUS " + "".join(texts).strip())


def listen(seconds):
    counts = Counter()
    busy = [0]

    def on_event(event):
        kind = event.type.major + ":" + event.type.minor
        try:
            chain = ancestors(event.source)  # one walk over D-Bus per event
            place = where(chain)
            is_busy = place == "stream" and any(n.getState().contains(pyatspi.STATE_BUSY) for n in chain)
            detail = (event.source.getRoleName(), event.source.name) if os.environ.get("ATSPI_DEBUG") else None
        except Exception:  # a node that vanished while the walk ran (e.g. the conversation rebuild): its own place, counted once
            counts[("vanished", kind)] += 1
            return
        counts[(place, kind)] += 1
        if is_busy:
            busy[0] = 1
        if detail:
            print("DEBUG", place, event.type, *detail, repr(event.any_data)[:40], file=sys.stderr)

    for kind in EVENTS:
        pyatspi.Registry.registerEventListener(on_event, kind)
    threading.Timer(seconds, pyatspi.Registry.stop).start()
    print("LISTENING", flush=True)
    pyatspi.Registry.start()
    for (place, kind), n in sorted(counts.items()):
        print(f"EVENTS {place} {kind} {n}")
    print(f"BUSY {busy[0]}")
    print(f"TOTAL {sum(counts.values())}")


if __name__ == "__main__":
    if sys.argv[1:2] == ["tree"]:
        tree()
    elif sys.argv[1:2] == ["status"]:
        status()
    elif sys.argv[1:2] == ["listen"] and len(sys.argv) == 3:
        listen(float(sys.argv[2]))
    else:
        sys.exit(__doc__)
