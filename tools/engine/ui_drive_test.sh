#!/usr/bin/env bash
# Test of ui_drive.py and xtest_input.py: window lookup retry, keycode restore, text validation before typing.
# One Xvfb for the cases: the test re-runs itself under xvfb-run (24-bit screen: the drivers read BGRX).
set -uo pipefail
# Light column of one tab on 800x600: address field, active row, "New tab".
one_tab_column="[*range(9, 38), *range(63, 91), *range(100, 122)]"
# stubs shared by the appearance-walk and cue-shots models: no sleeping, no X server, a fixed window
model_setup='u.time.sleep = lambda s: None
u.time.monotonic = iter(range(0, 10**9)).__next__  # polls run out at once
u.window_geometry = lambda: (0, 0, 800, 600)
u.mark_driven = lambda: None
u.expect_line = lambda *a, **k: None  # the interface-shown line: covered by wait-drawn
u.shot = lambda path, w, h: open(path, "wb").close()'
self=$(readlink -f "$0"); cd "$(dirname "$0")"; here=$PWD
fail() { echo "FAIL: $*" >&2; exit 1; }

# Mapping of the spare keycode 255 and keys held down, read from the server through ui_drive's own bindings.
mapping() {
  python3 -I -B - <<PY
import sys
sys.path.insert(0, "$here")
import ui_drive as u
import ctypes
n = ctypes.c_int()
print(list(u.x11.XGetKeyboardMapping(u.display, 255, 1, ctypes.byref(n))[: n.value]))
PY
}

# Prints the keycodes held down on the server (empty when none).
held() {
  python3 -I -B - <<PY
import sys
sys.path.insert(0, "$here")
import ui_drive as u
import ctypes
u.x11.XQueryKeymap.argtypes = [ctypes.c_void_p, ctypes.c_char * 32]
bits = (ctypes.c_char * 32)()
u.x11.XQueryKeymap(u.display, bits)
print([c for c in range(256) if bits.raw[c // 8] >> (c % 8) & 1])
PY
}

tmp=
cases() {
  local out rc before after pid
  tmp=$(mktemp -d) || fail "mktemp failed"; trap 'rm -rf "$tmp"' EXIT
  cp ui_drive.py xlib.py "$tmp/"
  # Fake window_tree.py: fails for the first two calls, then reports a window at (0, 0).
  cat >"$tmp/window_tree.py" <<PY
import os, sys
path = "$tmp/calls"
n = int(open(path).read()) if os.path.exists(path) else 0
open(path, "w").write(str(n + 1))
if n < 2:
    sys.exit(1)
print("1 0 0 800 600 vigie")
PY
  python3 -I "$tmp/ui_drive.py" shot "$tmp/out.png" || fail "window_geometry should retry past failing window_tree.py"
  [ "$(cat "$tmp/calls")" -ge 3 ] || fail "window_tree.py was not retried"
  [ -s "$tmp/out.png" ] || fail "no screenshot"

  # Keycode 255 restored after typing, and capitals refused.
  before=$(mapping)
  python3 -I "$tmp/ui_drive.py" keys-set 0 abc || fail "keys-set failed"
  after=$(mapping)
  [ "$before" = "$after" ] || fail "keycode 255 not restored: $before -> $after"
  out=$(python3 -I "$tmp/ui_drive.py" keys-set 0 aBc 2>&1); rc=$?
  [ "$rc" -ne 0 ] && case $out in *"capital"*) ;; *) false ;; esac || fail "capital not refused (rc=$rc): $out"
  [ "$(mapping)" = "$before" ] || fail "keycode 255 changed by a refused text"

  # SIGTERM (how measure.sh stops a driver) restores keycode 255 too.
  # the bare root is black: an unpainted window is no longer read as high-contrast, so the theme is stubbed
  python3 -I -c 'import sys; sys.path.insert(0, sys.argv[1]); import ui_drive as u; u.observed_theme = lambda h: "dark"; sys.argv = ["ui_drive.py", "keys-cycle", "30"]; u.main()' "$tmp" & pid=$!
  for _ in $(seq 100); do [ "$(mapping)" != "$before" ] && break; sleep 0.1; done
  [ "$(mapping)" != "$before" ] || { kill "$pid"; fail "driver never remapped keycode 255"; }
  kill -TERM "$pid"; wait "$pid"
  [ "$(mapping)" = "$before" ] || fail "keycode 255 not restored after SIGTERM"
  [ "$(held)" = "[]" ] || fail "key left pressed after SIGTERM: $(held)"

  # Window never found: exits with a message after its deadline (VIGIE_WINDOW_WAIT_S, 0 here: no 10 s wait).
  printf 'import sys\nsys.exit(1)\n' >"$tmp/window_tree.py"
  out=$(VIGIE_WINDOW_WAIT_S=0 python3 -I "$tmp/ui_drive.py" shot "$tmp/x.png" 2>&1); rc=$?
  [ "$rc" -ne 0 ] && case $out in *"window not found"*) ;; *) false ;; esac || fail "expected 'window not found' (rc=$rc): $out"

  # layout: a window at (0, 0) on a bare root reaches layout, which fails naming the first condition on stderr.
  printf 'print("1 0 0 800 600 vigie")\n' >"$tmp/window_tree.py"
  out=$(python3 -I "$tmp/ui_drive.py" layout 800 600 2>&1); rc=$?
  [ "$rc" -ne 0 ] && case $out in *"layout: bar color"*) ;; *) false ;; esac || fail "expected 'layout: bar color' (rc=$rc): $out"
  # marker colour has one source; each condition is named.
  [ "$(python3 -I "$here/ui_drive.py" marker-color)" = "#0000ff" ] || fail "marker-color output"
  [ "$(python3 -I "$here/ui_drive.py" sidebar-colour dark)" = "#1b1c1f" ] || fail "sidebar-colour output"
  python3 -I -B - <<PY || fail "layout conditions are not named"
import sys
sys.path.insert(0, "$here")
import ui_drive as u
colors = {"bar": u.BAR_COLOR, "body": 0xFFFFFF, "marker": u.MARKER_COLOR}
def setup(bar=colors["bar"], row=1, body=colors["body"], marker=colors["marker"]):
    def pixel(x, y):
        if (x, y) == (797, 597): return marker
        return bar if x < u.CHROME_WIDTH else body
    u.pixel = pixel
    u.active_row = lambda h: (row, row)
for kwargs, want in (({}, None), ({"bar": 0}, "bar color"), ({"row": None}, "active row"),
                     ({"body": 0}, "page body"), ({"marker": 0}, "marker")):
    setup(**kwargs)
    assert u.layout_failure(800, 600) == want, (kwargs, u.layout_failure(800, 600))
PY

  # ui_drive.py: window-relative coordinates, XImage freed, one read per active_row, sleep in wait_pixel.
  python3 -I -B - <<PY || fail "ui_drive.py coordinates / image / sleep checks"
import sys
sys.path.insert(0, "$here")
import ui_drive as u
u.expect_line = lambda *a, **k: None  # the interface-shown line: covered by wait-drawn
u.ORIGIN = (100, 50)
reads, moves, frees, sleeps = [], [], [], []
real_get, real_free = u.x11.XGetImage, u.x11.XDestroyImage
u.x11.XGetImage = lambda *a: (reads.append(a[2:4]), real_get(*a))[1]
u.x11.XDestroyImage = lambda i: (frees.append(i), real_free(i))[1]
u.xtst.XTestFakeMotionEvent = lambda d, s, x, y, t: moves.append((x, y))
u.pixel(5, 7)
assert len(frees) == 1, frees
assert reads == [(105, 57)], reads
u.click(1, 2)
assert moves == [(101, 52)], moves
reads.clear(); frees.clear()
u.active_row(600)
assert len(reads) == 1 and len(frees) == 1, (reads, frees)
# measured on 800x600, AI panel open or closed: address field, active row, "New tab", button row
measured = [*range(9, 38), *range(63, 91), *range(100, 122), *range(128, 133), *range(144, 150)]
column = $one_tab_column
assert u.first_run(measured) == (63, 90), u.first_run(measured)
assert u.first_run([]) is None and u.first_run(list(range(9, 38))) is None
# no active row drawn: "New tab" (22 px) must not be taken for it
assert u.first_run([*range(9, 38), *range(100, 122)]) is None
# a stray white run above the field is not the field; a field not white yet leaves one run only
assert u.first_run([*range(2, 5), *range(9, 38), *range(63, 91), *range(100, 122)]) == (63, 90)
assert u.first_run([*range(63, 91), *range(100, 122)]) is None
# active_row takes the first run of the column it reads, not the middle of the whole set
u.white_ys = lambda h: measured
assert u.active_row(600) == (76, 90), u.active_row(600)
u.white_ys = lambda h: None
assert u.active_row(600) == (None, None)
def refused(call, text):
    try:
        call()
    except SystemExit as e:
        assert text in str(e.code), e.code
    else:
        raise AssertionError("accepted: " + text)
u.STABLE_READ_TIMEOUT = 0.1
def ai_y(ys, caller="ai-open", light=False):
    u.white_ys = lambda h: ys
    u.observed_theme = lambda h: "light" if light else "dark"
    return u.ai_button_y(600, caller)
# ai-open y: one tab -> 139; two tabs (inactive row between the active one and "New tab") -> refused
assert ai_y(measured) == 139
# non-Light palettes: the fixed y, any-theme and cue-shots have one tab
assert ai_y([]) == 139
assert ai_y([8, 38, 99, 122]) == 139  # high-contrast: 1 px borders
assert ai_y([*range(9, 38), *range(100, 122)]) == 139  # Sage: #fff field and button, row not #fff
# Light with unpainted rows: refused, not the fixed y
refused(lambda: ai_y([*range(9, 38), *range(100, 122)], "cue-shots", light=True), "cue-shots: Light theme")
refused(lambda: ai_y([], light=True), "Light theme")
# unknown theme: refused, not the fixed y
u.white_ys = lambda h: []
u.observed_theme = lambda h: None
refused(lambda: u.ai_button_y(600), "theme is not readable")
# stray white pixel between the field and an active row with a row above it: refused
refused(lambda: ai_y([*range(9, 38), 97, *range(100, 128), *range(137, 159)]), "does not show exactly one tab")
# frame partial for several polls (no "New tab" yet), then complete: retried, not refused
u.STABLE_READ_TIMEOUT = 2.0
partial = [*range(9, 38), *range(63, 91)]
frames = iter([partial] * 6)
u.white_ys = lambda h: next(frames, column)
u.observed_theme = lambda h: "light"
assert u.ai_button_y(600) == 139
u.STABLE_READ_TIMEOUT = 0.1
# stray white run above the field: still one tab
assert ai_y([*range(2, 5), *column]) == 139
two = [*range(9, 38), *range(63, 91), *range(140, 162)]
for bad in (two, [*range(9, 38), *range(95, 123), *range(133, 155)], [*range(9, 38), *range(63, 91)]):  # last: "New tab" missing (not below)
    refused(lambda: ai_y(bad, "cue-shots"), "cue-shots: the tab list does not show exactly one tab")
# keys-open follows the row bottom: two tabs are refused, not clicked at the fixed y
u.observed_theme = lambda h: "light"
u.white_ys = lambda h: column
assert u.keys_open_xy(600) == (125, 140) and u.ai_button_y(600) == 139
u.white_ys = lambda h: two
refused(lambda: u.keys_open_xy(600), "keys-open: the tab list does not show exactly one tab")
refused(lambda: u.ai_button_y(600, "cue-shots"), "cue-shots: the tab list")
# stable read: "New tab" painted between two reads -> the second pair agrees, one tab accepted
reads = iter([[*range(9, 38), *range(63, 91)], column, column])
u.white_ys = lambda h: next(reads)
assert u.ai_button_y(600) == 139
u.white_ys = lambda h: None
refused(lambda: u.ai_button_y(600, "cue-shots"), "cue-shots: the tab list column could not be read")
changing = iter(range(1000))
u.white_ys = lambda h: [next(changing)]
u.STABLE_READ_TIMEOUT = 0.1
refused(lambda: u.ai_button_y(600), "kept changing")
u.time.sleep = sleeps.append
u.pixel = lambda *a: -1
assert not u.wait_pixel(0, 0, 1, timeout=0.05)
assert sleeps, "wait_pixel busy-waits"
# VIGIE_ORIGIN: two integers or exit 2 with a usage line
assert u.parse_origin(None) is None and u.parse_origin("12 40") == (12, 40)
for bad in ("12", "12,40", "a b", "1 2 3"):
    try:
        u.parse_origin(bad)
    except SystemExit as e:
        assert e.code == 2, e.code
    else:
        raise AssertionError("accepted " + bad)
# client size under VIGIE_ORIGIN: the frame (y 100, 808x626) has borders on every side; the client is read from X, not derived from the frame
import os, subprocess, types
assert u.client_size((0, 100, 800, 620), None) == (800, 620)
real_run = subprocess.run
asked = []
def fake_run(cmd, **kw):
    asked.append(cmd[-2:])
    return types.SimpleNamespace(stdout="800 600\n", stderr="")
subprocess.run = fake_run
assert u.client_size((0, 100, 808, 626), (4, 120)) == (800, 600) and asked[0][1] == "size", asked
seen = {}
u.window_geometry = lambda: (0, 100, 808, 626)
u.active_row = lambda h: seen.setdefault("height", h) and (0, 0)
sys.argv = ["ui_drive.py", "probe"]
os.environ["VIGIE_ORIGIN"] = "4 120"
u.main()
assert seen["height"] == 600 and u.ORIGIN == (4, 120), seen  # main() wires the client height
subprocess.run = lambda *a, **k: types.SimpleNamespace(stdout="", stderr="no window")
refused(lambda: u.client_size((0, 100, 808, 626), (4, 120)), "client size not readable")
subprocess.run = real_run
del os.environ["VIGIE_ORIGIN"]
PY

  # AI panel actions: each one clicks its own control (window-relative) and types only in the message field.
  python3 -I -B - <<PY || fail "ai panel actions"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
log = []
u.window_geometry = lambda: (0, 0, 800, 600)
u.click = lambda x, y: log.append(("click", x, y))
u.key = lambda keysym: log.append(("key", keysym))
u.type_text = lambda text: log.append(("type", text))
u.time.sleep = lambda s: None
u.wait_row = lambda h, p, timeout=5.0, failure="": (0, 0)
u.white_ys = lambda h: $one_tab_column
u.observed_theme = lambda h: "light"
u.expect_state = lambda name, timeout=5.0: log.append(("state", name))
u.expect_line = lambda token, timeout=5.0, since=0, prefix="ai command received: ": log.append(("line", token if prefix.startswith("ai command") else prefix + token))
u.log_size = lambda: 0
def run(*argv):
    log.clear()
    sys.argv = ["ui_drive.py", *argv]
    u.main()
    return list(log)
assert u.AI_OPEN_X == 261 and not hasattr(u, "CUE_AI_OPEN"), u.AI_OPEN_X  # one AI button constant, measured
assert run("ai-open") == [
    ("click", u.AI_OPEN_X, 139), ("line", "open"), ("line", "ai panel shown"), ("state", u.PANEL_DRAWN),
], log
assert run("ai-send") == [("state", u.FIELD_FILLED), ("click", *u.AI_SEND), ("line", "send")], log
assert run("ai-type", "hello") == [("click", *u.AI_PROMPT), ("type", "hello"), ("state", u.FIELD_FILLED)], log
assert run("ai-key", "enter") == [("key", 0xFF0D)], log  # keyboard path: no click, focus stays where the panel put it
assert run("ai-key", "escape") == [("key", 0xFF1B)], log
assert run("ai-key", "tab") == [("key", 0xFF09)], log
assert run("ai-key", "enter2") == [("key", 0xFF0D), ("key", 0xFF0D)], log  # a double press: two full key presses
assert run("ai-wait-panel") == [("state", u.PANEL_DRAWN)], log  # no click: the panel opened by a key or a replay
assert run("ai-select", "2") == [("click", *u.AI_SELECT), ("key", 0xFF54), ("key", 0xFF54), ("key", 0xFF0D), ("line", "select OpenAi")], log
for bad in ("0", "5", "x", "\u00b2", "\u0663"):  # superscript two and Arabic-Indic three: str.isdigit() accepts them, int() refuses
    try:
        run("ai-select", bad)
    except SystemExit as e:
        assert "N must be 1..4" in str(e.code), e.code
        assert not log, log  # refused before the first click
    else:
        raise AssertionError("ai-select " + bad + " accepted")
PY

  # ai-chord, ai-key shift-tab|enter-repeat, ai-keys-text exit codes 0 (field filled) and 3 (stays empty).
  python3 -I -B - <<PY || fail "ai-chord / ai-key / ai-keys-text"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.time.sleep = lambda s: None
u.window_geometry = lambda: (0, 0, 800, 600)
u.mark_driven = lambda: None
log = []
u.xtst.XTestFakeKeyEvent = lambda d, code, down, t: log.append((code, down))
u.xtst.XTestFakeMotionEvent = lambda *a: None
u.x11.XFlush = lambda d: None
u.key = lambda keysym: log.append(("key", keysym))
u.type_text = lambda text: log.append(("type", text))
u.repeat_key = lambda keysym, s: log.append(("repeat", keysym, s))
def run(*argv):
    log.clear()
    sys.argv = ["ui_drive.py", *argv]
    u.main()
    return list(log)
chord = run("ai-chord")
assert chord == [(u.CONTROL, 1), (u.SHIFT, 1), ("key", ord("a")), (u.SHIFT, 0), (u.CONTROL, 0)], chord  # Ctrl+Shift+A, all released
assert run("ai-key", "shift-tab") == [(u.SHIFT, 1), ("key", 0xFF09), (u.SHIFT, 0)], log
released = []
u.xlib.xtst.XTestFakeKeyEvent = lambda d, code, down, t: released.append((code, down))
u.xlib.release_keys(u.display)  # the atexit handler lets go of Shift too
assert (u.SHIFT, 0) in released and (u.CONTROL, 0) in released, released
assert run("ai-key", "enter-repeat") == [("repeat", 0xFF0D, 1.0)], log
for name, keysym in (("up", 0xFF52), ("down", 0xFF54), ("left", 0xFF51), ("right", 0xFF53)):
    assert run("ai-key", name) == [("key", keysym)], log
try:
    run("ai-key", "bogus")
except SystemExit as e:
    assert "unknown key" in str(e.code) and "\n" not in str(e.code), e.code  # one line, no traceback
    assert not log, log
else:
    raise AssertionError("ai-key bogus accepted")
def exit_code(filled):
    u.AI_STATES[u.FIELD_FILLED] = lambda: filled
    try:
        run("ai-keys-text", "hello")
    except SystemExit as e:
        return e.code
    raise AssertionError("ai-keys-text returned instead of exiting")
assert exit_code(True) == 0 and ("type", "hello") in log
u.time.monotonic = iter(range(0, 1000)).__next__  # the 2 s poll runs out at once
assert exit_code(False) == 3
def sigterm(*a, **k):
    raise SystemExit(143)
u.wait_state = sigterm
assert exit_code(True) == 143  # SIGTERM (xlib handler: sys.exit(143)) is not the K3 answer
PY

  # appearance-walk: bounded Tab search, refusals, and a walk over a model of the section (focus ring drawn on the focused control).
  python3 -I -B - <<PY || fail "appearance-walk"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
$model_setup
u.wait_row = lambda h, p, timeout=5.0, failure="": (0, 0)
u.white_ys = lambda h: $one_tab_column
u.observed_theme = lambda h: "light"
def walk(*argv):
    sys.argv = ["ui_drive.py", "appearance-walk", *argv]
    u.main()
import tempfile, io, contextlib
out = tempfile.mkdtemp()
try:
    walk(out, "purple")
except SystemExit as e:
    assert "THEME must be one of" in str(e.code), e.code
else:
    raise AssertionError("unknown theme accepted")
# Nothing ever shows a ring: the Tab search stops at its bound (no hang) and exits non-zero naming the opener.
presses = []
u.key = lambda keysym: presses.append(keysym)
u.colours_in = lambda rect: {0xF6F5F4}
try:
    walk(out, "dark")
except SystemExit as e:
    assert "#appearance-open not reached within 12 Tab presses" in str(e.code), e.code
    assert presses == [0xFF09] * 12, presses
else:
    raise AssertionError("walk finished without an opener")
# Model: 6 stops, the opener (7th), the section (theme, accent, backdrop radios, card); Shift+Tab from the card goes back to Close.
state = {"focus": "page", "tabs": 0, "open": False, "ignore": False, "theme": 1, "accent": 0, "backdrop": 0, "ring": True, "card": True}
def box_of(focus):
    kind, *rest = focus if isinstance(focus, tuple) else (focus,)
    if kind == "opener": return u.APPEARANCE_OPEN_BOX
    if kind == "close": return u.APPEARANCE_CLOSE_BOX
    if kind == "opt": return u.option_box(*rest)
def press(keysym, shift=False):
    f = state["focus"]
    if keysym in (0xFF09, 0xFF0D):
        state["ring"] = True  # a Tab or an Enter draws it again
    if keysym == 0xFF09 and not shift:
        if not state["open"]:
            state["tabs"] += 1
            state["focus"] = "opener" if state["tabs"] == 7 else "page"
        else:
            state["focus"] = {"theme": ("opt", "accent", state["accent"]), "accent": ("opt", "backdrop", state["backdrop"]), "backdrop": ("opt", "card", 0)}[f[1]]
    elif keysym == 0xFF09 and isinstance(f, tuple):
        state["focus"] = {"card": ("opt", "backdrop", state["backdrop"]), "backdrop": ("opt", "accent", state["accent"]), "accent": ("opt", "theme", state["theme"]), "theme": "close"}[f[1]]
    elif keysym == 0xFF0D:
        if f == "opener":
            state["open"] = True; state["focus"] = ("opt", "theme", state["theme"])
        elif f == "close":
            state["open"] = False; state["focus"] = "opener"
    elif keysym == 0x20 and f == ("opt", "card", 0) and not state.get("space_dead"):
        state["card"] = not state["card"]
    elif keysym in (0xFF54, 0xFF52) and isinstance(f, tuple) and not state["ignore"]:
        d = 1 if keysym == 0xFF54 else -1
        g = f[1]
        state[g] = max(0, min(len(u.GROUP_ROWS[g]) - 1, state[g] + d))
        state["focus"] = ("opt", g, state[g])
        state["ring"] = False  # the arrow hides the ring: the walk must report it, not pass it
def painted():
    """Theme on screen: the stored one, or the first (light) when the repaint never comes."""
    return "light" if state.get("stuck") or state["theme"] == 0 else u.THEMES[state["theme"]]
def colours_in(rect):
    box = box_of(state["focus"])
    accents = {u.accent_rgb(painted(), state["accent"])}  # the one accent of the chosen accent group: a wrong index must not match
    if box and state["ring"] and rect in u.ring_bands(box):
        return accents
    if state["open"]:
        for g in ("theme", "accent", "backdrop"):  # the checked radio of each group shows the accent dot
            x, y, w, h = u.option_box(g, state[g])
            if rect == (x + w // 2 - 2, y + h // 2 - 2, 5, 5):
                return accents
        x, y, w, h = u.option_box("card", 0)
        if state["card"] and rect == (x + w // 2 - 2, y + h // 2 - 2, 5, 5):
            return accents
    return {0xF6F5F4}
presses.clear()
u.key = lambda keysym: (presses.append(keysym), press(keysym))
u.key_with = lambda mods, keysym: press(keysym, shift=True)
u.colours_in = colours_in
u.observed_theme = lambda h: painted()
buf = io.StringIO()
with contextlib.redirect_stdout(buf):
    walk(out, "dark")
lines = buf.getvalue().splitlines()
shots = [l for l in lines if l.startswith("shot ")]
assert len(shots) == 15, shots  # 5 down + 2 up + 5 accents + 2 backdrops + 1 card
assert "opener_tabs=7" in lines and "theme_observed=dark" in lines and "expected_shots=15" in lines, lines
assert "closed_focus_on_opener=yes" in lines and "reopened=yes" in lines, lines
assert "card_toggled=yes" in lines, lines  # card on, Space turns it off: seen on, then off
rings = {l.split()[1].rsplit("/", 1)[1]: l.split("ring=")[1].split()[0] for l in shots}
tab_reached = {"dark-accent-1.png", "dark-backdrop-1.png", "dark-card-1.png"}  # Tab draws the ring; the theme group starts on Light, so its first stop is reached by an arrow
assert {n for n, r in rings.items() if r == "yes"} == tab_reached, rings
assert all(r == "no" for n, r in rings.items() if n not in tab_reached), rings  # arrow-reached: ring hidden, reported not passed
reached = {l.split()[1].rsplit("/", 1)[1]: l.split("reached=")[1] for l in shots}
assert all(r == "yes" for r in reached.values()), reached  # ring or checked dot proves each stop
# Theme never repainted: the colours are unknown (NOT-VERIFIED, not FAIL) and the walk still closes and reopens with the light accent.
state.update({"focus": "page", "tabs": 0, "open": False, "ignore": False, "theme": 1, "accent": 0, "backdrop": 0, "ring": True, "card": True, "space_dead": False, "stuck": True})
buf = io.StringIO()
with contextlib.redirect_stdout(buf):
    walk(out, "dark")
stuck_lines = buf.getvalue().splitlines()
stuck = {l.split()[1].rsplit("/", 1)[1]: l.split("ring=")[1] for l in stuck_lines if l.startswith("shot ")}
assert all(v == "unknown reached=unknown" for n, v in stuck.items() if n.split("-")[1] != "theme"), stuck
assert stuck["dark-theme-3.png"] == "unknown reached=unknown" and stuck["dark-theme-5.png"] == "unknown reached=unknown", stuck  # Dark / Sage not painted
assert "close_reached=yes" in stuck_lines and "closed_focus_on_opener=yes" in stuck_lines and "reopened=yes" in stuck_lines, stuck_lines
state["stuck"] = False
# Close never reached: the walk says so before it exits.
state.update({"focus": "page", "tabs": 0, "open": False, "ignore": False, "theme": 1, "accent": 0, "backdrop": 0, "ring": True, "card": True, "space_dead": False})
real_press = press
press = lambda keysym, shift=False: real_press(keysym, shift) if not (shift and keysym == 0xFF09) else None
buf = io.StringIO()
try:
    with contextlib.redirect_stdout(buf):
        walk(out, "dark")
except SystemExit as e:
    assert "close button was not reached" in str(e.code), e.code
else:
    raise AssertionError("walk finished without reaching Close")
assert "close_reached=no" in buf.getvalue().splitlines(), buf.getvalue()
press = real_press
# Card off at start and its dot never seen on: the dot reads "no" after Space too, which is not a toggle seen.
state.update({"focus": "page", "tabs": 0, "open": False, "ignore": False, "theme": 1, "accent": 0, "backdrop": 0, "ring": True, "card": False, "space_dead": True})
buf = io.StringIO()
with contextlib.redirect_stdout(buf):
    walk(out, "dark")
assert "card_toggled=yes" not in buf.getvalue().splitlines() and "card_toggled=no" in buf.getvalue().splitlines(), buf.getvalue()
# Arrows ignored: the focus never moves, so no arrow-reached shot may claim "yes".
state.update({"focus": "page", "tabs": 0, "open": False, "ignore": True, "theme": 1, "accent": 0, "backdrop": 0, "ring": True, "card": True, "space_dead": False})
buf = io.StringIO()
try:
    with contextlib.redirect_stdout(buf):
        walk(out, "dark")
except SystemExit:
    pass  # the accent never changed, so the Close search (Orange) finds nothing: the shots are what this case reads
ignored = {l.split()[1].rsplit("/", 1)[1]: l.split("reached=")[1] for l in buf.getvalue().splitlines() if l.startswith("shot ")}
assert ignored and ignored["dark-theme-5.png"] != "yes", ignored  # the theme never repaints either: unknown, never a claimed reach
names = sorted(l.split()[1].rsplit("/", 1)[1] for l in shots)
assert "dark-theme-1.png" in names and "dark-theme-7.png" in names and "dark-card-1.png" in names, names
PY

  # cue-shots: a model of the panel and the pointer. Prints the rest pixel before each hover, waits for the shell lines, refuses a bad theme.
  python3 -I -B - <<PY || fail "cue-shots"
import sys, tempfile, io, contextlib
sys.path.insert(0, "$tmp")
import ui_drive as u
$model_setup
u.choose_theme = lambda theme, h: theme
u.ai_button_y = lambda h, who="": 100
lines = []
u.log_size = lambda: 0
u.expect_line = lambda token, timeout=5.0, since=0, prefix="ai command received: ": lines.append(prefix + token)
# The popup shows a half-drawn frame, then the settled one; the pixel under the pointer follows the frame last read.
model = {"hover": False, "frame": b"closed", "popup": None, "panel": False, "opens": True}
def region_bytes(rect):
    if rect == u.AI_MESSAGES:
        return b"panel" if model["panel"] else b"blank"
    if model["popup"] is not None:
        model["frame"] = next(model["popup"], b"full")
    return model["frame"]
u.region_bytes = region_bytes
u.hex_pixel = lambda x, y: "#ff0000" if model["hover"] else {b"closed": "#111111", b"half": "#333333", b"full": "#222222"}[model["frame"]]
def click(x, y):
    if x == u.AI_OPEN_X:
        model["panel"] = model["opens"]
    if (x, y) == u.AI_SELECT:
        model["popup"] = iter([b"half", b"full"])
u.click = click
def hover(x, y): model["hover"] = True
u.hover = hover
def key(k):  # Escape closes the popup: the pointer is off its option
    model.update(hover=False, popup=None, frame=b"closed")
u.key = key
def cue(theme):
    sys.argv = ["ui_drive.py", "cue-shots", out, theme]
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        u.main()
    return buf.getvalue().splitlines()
out = tempfile.mkdtemp()
try:
    cue("purple")
except SystemExit as e:
    assert "THEME must be one of" in str(e.code), e.code
else:
    raise AssertionError("unknown theme accepted")
got = cue("dark")
assert "theme_observed=dark" in got and "panel_observed=yes" in got and "popup_observed=yes" in got, got
assert lines == ["ai command received: open", "ai panel shown"], lines  # the panel is proven by the shell lines
assert "option_rest_pixel=#222222" in got, got  # the settled popup frame, not the first changed one
assert "option_hover_pixel=#ff0000" in got and "popup_settled=yes" in got, got
assert "button_rest_pixel=#111111" in got and "button_hover_pixel=#ff0000" in got, got
assert got.index("option_rest_pixel=#222222") < got.index("option_hover_pixel=#ff0000"), got  # rest read before the hover
# The panel region never paints: no pixel may be claimed on it.
model.update(panel=False, opens=False)
real_wait = u.wait_until
u.wait_until = lambda pred, timeout, *a, **k: real_wait(pred, 0, *a, **k)
assert "panel_observed=no" in cue("dark"), "unpainted panel reported as observed"
u.wait_until = real_wait
import os
assert sorted(os.listdir(out)) == ["dark-button-hover.png", "dark-option-hover.png", "dark-select-closed.png"], os.listdir(out)
PY

  # wait_drawn: waits for the `interface shown` line (no fixed sleep), then returns the theme read.
  python3 -I -B - <<PY || fail "wait-drawn"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
real_line = u.expect_line  # before the shared stub: this case tests the real one
$model_setup
import os, tempfile
err = tempfile.mkdtemp() + "/shell.err"
os.environ["VIGIE_SHELL_ERR"] = err
def no_sleep(s):
    raise AssertionError("fixed sleep")
u.time.sleep = no_sleep
u.observed_theme = lambda h: "dark"
open(err, "w").write("vigie-shell : interface shown\\n")
assert u.wait_drawn(600, "test") == "dark"
open(err, "w").write("")  # line missing: exits non-zero naming who
u.expect_line = lambda token, timeout=5.0, **kw: real_line(token, timeout=0.01, **kw)
try:
    u.wait_drawn(600, "test")
except SystemExit as e:
    assert "test:" in str(e.code) and "interface shown" in str(e.code), e.code
else:
    raise AssertionError("missing line did not exit")
PY

  # open_appearance: waits on the sidebar colour (Sage has no #fff row) and only then sends the first Tab.
  python3 -I -B - <<PY || fail "open-appearance"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.expect_line = lambda *a, **k: None  # the interface-shown line: covered by wait-drawn
events = []
u.time.sleep = lambda s: events.append(("sleep", s))
u.time.monotonic = iter(range(0, 10**9)).__next__
u.wait_row = lambda *a, **k: events.append("wait_row") or (0, 0)  # would match a #fff button face in Sage
themes = iter([None, None, "sage"] + ["sage"] * 50)
u.observed_theme = lambda h: (events.append("theme"), next(themes))[1]
u.key = lambda keysym: events.append("key")
u.ring_state = lambda box, colours, timeout=0.3: "yes"
u.ring_now = lambda box, colours: "yes"
shown, start, tabs = u.open_appearance(600, "test")
assert tabs == 1, tabs
assert shown == "sage", shown
assert "wait_row" not in events, events
first_key = events.index("key")
before_tab = events[:first_key]
assert ("sleep", 1.0) not in before_tab, events  # no fixed settle
assert before_tab[-1] == "theme", events  # the theme is read before the first Tab
PY

  # appearance-compact: Tabs until the compact ring shows, then Space; refuses when it never shows.
  python3 -I -B - <<PY || fail "appearance-compact"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.open_appearance = lambda h, who: ("light", 1, 1)
sent = []
u.key = lambda keysym: sent.append(keysym)
rings = iter(["no", "no", "yes"])
boxes = []
u.ring_state = lambda box, colours, timeout=0.3: (boxes.append(box), next(rings))[1]
u.appearance_compact(600)
assert sent.count(u.KEY_NAMES["tab"]) == 3, sent
assert sent[-1] == u.KEY_NAMES["space"], sent
assert set(boxes) == {u.COMPACT_BOX}, boxes
sent.clear()
u.ring_state = lambda box, colours, timeout=0.3: "no"
try:
    u.appearance_compact(600)
    raise AssertionError("no refusal")
except SystemExit as e:
    assert "not reached within" in str(e.code), e.code
assert sent.count(u.KEY_NAMES["tab"]) == u.TAB_LIMIT, sent
assert u.KEY_NAMES["space"] not in sent, sent
PY

  # appearance-live: five Tabs to the density radios, Down, Shift+Tab back to the checkbox, Space.
  python3 -I -B - <<PY || fail "appearance-live"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.open_appearance = lambda h, who: ("light", 1, 1)
sent = []
u.key = lambda keysym: sent.append(keysym)
u.key_with = lambda mods, keysym: sent.append(("mods", keysym))
u.time.sleep = lambda s: None
u.appearance_live(600)
tab, down, space = u.KEY_NAMES["tab"], u.KEY_NAMES["down"], u.KEY_NAMES["space"]
assert sent == [tab] * 5 + [down, ("mods", tab), space], sent
PY

  # poll.sh keeps the theme list the scenarios loop over: it must be the driver's, minus System.
  [ "$(bash -c 'source "$1/poll.sh"; echo "$THEMES"' _ "$here")" = "$(python3 -I -B -c 'import sys; sys.path.insert(0, sys.argv[1]); import ui_drive as u; print(*u.THEMES[1:])' "$here")" ] || fail "THEMES of poll.sh drifted from ui_drive.py"

  # Palette gate: ACCENT_RGB and SIDEBAR_BG are hand copies of crates/vigie-app/src/design.rs; a drift must fail here.
  python3 -I -B - <<PY || fail "palette copy drifted from design.rs"
import re, sys
sys.path.insert(0, "$tmp")
import ui_drive as u
src = open("$here/../../crates/vigie-app/src/design.rs").read()
accents = ["Blue", "Teal", "Violet", "Magenta", "Orange"]
group = {"Light": "on-light", "Sage": "on-light", "Dark": "dark", "HighContrast": "high-contrast"}
want = {}
for acc, themes, r, g, b in re.findall(r"\(Accent::(\w+), ([\w:| ]+)\) => Rgb::new\((0x\w+), (0x\w+), (0x\w+)\)", src):
    for t in re.findall(r"Theme::(\w+)", themes):
        want.setdefault(group[t], {})[accent_i := accents.index(acc)] = int(r, 16) << 16 | int(g, 16) << 8 | int(b, 16)
assert want.keys() == u.ACCENT_RGB.keys() and all(len(v) == 5 for v in want.values()), want
for g, row in want.items():
    assert tuple(row[i] for i in range(5)) == u.ACCENT_RGB[g], (g, row, u.ACCENT_RGB[g])
names = {"LIGHT": "light", "DARK": "dark", "HIGH_CONTRAST": "high-contrast", "SAGE": "sage"}
side = {}
for const, r, g, b in re.findall(r"const (\w+): Palette = Palette \{\s*sidebar_bg: Rgb::new\((0x\w+), (0x\w+), (0x\w+)\)", src):
    side[int(r, 16) << 16 | int(g, 16) << 8 | int(b, 16)] = names[const]
assert side == u.SIDEBAR_BG, (side, u.SIDEBAR_BG)
PY

  # keys-view-check: the row shifts both probes, the line has the exact format.
  python3 -I -B - <<PY || fail "keys-view-check"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
seen = []
def run(answers):
    seen.clear()
    u.region_has = lambda rect, test: (seen.append(rect), answers[len(seen) - 1])[1]
    return u.keys_view_check(1)
rm, fd = u.KEYS_REMOVE_AREA, u.KEYS_FIELD_AREA
step = u.KEYS_ROW_STEP
for answers, want in (((True, False), "configured=yes field_text=no"), ((False, True), "configured=no field_text=yes"), ((True, True), "configured=yes field_text=yes"), ((False, False), "configured=no field_text=no")):
    assert run(answers) == want, (answers, want)
    assert seen == [(rm[0], rm[1] + step, rm[2], rm[3]), (fd[0], fd[1] + step, fd[2], fd[3])], seen
PY

  # observed_theme: black alone is an unpainted window, high-contrast needs a second signal (a white border pixel).
  python3 -I -B - <<PY || fail "observed_theme black"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.pixel = lambda x, y: 0x000000
u.white_ys = lambda h: []
assert u.observed_theme(600) is None
u.white_ys = lambda h: None
assert u.observed_theme(600) is None
u.white_ys = lambda h: [8, 38]
assert u.observed_theme(600) == "high-contrast"
u.pixel = lambda x, y: 0x1B1C1F
u.white_ys = lambda h: []
assert u.observed_theme(600) == "dark"
PY

  # keys view: the field border grey (design.rs LIGHT border 0x6b6b6b) is not text.
  python3 -I -B - <<PY || fail "keys-view-check border"
import re, sys
sys.path.insert(0, "$tmp")
import ui_drive as u
src = open("$here/../../crates/vigie-app/src/design.rs").read()
r, g, b = re.search(r"const LIGHT: Palette = Palette \{.*?border: Rgb::new\((0x\w+), (0x\w+), (0x\w+)\)", src, re.S).groups()
border = int(r, 16) << 16 | int(g, 16) << 8 | int(b, 16)
text = 0x222222
u.colours_in = lambda rect: [border]
assert u.keys_view_check(0) == "configured=no field_text=no"
u.colours_in = lambda rect: [border, text]
assert u.keys_view_check(0) == "configured=yes field_text=yes"
PY

  # accent-colour: same table as ACCENT_RGB (Blue), unknown theme refused.
  [ "$(python3 -I "$here/ui_drive.py" accent-colour dark)" = "#7fb0ff" ] || fail "accent-colour dark"
  [ "$(python3 -I "$here/ui_drive.py" accent-colour sage)" = "#0b57d0" ] || fail "accent-colour sage"
  python3 -I "$here/ui_drive.py" accent-colour bogus 2>/dev/null && fail "accent-colour accepts an unknown theme"

  # repeat_key: sets the rate, proves it by read-back, restores the previous state on every exit path.
  python3 -I -B - <<PY || fail "repeat_key auto-repeat read-back / restore"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.time.sleep = lambda s: None
u.xlib.save_keycode = lambda d: None
u.x11.XChangeKeyboardMapping = lambda *a: None
u.x11.XSync = lambda *a: None
u.x11.XFlush = lambda *a: None
keys = []
u.xtst.XTestFakeKeyEvent = lambda d, code, down, t: keys.append(down)
server = {"state": (False, 500, 50)}  # (global auto-repeat, delay, interval) before the call
applied = []
def apply(on, delay, interval):
    applied.append((on, delay, interval))
    if server["accept"]:
        server["state"] = (on, delay, interval)
    return server["accept"]
u.read_autorepeat = lambda: server["state"]
u.apply_autorepeat = apply
server["accept"] = True
u.repeat_key(0xFF0D, 1.0)
assert applied == [(True, 200, 30), (False, 500, 50)], applied  # set, then the previous state back
assert server["state"] == (False, 500, 50) and keys == [1, 0], (server, keys)
applied.clear(); keys.clear(); server["accept"] = False  # the server ignores the change
try:
    u.repeat_key(0xFF0D, 1.0)
except SystemExit as e:
    assert e.code and "auto-repeat" in str(e.code), e.code
else:
    raise AssertionError("repeat_key reported success though the rate was not applied")
assert applied[-1] == (False, 500, 50) and 1 not in keys, (applied, keys)  # restored, no key pressed
applied.clear(); keys.clear(); server["accept"] = True
real_apply = u.apply_autorepeat
u.apply_autorepeat = lambda on, delay, interval: (applied.append((on, delay, interval)), True)[1]  # claims success, state unchanged
try:
    u.repeat_key(0xFF0D, 1.0)
except SystemExit as e:
    assert e.code and "read back" in str(e.code), e.code
else:
    raise AssertionError("repeat_key trusted the apply result without the read-back")
assert applied[-1] == (False, 500, 50) and 1 not in keys, (applied, keys)
u.apply_autorepeat = real_apply
applied.clear(); keys.clear()
def boom(*a):
    raise OSError("x")
u.xtst.XTestFakeKeyEvent = lambda d, code, down, t: (keys.append(down), boom() if down else None)[0]
try:
    u.repeat_key(0xFF0D, 1.0)
except OSError:
    pass
assert applied[-1] == (False, 500, 50) and keys[-1] == 0, (applied, keys)  # error path: key released, state restored
PY

  # alive: clicks "New tab" under the last row, waits for a new active row, prints the elapsed ms; never drawn exits non-zero; two lost clicks print frozen.
  python3 -I -B - <<PY || fail "alive"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.window_geometry = lambda: (0, 0, 800, 600)
clicks, waits = [], []
u.click = lambda x, y: clicks.append((x, y))
def rows(h, previous, timeout=5.0, failure=""):
    waits.append((previous, timeout))
    return (40, 60)
u.wait_row = rows
sys.argv = ["ui_drive.py", "alive", "2"]
import io, contextlib
out = io.StringIO()
with contextlib.redirect_stdout(out):
    u.main()
assert clicks == [(150, 80)] and waits == [(None, 2.0), (40, 2.0)], (clicks, waits)
assert out.getvalue().strip().isdigit(), out.getvalue()
def lost_first(h, previous, timeout=5.0, failure=""):
    sys.exit("not drawn")
u.wait_row = lost_first
try:
    u.main()
except SystemExit as e:
    assert "not drawn" in str(e.code), e.code
else:
    raise AssertionError("alive printed a time though the interface was never drawn")
# the first click is lost, the second moves the row
def second_wait_only(h, previous, timeout=5.0, failure=""):
    if previous is None:
        return (40, 60)
    calls.append(1)
    return (40, 60) if len(calls) > 1 else None
u.wait_row = second_wait_only
calls = []; clicks.clear()
out = io.StringIO()
with contextlib.redirect_stdout(out):
    u.main()
assert out.getvalue().strip() == "retried" and len(clicks) == 2, (out.getvalue(), clicks)
# the first wait times out, the row did not move, the second wait moves at once: lost or late click 1, unknowable: "retried", never a time
def retried(h, previous, timeout=5.0, failure=""):
    if previous is None:
        return (40, 60)
    calls.append(1)
    return (100, 120) if len(calls) > 1 else None
u.wait_row = retried
calls = []; clicks.clear()
out = io.StringIO()
with contextlib.redirect_stdout(out):
    u.main()
assert out.getvalue().strip() == "retried" and len(clicks) == 2, (out.getvalue(), clicks)
# the row never moves after two clicks: frozen (PO decision of #818)
u.wait_row = lambda h, previous, timeout=5.0, failure="": (40, 60) if previous is None else None
clicks.clear()
out = io.StringIO()
with contextlib.redirect_stdout(out):
    u.main()
assert out.getvalue().strip() == "frozen" and len(clicks) == 2, (out.getvalue(), clicks)
PY

  # ai-open end to end: the line seen but the pixels never drawn names PANEL_DRAWN; no line names the missing line.
  python3 -I -B - <<PY || fail "ai-open failure messages"
import sys, os, tempfile
sys.path.insert(0, "$tmp")
import ui_drive as u
u.time.sleep = lambda s: None
u.window_geometry = lambda: (0, 0, 800, 600)
u.wait_row = lambda h, p, timeout=5.0, failure="": (0, 0)
u.white_ys = lambda h: $one_tab_column
u.observed_theme = lambda h: "light"
pending = []
u.click = lambda x, y: open(err, "w").write(pending[0])  # the shell answers the click
u.mark_driven = lambda: None
err = tempfile.mkdtemp() + "/shell.err"
os.environ["VIGIE_SHELL_ERR"] = err
real_state, real_line = u.expect_state, u.expect_line
u.expect_state = lambda name, timeout=5.0: real_state(name, timeout=0.01)
u.expect_line = lambda token, timeout=5.0, **kw: real_line(token, timeout=0.01, **kw)
u.AI_STATES[u.PANEL_DRAWN] = lambda: False
def code(lines):
    pending[:] = [lines]
    if os.path.exists(err):
        os.remove(err)
    sys.argv = ["ui_drive.py", "ai-open"]
    try:
        u.main()
    except SystemExit as e:
        return str(e.code)
    return None
shown = code("vigie-shell : ai command received: open\\nvigie-shell : ai panel shown\\n")
assert shown and u.PANEL_DRAWN in shown, shown
missing = code("vigie-shell : ai command received: open\\n")
assert missing and "ai panel shown" in missing and u.PANEL_DRAWN not in missing, missing
u.AI_STATES[u.PANEL_DRAWN] = lambda: True
assert code("vigie-shell : ai command received: open\\nvigie-shell : ai panel shown\\n") is None
PY

  # ai-area: the region choice refuses unknown arguments; the hash waits until two reads agree.
  python3 -I -B - <<PY || fail "ai-area region / stability"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
assert u.area_region([]) == u.AI_MESSAGES and u.area_region(["address"]) == u.ADDRESS_BAR
for bad in (["foo"], ["address", "x"], [""]):
    try:
        u.area_region(bad)
    except SystemExit as e:
        assert "ai-area" in str(e.code) and "address" in str(e.code), e.code
    else:
        raise AssertionError("ai-area accepted " + repr(bad))
u.time.sleep = lambda s: None
reads = iter(["a", "b", "c", "c"])
assert u.stable_hash(lambda: next(reads)) == "c"
n = iter(range(100))
try:
    u.stable_hash(lambda: next(n), give_up=0.0)
except SystemExit as e:
    assert "keeps changing" in str(e.code), e.code
else:
    raise AssertionError("a region that never settles was hashed")
PY

  # AI panel state checks: a state never reached exits non-zero naming it; a reached one returns.
  python3 -I -B - <<PY || fail "ai panel state checks"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
u.time.sleep = lambda s: None
import os, tempfile
err = tempfile.mkdtemp() + "/shell.err"
open(err, "w").write("vigie-shell : ai command received: open\n")
os.environ["VIGIE_SHELL_ERR"] = err
u.expect_line("open", timeout=0.01)
# a line written before the click does not confirm it: only the bytes after the offset count
assert u.log_size() == len("vigie-shell : ai command received: open\n")
try:
    u.expect_line("open", timeout=0.01, since=u.log_size())
except SystemExit:
    pass
else:
    raise AssertionError("a stale line confirmed a new click")
with open(err, "a") as f:
    f.write("vigie-shell : ai command received: open\n")
u.expect_line("open", timeout=0.01, since=len("vigie-shell : ai command received: open\n"))
with open(err, "a") as f:
    f.write("vigie-shell : ai panel shown\n")
u.expect_line("shown", timeout=0.01, prefix="ai panel ")
# wait_row names its own failure
u.active_row = lambda h: (None, None)
try:
    u.wait_row(10, None, timeout=0.01, failure="custom message")
except SystemExit as e:
    assert e.code == "custom message", e.code
else:
    raise AssertionError("wait_row did not exit")
try:
    u.expect_line("send", timeout=0.01)
except SystemExit as e:
    assert "ai command received: send" in str(e.code), e.code
else:
    raise AssertionError("no exit for a missing line")
for name in u.AI_STATES:
    u.AI_STATES[name] = lambda: False
    try:
        u.expect_state(name, timeout=0.01)
    except SystemExit as e:
        assert name in str(e.code), e.code
    else:
        raise AssertionError("no exit for " + name)
    u.AI_STATES[name] = lambda: True
    u.expect_state(name, timeout=0.01)
# the colour test: dark text, light grey is not
assert u.dark(0x202020) and not u.dark(0xF6F5F4) and not u.dark(0xFFFFFF)
PY

  # Keymap: untouched by commands that never type; restore releases keys and waits for the shell before remapping.
  python3 -I -B - <<PY || fail "keymap laziness / restore order / clipping checks"
import sys
sys.path.insert(0, "$tmp")
import ui_drive as u
events = []
u.x11.XChangeKeyboardMapping = lambda *a: events.append("remap")
u.x11.XSync = lambda *a: events.append("sync")
u.xtst.XTestFakeKeyEvent = lambda d, code, down, t: events.append(("up" if not down else "down", code))
u.time.sleep = lambda s: events.append(("sleep", s))
u.window_geometry = lambda: (0, 0, 800, 600)
sys.argv = ["ui_drive.py", "shot", "$tmp/lazy.png"]
u.main()
assert "remap" not in events and not u.xlib._saved_mapping, events
u.click_root(1, 1)  # a click does not touch the keymap either
assert "remap" not in events, events
events.clear()
u.key(0xFF0D)  # Return
assert events.count("remap") == 1 and u.xlib._saved_mapping, events
events.clear()
u.restore_keycode()
assert events.index("remap") > events.index("sync"), events
waits = [e[1] for e in events if isinstance(e, tuple) and e[0] == "sleep"]
assert waits and max(waits) >= 0.1 and events.index(("sleep", max(waits))) < events.index("remap"), events
assert ("up", 255) in events[: events.index("remap")], events
assert ("up", u.CONTROL) in events[: events.index("remap")], events
events.clear()
u.restore_keycode()  # second call: nothing saved, nothing sent
assert not events, events
# SIGTERM landing during the settle must not abort the restore.
import signal
u.key(ord("x"))
events.clear()
def sigterm_in_settle(_):
    handler = signal.getsignal(signal.SIGTERM)
    if callable(handler):  # SIG_IGN: the signal is dropped, as the kernel would
        handler(signal.SIGTERM, None)
u.time.sleep = sigterm_in_settle
u.restore_keycode()
assert "remap" in events, events
u.time.sleep = lambda s: events.append(("sleep", s))
# A rectangle past the root is clipped (no BadMatch); fully outside gives None.
img = u.read_image(0, 0, 100000, 100000)
assert img, "clipped read failed"
u.x11.XDestroyImage(img)
assert u.read_image(100000, 0, 10, 10) is None
assert u.read_image(-1, 0, 10, 10) is None and u.read_image(0, -1, 10, 10) is None
PY

  # xtest_input.py type validates the whole text before the first key event.
  python3 -I -B - <<PY || fail "xtest_input.py typed before validating"
import sys
sys.path.insert(0, "$here")
import xtest_input as x
calls = []
x.xtst.XTestFakeKeyEvent = lambda *a: calls.append(a)
sys.argv = ["xtest_input.py", "type", "ab!c"]
try:
    x.main()
except SystemExit as e:
    assert e.code not in (0, None), e.code
else:
    raise AssertionError("no exit")
assert not calls, calls
PY

  # xtest_input.py click X Y N: N clicks from one process; a bad count exits non-zero before any event.
  python3 -I -B - <<PY || fail "xtest_input.py click count"
import sys
sys.path.insert(0, "$here")
import xtest_input as x
presses = []
x.xtst.XTestFakeMotionEvent = lambda *a: None
x.xtst.XTestFakeButtonEvent = lambda d, b, is_press, t: presses.append(is_press)
x.time.sleep = lambda s: None
sys.argv = ["xtest_input.py", "click", "5", "6", "3"]
x.main()
assert presses == [1, 0] * 3, presses
for bad in (["0"], ["4"], ["x"]):
    presses.clear()
    sys.argv = ["xtest_input.py", "click", "5", "6"] + bad
    try:
        x.main()
    except (SystemExit, ValueError) as e:
        assert e.code not in (0, None) if isinstance(e, SystemExit) else True
    else:
        raise AssertionError(bad)
    assert not presses, presses
PY
}
if [ "${1:-}" = --cases ]; then cases; exit 0; fi
command -v xvfb-run >/dev/null || fail "xvfb-run not found"
xvfb-run -a -s "-noreset -screen 0 1024x768x24" bash "$self" --cases || exit 1
echo "ui_drive_test: ok"
