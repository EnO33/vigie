"""Pilote de l'interface de vigie-shell de l'extérieur (XTest + XGetImage, libX11/libXtst via ctypes).

  ui_drive.py probe                    rangées d'onglets détectées (y du centre), une par ligne
  ui_drive.py open N                   ouvre N-1 onglets vides par clic sur « Nouvel onglet »
  ui_drive.py switch N SWITCHES        N onglets (1 page de couleur + vides), SWITCHES bascules 1<->N ;
                                       affiche « page|vide durée_ms » par bascule (clic -> pixel attendu)
  ui_drive.py typing SECONDES          clique dans le champ d'adresse puis tape des textes variés pendant SECONDES, sans Entrée
  ui_drive.py address                  waits for the interface, clicks the address field
  ui_drive.py history                  panneau Historique : ouvre, cherche « filler 999 » (11 lignes), supprime la première,
                                       « Tout effacer » (deux clics : confirmation), ferme. Positions mesurées sur capture.
  ui_drive.py layout W H               exit 0 if all four hold in a W x H window, else exit with the failed one named on stderr:
                                       bar (#f6f5f4 at the four corners of x < 300), active row (a white row of the interface),
                                       page body (white right of the bar), marker (MARKER_COLOR at the bottom-right corner).
                                       Needs the scenario page of shell_scenario.sh (white body, marker block); views are
                                       no longer X windows (ADR-0011), so layout is read from pixels
  ui_drive.py marker-color             prints MARKER_COLOR as #rrggbb (needs DISPLAY, not the shell window); shell_scenario.sh builds its page with it
  ui_drive.py accent-colour THEME      prints the Blue accent of THEME as #rrggbb (no window needed); chrome-cue-shots.sh takes its expected accent here
  ui_drive.py sidebar-colour THEME     prints the SIDEBAR_BG colour of THEME as #rrggbb (no window needed); scheme-e2e.sh takes its expected colours here
  ui_drive.py sidebar-pixel            prints the chrome sidebar pixel (below the controls) as #rrggbb, `none` when unreadable
  ui_drive.py shot FICHIER             PNG screenshot of the shell window (diagnostics)
  ui_drive.py click X Y                XTest click (e.g. the "Cancel" button of the keychain unlock prompt)
  ui_drive.py keys-open|keys-close     opens / closes the "Clés IA" (AI keys) view
  ui_drive.py keys-open-xy             prints the "Clés IA" tab position (x y), window-relative, without clicking
  ui_drive.py keys-set ROW TEXT           types and saves (ROW: 0 Anthropic, 1 OpenAI, 2 Mistral); view open
  ui_drive.py keys-view-check ROW      view open: prints `configured=yes|no field_text=yes|no` (a "Retirer" button drawn; dark text pixels inside the key field)
  ui_drive.py keys-remove ROW          "Retirer" (two clicks); view open
  ui_drive.py keys-cycle SECONDS      opens the view, then saves, replaces, removes (OpenAI) in a loop
  ui_drive.py probe-stable             like probe, printed only when two reads agree on a one-tab row within 1 s (exit 1 otherwise)
  ui_drive.py ai-open                  waits up to 20 s for the interface, opens the AI panel with its "AI" button (not the Ctrl+Shift+A chord)
  ui_drive.py ai-select N              picks the Nth provider of the panel list (1 Anthropic, 2 OpenAI, 3 Mistral, 4 Ollama): select, Down x N, Return
  ui_drive.py ai-type TEXT             clicks the message field, types TEXT (lower case only)
  ui_drive.py ai-send                  clicks "Send"
  ui_drive.py ai-stop-ms               while a send streams: clicks "Stop", prints the ms until the status line shows text (t0 = XFlush of the click)
  ui_drive.py ai-echo-ms N             clicks the message field, types N keys 250 ms apart, prints the ms of each keystroke to its echo (new columns with dark pixels)
  ui_drive.py ai-frame-times SECONDS   scrolls the message list with the wheel for SECONDS and prints the ms (from the start) at which its pixels changed
  ui_drive.py ai-key NAME              enter, escape, tab, up, down, left, right, enter2 (two Enters), shift-tab, enter-repeat (held 1 s, the server repeats); no click
  ui_drive.py appearance-walk OUT_DIR THEME   keyboard only: Tab to "Appearance", Enter, arrow through the four groups with one PNG per focused control
                                       (OUT_DIR/THEME-GROUP-N.png), close, check the focus is back on the opener. Prints one `shot FILE ring=yes|no|unknown`
                                       line per PNG, then `opener_tabs=`, `theme_observed=`, `closed_focus_on_opener=` and `reopened=`; THEME: light|dark|high-contrast|sage
  ui_drive.py appearance-compact       opens the Appearance section like appearance-walk, Tabs to "Use compact mode" by its focus ring (at most TAB_LIMIT presses, exit 1 otherwise), Space
  ui_drive.py appearance-live          opens the Appearance section, then blind: Tab x5 to the Density radios, Down (Dense), Shift+Tab, Space (compact on): both switched live (#1117); the caller reads appearance.toml
  ui_drive.py cue-shots OUT_DIR THEME  story #1001: THEME chosen in the Appearance section by keys, then in the AI panel `THEME-select-closed.png`, `THEME-option-hover.png`
                                       (pointer on an option of the open provider popup) and `THEME-button-hover.png` (pointer on an enabled button);
                                       prints `theme_observed=`, `panel_observed=`, `select_face_pixel=`, `popup_observed=` and per cue `<cue>_rest_pixel=` (before the hover) and `<cue>_hover_pixel=` (`#rrggbb`, `none` when unread)
  ui_drive.py ai-chord                 Ctrl+Shift+A
  ui_drive.py ai-wait-panel [SECONDS]  waits for the panel pixels, no click (panel opened by a key or a replay)
  ui_drive.py ai-keys-text TEXT        types with no click; exit 0 when the field shows it, 3 when it stays empty (1 or other: the driver failed)
  ui_drive.py ai-area [address]        prints a hash of the message list (or of the address field); any other argument is refused
                                       ai-*: each checks the pixel state it expects (panel open, a provider selected, ...) and exits non-zero when it is not
  ui_drive.py idle                     attend l'interface, ne fait rien (référence des mesures réseau)
  ui_drive.py search TEXTE             clique dans le champ, tape TEXTE (accents compris) puis Entrée
                                       (no capitals: refused before the first key)

Mesure : t0 juste après XFlush du clic, t1 quand le pixel au centre de la zone des pages prend la
couleur attendue, lu sur le serveur X. Borne haute de la latence perçue (inclut IPC et cœur).
Les positions se déduisent des pixels de la colonne d'interface (x < 300) : ligne active = fond #fff.
"""

import ctypes
import hashlib
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib
from xlib import XImage, restore_keycode, x11, xtst

CHROME_WIDTH = 300
ACTIVE = 0xFFFFFF
BAR_COLOR = 0xF6F5F4
PAGE_BG = 0xFFFFFF  # body of the scenario page, independent of the active-row colour
MARKER_COLOR = 0x0000FF  # `position: fixed` block at the bottom-right of the page served by shell_scenario.sh
PAGE_COLOR = 0xFF0000  # the test page (#f00) that `switch` expects at the window center
x11.XDefaultScreen.argtypes = [ctypes.c_void_p]
x11.XDisplayWidth.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XDisplayHeight.argtypes = [ctypes.c_void_p, ctypes.c_int]

display = xlib.open_display()
root = x11.XDefaultRootWindow(display)
SCREEN = x11.XDefaultScreen(display)
SCREEN_SIZE = (x11.XDisplayWidth(display, SCREEN), x11.XDisplayHeight(display, SCREEN))  # constant: read once


ORIGIN = (0, 0)  # root position of the shell window; set from window_tree.py in main()


def read_image(x, y, width, height):
    """XImage of the root rectangle (root coordinates, ZPixmap) clipped right/bottom to the screen, or None; free it with XDestroyImage.

    A rectangle past the root gives BadMatch, whose default Xlib handler calls exit() and skips atexit.
    A negative origin gives None: clamping it would shift the rows the callers index from y."""
    if x < 0 or y < 0:
        return None
    x1, y1 = min(x + width, SCREEN_SIZE[0]), min(y + height, SCREEN_SIZE[1])
    if x1 <= x or y1 <= y:
        return None
    width, height = x1 - x, y1 - y
    return xlib.get_image(display, x, y, width, height)


def color_at(img, x, row):
    """Color 0xRRGGBB of the pixel (x, row) of an image (24/32-bit visual, BGRX in memory)."""
    o = row * img.bytes_per_line + x * 4
    return img.data[o] | img.data[o + 1] << 8 | img.data[o + 2] << 16


def pixel(x, y):
    """Color 0xRRGGBB of the pixel (x, y) of the shell window, or -1."""
    image = read_image(ORIGIN[0] + x, ORIGIN[1] + y, 1, 1)
    if not image:
        return -1
    try:
        return color_at(ctypes.cast(image, ctypes.POINTER(XImage)).contents, 0, 0)
    finally:
        x11.XDestroyImage(image)


def click_root(x, y):
    move_root(x, y)
    xtst.XTestFakeButtonEvent(display, 1, 1, 0)
    xtst.XTestFakeButtonEvent(display, 1, 0, 0)
    x11.XFlush(display)


def click(x, y):
    """Click at (x, y) of the shell window."""
    click_root(ORIGIN[0] + x, ORIGIN[1] + y)


ADDRESS_FIELD = (150, 24)  # champ d'adresse : en haut de la colonne d'interface
TEXTS = ["example.com", "https://example.com/a?b=c", "127.0.0.1:8080/x", "recette pâtes", "vigie navigateur", "a.b.c.d"]


CONTROL = xlib.control_keycode(display)


def key(keysym):
    """Presses keysym via the spare keycode (see xlib): no Shift or layout to handle."""
    xlib.press_remapped(display, keysym)


def keysym_of(char):
    """Keysym X11 d'un caractère : Latin-1 = code du caractère, au-delà 0x01000000 | point de code."""
    return ord(char) if ord(char) <= 0xFF else 0x01000000 | ord(char)


def type_text(text):
    """Types text one key at a time. No capitals: one keysym per keycode gives the lower case, so refuse them."""
    if any(c.isupper() for c in text):
        sys.exit("capital letters not supported: the driver types lower case only")
    for char in text:
        key(keysym_of(char))
        time.sleep(0.03)


SHIFT = xlib.shift_keycode(display)


def key_with(modifiers, keysym):
    """Presses keysym while the modifier keycodes are held, released in reverse order."""
    xlib.save_keycode(display)  # installs the SIGTERM handler before a modifier goes down
    for code in modifiers:
        xtst.XTestFakeKeyEvent(display, code, 1, 0)
    key(keysym)
    for code in reversed(modifiers):
        xtst.XTestFakeKeyEvent(display, code, 0, 0)
    x11.XFlush(display)


def clear_field():
    """Vide le champ : Ctrl+A puis BackSpace, pour que chaque texte soit saisi seul."""
    key_with((CONTROL,), ord("a"))
    key(0xFF08)  # BackSpace


def chord_toggle():
    """Ctrl+Shift+A, the panel toggle chord, with the pointer over the window (no window manager: the pointer gives the focus)."""
    xlib.save_keycode(display)
    xtst.XTestFakeMotionEvent(display, -1, ORIGIN[0] + 600, ORIGIN[1] + 300, 0)
    key_with((CONTROL, SHIFT), ord("a"))


class XKeyboardState(ctypes.Structure):
    _fields_ = [("key_click_percent", ctypes.c_int), ("bell_percent", ctypes.c_int), ("bell_pitch", ctypes.c_uint),
                ("bell_duration", ctypes.c_uint), ("led_mask", ctypes.c_ulong), ("global_auto_repeat", ctypes.c_int),
                ("auto_repeats", ctypes.c_char * 32)]  # order of Xlib.h XKeyboardState


x11.XAutoRepeatOn.argtypes = [ctypes.c_void_p]
x11.XAutoRepeatOff.argtypes = [ctypes.c_void_p]
x11.XGetKeyboardControl.argtypes = [ctypes.c_void_p, ctypes.POINTER(XKeyboardState)]
x11.XkbSetAutoRepeatRate.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_uint, ctypes.c_uint]
x11.XkbGetAutoRepeatRate.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.POINTER(ctypes.c_uint), ctypes.POINTER(ctypes.c_uint)]
XKB_USE_CORE_KBD = 0x100


def read_autorepeat():
    """`(global auto-repeat on, delay ms, interval ms)` as the server reports it now, or None when a query fails."""
    state = XKeyboardState()
    delay, interval = ctypes.c_uint(), ctypes.c_uint()
    if not x11.XGetKeyboardControl(display, ctypes.byref(state)) == 1 or not x11.XkbGetAutoRepeatRate(display, XKB_USE_CORE_KBD, ctypes.byref(delay), ctypes.byref(interval)):
        return None
    return bool(state.global_auto_repeat), delay.value, interval.value


def apply_autorepeat(on, delay, interval):
    """Sets the auto-repeat switch and rate; False when the rate request was refused (read it back to know what applied)."""
    (x11.XAutoRepeatOn if on else x11.XAutoRepeatOff)(display)
    ok = bool(x11.XkbSetAutoRepeatRate(display, XKB_USE_CORE_KBD, delay, interval))
    x11.XSync(display, 0)
    return ok


def repeat_key(keysym, seconds):
    """Holds a key down `seconds` with the server auto-repeat on (delay 200 ms, interval 30 ms): the server itself sends the repeated key-downs.

    Exits without pressing when the server did not apply the setting (read back); the previous state is restored on every exit path."""
    xlib.save_keycode(display)
    previous = read_autorepeat()
    if previous is None:
        sys.exit("repeat_key: cannot read the server auto-repeat state")
    wanted = (True, 200, 30)
    pressed = False
    try:
        applied = apply_autorepeat(*wanted)
        read_back = read_autorepeat()
        if not applied or read_back != wanted:
            sys.exit(f"repeat_key: the server did not apply auto-repeat {wanted} (read back {read_back})")
        xlib.remap_spare(display, keysym)
        pressed = True
        xtst.XTestFakeKeyEvent(display, xlib.SPARE_KEYCODE, 1, 0)
        x11.XFlush(display)
        time.sleep(seconds)
    finally:
        if pressed:
            xtst.XTestFakeKeyEvent(display, xlib.SPARE_KEYCODE, 0, 0)
            x11.XFlush(display)
        apply_autorepeat(*previous)


def mark_driven():
    """Preuve que la frappe a eu lieu : measure-scenarios.sh refuse le verdict sans ce fichier."""
    path = os.environ.get("VIGIE_DRIVE_OK")
    if path:
        open(path, "w").close()


MIN_ROW = 25  # rows are 28 px tall (63..90 on 800x600), "New tab" is 22: 25 tolerates a row 1-3 px shorter and still rejects the button
ONE_TAB_BOTTOM = 90  # bottom y of the only row (800x600), used when no row is readable
AI_BELOW_ROW = 49  # y of the "AI" button below the bottom of the only row (90 -> 139, measured on 800x600)
KEYS_BELOW_ROW = 50  # y of the "Clés IA" button below the bottom of the only row (90 -> 140, measured on 800x600)
ROW_TOP_GAP = 30  # white gap between the address field and the first row (26 measured); more means a row above the active one
ONE_TAB_GAP = 12  # white gap between the only row and the "New tab" button (10 measured); more means another row sits between
STABLE_READ_TIMEOUT = 2.0
PROBE_STABLE_TIMEOUT = 1.0  # under the 3 s `timeout` of fresh_row in measure-scenarios.sh


def runs(ys):
    """Runs of consecutive values of ys, as (first, last) pairs."""
    found = []
    for y in ys:
        if found and y == found[-1][1] + 1:
            found[-1] = (found[-1][0], y)
        else:
            found.append((y, y))
    return found


def first_run(ys):
    """(first, last) of the second run of at least MIN_ROW values: the first one is the address field (a stray short run above it is skipped).

    None when there is none; a field that is not white yet makes the row take its place, hence None too (fails closed)."""
    tall = [(first, last) for first, last in runs(ys) if last - first + 1 >= MIN_ROW]
    return tall[1] if len(tall) > 1 else None


def one_tab_shape(ys):
    """((top, bottom) of the only row or None, failure text or None). The gap above the row is measured from the end of the address field run,
    so a stray white pixel between the field and the row cannot hide a row above it."""
    tall = [(first, last) for first, last in runs(ys) if last - first + 1 >= MIN_ROW]
    if len(tall) < 2:
        return None, None
    (_, field_end), (top, bottom) = tall[0], tall[1]
    below = [y for y in ys if y > bottom]
    if top - field_end > ROW_TOP_GAP or not below or below[0] - bottom > ONE_TAB_GAP:
        return None, "the tab list does not show exactly one tab; the button position is only known with one tab"
    return (top, bottom), None


def one_tab_row_bottom(ys, caller, light=False):
    """Bottom y of the only row, valid with one tab only. No readable active row and not Light (high-contrast has 1 px #fff borders,
    Sage a #fff field on a non-#fff row) -> the fixed bottom, since any-theme and cue-shots run with one tab by construction.
    In Light a row must be readable (not painted yet -> exit); a readable row with another row around it exits."""
    row, failure = one_tab_shape(ys)
    if failure is None and row is None and light:
        failure = "Light theme but the tab rows are not painted; the button position cannot be checked"
    if failure:
        sys.exit(f"{caller}: {failure}")
    return ONE_TAB_BOTTOM if row is None else row[1]


def stable_read(height, caller, judge, timeout=STABLE_READ_TIMEOUT):
    """The one stability rule: polls the column until two reads in a row agree and judge(ys) -> (value, failure) accepts it; returns value.

    A partial frame that holds still is retried until the deadline. Exits when unreadable, or with the last failure at the deadline."""
    last, failed = [], []

    def accepted():
        ys = white_ys(height)
        if ys is None:
            sys.exit(f"{caller}: the tab list column could not be read")  # an X failure must not pass for a non-Light theme
        same = bool(last) and last[0] == ys
        last[:] = [ys]
        if not same:
            return None
        value, failure = judge(ys)
        failed[:] = [failure] if failure else []
        return None if failure else (value,)  # boxed: a falsy value is a valid read

    boxed = wait_until(accepted, timeout, interval=0.02)
    if boxed is None:
        sys.exit(f"{caller}: {failed[0]}" if failed else f"{caller}: the tab list column kept changing for {timeout} s")
    return boxed[0]


def probe_judge(ys):
    row, failure = one_tab_shape(ys)
    return row, failure or (None if row else "no active row")


def one_tab_row_bottom_live(height, caller):
    def judge(ys):
        theme = observed_theme(height)  # right after the column read: same frame in practice
        if theme is None:
            return None, "the theme is not readable; the button position cannot be checked"
        row, failure = one_tab_shape(ys)
        if failure is None and row is None and theme == "light":
            failure = "Light theme but the tab rows are not painted; the button position cannot be checked"
        return (ONE_TAB_BOTTOM if row is None else row[1]), failure

    return stable_read(height, caller, judge)


def ai_button_y(height, caller="ai-open"):
    return one_tab_row_bottom_live(height, caller) + AI_BELOW_ROW


def keys_open_xy(height):
    return KEYS_OPEN_X, one_tab_row_bottom_live(height, "keys-open") + KEYS_BELOW_ROW


def white_ys(height):
    """y of every #fff pixel at x = 14 (row padding: right of the bar and its rounded tails, left of the label button); None when unreadable."""
    image = read_image(ORIGIN[0] + 14, ORIGIN[1], 1, height)
    if not image:
        return None
    try:
        img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
        return [y for y in range(img.height) if color_at(img, 0, y) == ACTIVE]
    finally:
        x11.XDestroyImage(image)


def active_row(height):
    """Centre (y) and last y of the active row: the first run of #fff pixels at x = 14 below the address field.

    The buttons under the rows are white at x = 14 too, so the whole white set must not be taken as one row."""
    ys = white_ys(height)
    row = None if ys is None else first_run(ys)
    return (None, None) if row is None else ((row[0] + row[1]) // 2, row[1])


def wait_until(pred, timeout, msg=None, interval=0.05):
    """Polls pred() every `interval` s until it returns a truthy value, which is returned.

    At timeout: exits with msg, or returns the last (falsy) value when there is no msg."""
    end = time.monotonic() + timeout
    while True:
        result = pred()
        if result:
            return result
        if time.monotonic() >= end:
            if msg:
                sys.exit(msg)
            return result
        time.sleep(interval)


def wait_row(height, previous, timeout=5.0, failure="aucune nouvelle ligne active : clic non reçu par la vue d'interface"):
    def changed():
        center, bottom = active_row(height)
        return (center, bottom) if center is not None and center != previous else None

    return wait_until(changed, timeout, failure, interval=0.02)


def open_tabs(count, height):
    """Ouvre count-1 onglets ; renvoie les y des centres de ligne (un par onglet)."""
    first, bottom = wait_row(height, None)
    rows = [first]
    for _ in range(count - 1):
        click(150, bottom + 20)  # « Nouvel onglet » : sous la dernière ligne (ul 4 + marge 4 + demi-bouton)
        center, bottom = wait_row(height, rows[-1])
        rows.append(center)
    return rows


def wait_pixel(x, y, color, timeout=5.0):
    # interval 1 ms adds ~1 ms per sample: see docs/knowledge/moteur/vigie-shell-mesures.md
    return bool(wait_until(lambda: pixel(x, y) == color, timeout, interval=0.001))


KEYS_OPEN_X = 125  # "Clés IA" button, measured on an 800x600 screenshot; y: keys_open_xy
KEYS_CLOSE = (262, 74)
KEYS_ROW_STEP = 83  # vertical gap between two providers: 0 Anthropic, 1 OpenAI, 2 Mistral


def keys_set(row, text):
    """Types text in the provider's field, then "Enregistrer"; gives the keychain 1.5 s."""
    dy = row * KEYS_ROW_STEP
    click(150, 167 + dy)
    time.sleep(0.3)
    type_text(text)
    click(51, 196 + dy)
    time.sleep(1.5)


def keys_remove(row):
    """"Retirer" for the provider: two clicks (confirmation)."""
    dy = row * KEYS_ROW_STEP
    click(134, 196 + dy)
    time.sleep(0.3)
    click(134, 196 + dy)
    time.sleep(1.5)


KEYS_REMOVE_AREA = (92, 186, 80, 20)  # where "Retirer" is drawn beside "Enregistrer" of row 0 (measured on 800x600)
KEYS_FIELD_AREA = (12, 160, 270, 14)  # inside the key field of row 0, off its border (measured on 800x600)
AI_OPEN_X = 261  # "AI" button of the interface column, measured on an 800x600 screenshot; y: ai_button_y
AI_SELECT = (460, 22)
AI_PROMPT = (490, 515)
AI_SEND = (365, 570)
AI_MESSAGES = (305, 40, 372, 400)  # message list, above the field
ADDRESS_BAR = (24, 15, 250, 16)  # inside the address field (past the caret, inside the focus ring), blank in the AI measurements (story #759)
AI_CLOSE = (621, 9, 56, 26)  # "Close" button of the panel: dark text pixels only once the panel is painted (the page behind it is blank)
AI_STATUS = (305, 466, 372, 20)  # status line above the field: empty while sending, "Answer stopped" (dark text) after Stop (story #772)
AI_STOP = (490, 570)
ECHO_GIVE_UP = 3.0
ECHO_COLUMNS = 4  # new pixel columns holding a dark pixel that count as an echo: the caret is a thin bar (1-2 columns, assumed, not measured), the glyph "m" spans more
AI_FIELD = (320, 494, 340, 44)  # message field, past the caret column: dark text pixels once something is typed


def region_has(rect, test):
    """True when a pixel of the window rectangle (x, y, w, h) satisfies test(0xRRGGBB); False when it cannot be read."""
    return any(test(c) for c in colours_in(rect) or ())


def dark(c):
    return (c >> 16) < 0x90 and (c >> 8 & 0xFF) < 0x90 and (c & 0xFF) < 0x90


def text_dark(c):
    """Darker than the Light border grey 0x6b6b6b (design.rs), so a field border is not read as text; the Light text is 0x222222."""
    return (c >> 16) < 0x60 and (c >> 8 & 0xFF) < 0x60 and (c & 0xFF) < 0x60


FIELD_FILLED = "message field not empty (dark text pixels)"
AI_STATES = {  # the failure message of an action quotes the name
    FIELD_FILLED: lambda: region_has(AI_FIELD, dark),
}
PANEL_DRAWN = "panel painted (dark text pixels of the Close button)"
AI_STATES[PANEL_DRAWN] = lambda: region_has(AI_CLOSE, dark)
KEY_NAMES = {"enter": 0xFF0D, "escape": 0xFF1B, "tab": 0xFF09, "space": 0x0020, "up": 0xFF52, "down": 0xFF54, "left": 0xFF51, "right": 0xFF53}
PROVIDERS = ("Anthropic", "OpenAi", "Mistral", "Ollama")  # panel list order = ProviderKind Debug names


def area_region(args):
    """Region of `ai-area`: the message list, or the address field with `address`; anything else is refused."""
    if args == []:
        return AI_MESSAGES
    if args == ["address"]:
        return ADDRESS_BAR
    sys.exit(f"ai-area: unknown argument {args!r}; usage: ai-area [address]")


def stable_hash(read, give_up=5.0, msg="ai-area: the region keeps changing"):
    """Two reads 200 ms apart must agree: a region still being painted is not measured. Without msg, returns None instead of exiting."""
    last = [read()]

    def settled():
        time.sleep(0.2)
        again = read()
        agreed = again == last[0]
        last[0] = again
        return again if agreed else None

    return wait_until(settled, give_up, msg, interval=0)


def dark_columns(rect):
    """Number of pixel columns of the window rectangle (x, y, w, h) that hold a dark pixel, -1 when it cannot be read."""
    x, y, w, h = rect
    image = read_image(ORIGIN[0] + x, ORIGIN[1] + y, w, h)
    if not image:
        return -1
    try:
        img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
        return sum(any(dark(color_at(img, i, j)) for j in range(img.height)) for i in range(img.width))
    finally:
        x11.XDestroyImage(image)


def region_bytes(rect):
    """Raw pixels of the window rectangle (x, y, w, h) with the undefined 4th byte of each 32-bit pixel zeroed; None when unreadable."""
    x, y, w, h = rect
    image = read_image(ORIGIN[0] + x, ORIGIN[1] + y, w, h)
    if not image:
        return None
    try:
        img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
        raw = bytearray(ctypes.string_at(img.data, img.bytes_per_line * img.height))
        raw[3::4] = bytes(len(raw[3::4]))
        return bytes(raw)
    finally:
        x11.XDestroyImage(image)


def wheel(x, y, button):
    """One wheel step (button 4 up, 5 down) with the pointer at (x, y) of the window."""
    move_root(ORIGIN[0] + x, ORIGIN[1] + y)
    xtst.XTestFakeButtonEvent(display, button, 1, 0)
    xtst.XTestFakeButtonEvent(display, button, 0, 0)
    x11.XFlush(display)


def provider_index(arg):
    """0-based index of the 1-based N of `ai-select N`; exits naming the range otherwise (N = 0 would wrap to the last)."""
    if not (arg.isascii() and arg.isdigit()) or not 1 <= int(arg) <= len(PROVIDERS):
        sys.exit(f"ai-select: N must be 1..{len(PROVIDERS)}, got {arg!r}")
    return int(arg) - 1


def shell_err_path():
    path = os.environ.get("VIGIE_SHELL_ERR")
    if not path:
        sys.exit("VIGIE_SHELL_ERR is not set (path of the shell stderr file)")
    return path


def log_size():
    """Size of the shell stderr file now: the offset from which expect_line looks, taken before the click."""
    try:
        return os.path.getsize(shell_err_path())
    except FileNotFoundError:
        return 0


def expect_line(token, timeout=5.0, since=0, prefix="ai command received: ", who="ai panel"):
    """Waits for the shell's '<prefix><token>' stderr line written at or after byte offset `since`
    (log_size() before the click: an older line must not confirm this click). Needs --ready-marker."""
    path = shell_err_path()
    wanted = f"vigie-shell : {prefix}{token}"

    def seen():
        try:
            with open(path, "rb") as f:
                f.seek(since)
                text = f.read().decode(errors="replace")
        except FileNotFoundError:
            return False
        return wanted in text.splitlines()

    wait_until(seen, timeout, f"{who}: expected shell line not seen within {timeout:g} s: {wanted}")


def wait_state(name, timeout=5.0):
    """Polls the named AI panel state; True when reached, False on timeout."""
    return bool(wait_until(AI_STATES[name], timeout))


def expect_state(name, timeout=5.0):
    """Waits for the named AI panel state; exits non-zero naming it when it is not reached (input lost)."""
    if not wait_state(name, timeout):
        sys.exit(f"ai panel: expected state not reached within {timeout:g} s: {name}")


def shot(path, width, height):
    """PNG screenshot of the shell window, clipped to the screen (diagnostics: find button positions)."""
    import struct
    import zlib
    image = read_image(*ORIGIN, width, height)
    if not image:
        sys.exit("screenshot failed")
    img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
    raw = bytearray()
    width, height = img.width, img.height  # clipped by read_image
    for y in range(height):
        raw.append(0)
        for x in range(width):
            c = color_at(img, x, y)
            raw += bytes((c >> 16, c >> 8 & 0xFF, c & 0xFF))
    x11.XDestroyImage(image)

    def chunk(tag, data):
        body = tag + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw))) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


def window_geometry():
    """(x, y, width, height) of the shell window in root coordinates, from window_tree.py; retries for VIGIE_WINDOW_WAIT_S seconds (default 10)."""
    import subprocess
    tool = os.path.join(os.path.dirname(os.path.abspath(__file__)), "window_tree.py")
    err = ""

    def found():
        nonlocal err
        result = subprocess.run([sys.executable, "-I", tool], capture_output=True, text=True)
        err = result.stderr.strip()
        if result.returncode == 0:
            for line in result.stdout.splitlines():
                parts = line.split()
                if parts and parts[0] == "1":
                    return tuple(int(p) for p in parts[1:5])
        return None

    # the shell may still be starting
    geometry = wait_until(found, float(os.environ.get("VIGIE_WINDOW_WAIT_S", "10")), interval=0.1)
    if geometry is None:
        sys.exit(f"window not found: {err}")
    return geometry


def client_size(geometry, origin):
    """(width, height) of the client area: the frame's from window_tree.py, or, when VIGIE_ORIGIN says a frame surrounds the client, the client's own from X (wm_probe.py size)."""
    if origin is None:
        return geometry[2], geometry[3]
    import subprocess
    tool = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wm_probe.py")
    result = subprocess.run([sys.executable, "-I", tool, "size"], capture_output=True, text=True)
    try:
        width, height = (int(v) for v in result.stdout.split())
    except ValueError:
        sys.exit(f"client size not readable: {result.stderr.strip()}")
    return width, height


def layout_failure(w, h):
    """Name of the first failed layout condition, or None."""
    bar = [(2, 2), (CHROME_WIDTH - 3, 2), (2, h - 3), (CHROME_WIDTH - 3, h - 3)]
    body = [(CHROME_WIDTH + 2, h - 3), (w - 3, 2)]
    # Only the interface page draws the active row (the window background is also #F6F5F4), and only a
    # page view sized w - 300 x h shows the scenario's marker at its bottom-right corner.
    if any(pixel(*p) != BAR_COLOR for p in bar):
        return "bar color"
    if active_row(h)[0] is None:
        return "active row"
    if any(pixel(*p) != PAGE_BG for p in body):
        return "page body"
    if pixel(w - 3, h - 3) != MARKER_COLOR:
        return "marker"
    return None


# Appearance section (story #988). Positions measured on an 800x600 window, one tab (same basis as KEYS_OPEN_X).
THEMES = ("system", "light", "dark", "high-contrast", "sage")
ACCENTS = ("blue", "teal", "violet", "magenta", "orange")
BACKDROPS = ("tint", "gradient")
# Copy of accent_colour() in crates/vigie-app/src/design.rs: the colour of `var(--accent)` per theme and accent.
ACCENT_RGB = {
    "on-light": (0x0B57D0, 0x00695C, 0x5B34B8, 0xB0176F, 0xA33E00),
    "dark": (0x7FB0FF, 0x4FD1C0, 0xB69CFF, 0xFF8ACB, 0xFFA24D),
    "high-contrast": (0x6CB6FF, 0x4FD1C0, 0xB69CFF, 0xFF8ACB, 0xFFA24D),
}
SIDEBAR_BG = {0xF6F5F4: "light", 0x1B1C1F: "dark", 0x000000: "high-contrast", 0xDFE6DC: "sage"}  # palettes of design.rs
APPEARANCE_OPEN_BOX = (149, 127, 94, 24)
APPEARANCE_CLOSE_BOX = (247, 63, 48, 25)
RADIO_SIZE = (13, 13)  # box of a radio or a checkbox, left edge x = 14
OPTION_X = 14
GROUP_ROWS = {"theme": (123, 145, 167, 189, 211), "accent": (263, 285, 307, 329, 351), "backdrop": (403, 425), "card": (477,)}
# The compact checkbox, measured under Xvfb on an 800x600 window with the box focused (the focus scrolls the panel to its end):
# its ring is at x 12-13 and 40-41, wider than a radio's, and its mid row is y 453.
COMPACT_BOX = (15, 447, 24, 13)
RING_BAND = 5  # the ring sits 1 px (offset) + 2 px (width) outside the control box
TAB_LIMIT = 12


def accent_rgb(theme, accent_index):
    return ACCENT_RGB["on-light" if theme in ("light", "sage") else theme][accent_index]


def option_box(group, index):
    return (OPTION_X, GROUP_ROWS[group][index] - RADIO_SIZE[1] // 2, *RADIO_SIZE)


def ring_bands(box):
    """The two rectangles just left and right of a control box, at its mid row: where the focus ring shows."""
    x, y, w, h = box
    return (x - RING_BAND, y + h // 2 - 2, RING_BAND, 5), (x + w, y + h // 2 - 2, RING_BAND, 5)


def colours_in(rect):
    """Set of the 0xRRGGBB colours of a window rectangle, or None when it cannot be read."""
    x, y, w, h = rect
    image = read_image(ORIGIN[0] + x, ORIGIN[1] + y, w, h)
    if not image:
        return None
    try:
        img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
        return {color_at(img, i, j) for j in range(img.height) for i in range(img.width)}
    finally:
        x11.XDestroyImage(image)


def ring_now(box, colours):
    """"yes" when the accent shows on both sides of the box, "no" when not, "unknown" when the pixels cannot be read."""
    seen = [colours_in(band) for band in ring_bands(box)]
    if None in seen:
        return "unknown"
    return "yes" if all(s & set(colours) for s in seen) else "no"


def dot_now(box, colours):
    """"yes" when the centre of the box shows the accent (a checked radio), "no" when not, "unknown" when unreadable."""
    x, y, w, h = box
    seen = colours_in((x + w // 2 - 2, y + h // 2 - 2, 5, 5))
    return "unknown" if seen is None else "yes" if seen & set(colours) else "no"


def ring_state(box, colours, timeout=1.0):
    """ring_now, polled: the paint reaches X after the key; a ring that never shows costs the whole timeout."""
    state = "no"

    def seen():
        nonlocal state
        state = ring_now(box, colours)
        return state != "no"

    wait_until(seen, timeout, interval=0.1)
    return state


def sidebar_probe(height):
    """Point below the controls of the interface column, shared by observed_theme and sidebar-pixel."""
    return (2, height - 10)


def observed_theme(height):
    """Theme whose sidebar colour shows below the controls of the interface column, or None."""
    theme = SIDEBAR_BG.get(pixel(*sidebar_probe(height)))
    # Black is also an unpainted window: high-contrast needs a second signal, a white border pixel in the column.
    if theme == "high-contrast" and not white_ys(height):
        return None
    return theme


def appearance_walk(out_dir, theme, width, height):
    if theme not in THEMES[1:]:
        sys.exit(f"appearance-walk: THEME must be one of {', '.join(THEMES[1:])}, got {theme!r}")
    os.makedirs(out_dir, exist_ok=True)
    try:
        shown, start, first = open_appearance(height, "appearance-walk")  # the theme on screen now: the ring colours follow it
    except SystemExit:
        shot(os.path.join(out_dir, f"{theme}-not-open.png"), width, height)  # diagnostics
        raise
    print(f"opener_tabs={first}")
    # Theme group: down through every option, then up to the wanted theme, so the other groups are walked in THEME.
    path_ = list(range(len(THEMES))) + list(range(len(THEMES) - 2, THEMES.index(theme) - 1, -1))
    print(f"expected_shots={len(path_) + len(ACCENTS) + len(BACKDROPS) + 1}")  # the scenario counts the PNGs against this: one walk, one path

    def snap(group, n, box, accent_index, verified=True):
        colours = [accent_rgb(t, accent_index) for t in (("light", "dark") if shown == "system" else (shown,))]
        state = ring_state(box, colours)
        # Proof that focus is on this control: its ring, or (a radio is checked by the arrow) the accent dot in it.
        reached = state if state == "yes" else dot_now(box, colours)
        path = os.path.join(out_dir, f"{theme}-{group}-{n}.png")
        shot(path, width, height)
        print(f"shot {path} ring={state if verified else 'unknown'} reached={reached if verified else 'unknown'}", flush=True)

    # The focus lands on the checked theme radio (the saved choice, System by default): go back up to the first option.
    for _ in range(start - 1):  # start is the 1-based index: 0 is falsy for wait_until
        key(KEY_NAMES["up"])
        time.sleep(0.3)

    for n, index in enumerate(path_, 1):
        if n > 1:
            key(KEY_NAMES["down"] if index > path_[n - 2] else KEY_NAMES["up"])
            time.sleep(0.3)
        shown = THEMES[index]  # System: the desktop scheme decides, so snap accepts the Light and the Dark accent
        # A theme the sidebar does not show (not repainted in time) leaves the ring colours unknown: NOT-VERIFIED, not FAIL.
        painted = index == 0 or bool(wait_until(lambda: observed_theme(height) == THEMES[index], 2.0))
        snap("theme", n, option_box("theme", index), 0, painted)
    observed = observed_theme(height)
    print(f"theme_observed={observed}")
    switched = observed == theme
    shown = theme if switched else (observed or "light")  # the colours really on screen follow what the sidebar shows
    for group, count in (("accent", len(ACCENTS)), ("backdrop", len(BACKDROPS))):
        key(KEY_NAMES["tab"])
        # Tab lands on the checked radio (the saved choice): find it, go up to the first option, then walk down.
        ring = [accent_rgb(shown, 0 if group == "accent" else len(ACCENTS) - 1)]
        landed = wait_until(lambda: next((i + 1 for i in range(count) if ring_now(option_box(group, i), ring) == "yes"), None), 3.0)
        for _ in range((landed or 1) - 1):
            key(KEY_NAMES["up"])
            time.sleep(0.3)
        for index in range(count):
            if index:
                key(KEY_NAMES["down"])
                time.sleep(0.3)
            snap(group, index + 1, option_box(group, index), index if group == "accent" else len(ACCENTS) - 1, switched)
    key(KEY_NAMES["tab"])
    snap("card", 1, option_box("card", 0), 4, switched)  # Accent is Orange here: the accent group ended on its last option
    # Space toggles the card (on at start): the checkbox must lose its accent. No page is loaded in this walk, so the margin
    # (window background around a page) shows the same pixels either way: the layout effect is not observed here.
    # Only a card seen on before Space can be seen toggled: a card that started off would also read "no" afterwards.
    was_on = dot_now(option_box("card", 0), [accent_rgb(shown, 4)]) == "yes"
    key(KEY_NAMES["space"])
    flipped = was_on and wait_until(lambda: dot_now(option_box("card", 0), [accent_rgb(shown, 4)]) == "no", 3.0)
    print(f"card_toggled={'yes' if flipped else 'no'}", flush=True)

    # The close button comes before the groups in the document: Shift+Tab from the card reaches it in 4 presses.
    reached = False
    for _ in range(TAB_LIMIT):
        key_with((SHIFT,), KEY_NAMES["tab"])
        if ring_state(APPEARANCE_CLOSE_BOX, [accent_rgb(shown, 4)], timeout=0.3) == "yes":
            reached = True
            break
    print(f"close_reached={'yes' if reached else 'no'}", flush=True)  # the scenario tells FAIL (no) from a walk that died earlier
    if not reached:
        sys.exit(f"appearance-walk: the close button was not reached within {TAB_LIMIT} Shift+Tab presses")
    key(KEY_NAMES["enter"])
    print(f"closed_focus_on_opener={ring_state(APPEARANCE_OPEN_BOX, [accent_rgb(shown, 4)], timeout=3.0)}")
    key(KEY_NAMES["enter"])
    print(f"reopened={ring_state(option_box('theme', THEMES.index(theme)), [accent_rgb(shown, 4)], timeout=5.0)}")


# Chrome cues (story #1001). Positions measured on an 800x600 window, AI panel open, one tab.
CUE_SELECT_FACE = (500, 21)  # inside the closed #ai-provider, off its border and text
CUE_POPUP_AREA = (305, 36, 316, 160)  # where the popup list is drawn under the select
CUE_OPTION = (306, 72)  # window position of an option row: x is its left edge (indicator column); mid-row, clear of the checked row's accent down to y=58
CUE_BUTTON = (365, 570)  # centre of an enabled button of the panel
CUE_BUTTON_BORDER = (305, 570)  # a pixel of that button's border, on its left edge


def hex_pixel(x, y):
    c = pixel(x, y)
    return "none" if c < 0 else f"#{c:06x}"


def move_root(x, y):
    xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
    x11.XFlush(display)


def hover(x, y):
    """Pointer to (x, y) of the window, with a 1 px nudge first so the engine sees a motion into the spot."""
    move_root(ORIGIN[0] + x + 1, ORIGIN[1] + y)
    time.sleep(0.1)
    move_root(ORIGIN[0] + x, ORIGIN[1] + y)
    time.sleep(0.5)


def wait_drawn(height, who):
    """Waits for the shell's `interface shown` line (layout done), then reads the theme on screen. Returns it."""
    expect_line("shown", timeout=20.0, prefix="interface ", who=who)
    return wait_until(lambda: observed_theme(height), 5.0, f"{who}: the interface theme was not readable after `interface shown`")


def open_appearance(height, who):
    """Tab to #appearance-open and Enter. Returns (theme shown before, 1-based index of the focused theme radio, Tab presses to the opener)."""
    # the sidebar colour, not the #fff active row: Sage has no #fff row, the check would match a button face
    shown = wait_drawn(height, who)
    for tabs in range(1, TAB_LIMIT + 1):
        key(KEY_NAMES["tab"])
        if ring_state(APPEARANCE_OPEN_BOX, [accent_rgb(shown, 0)], timeout=0.3) == "yes":
            break
    else:
        sys.exit(f"{who}: #appearance-open not reached within {TAB_LIMIT} Tab presses")
    key(KEY_NAMES["enter"])
    focused = lambda: next((i + 1 for i in range(len(THEMES)) if ring_now(option_box("theme", i), [accent_rgb(shown, 0)]) == "yes"), None)
    start = wait_until(focused, 5.0)  # 1-based: 0 would be falsy
    if not start:
        sys.exit(f"{who}: the section did not open with the focus on a theme radio")
    return shown, start, tabs


def appearance_compact(height):
    """Opens the Appearance section, Tabs to #appearance-compact (focus ring, at most TAB_LIMIT presses) and presses Space."""
    shown, _, _ = open_appearance(height, "appearance-compact")
    box, accent = COMPACT_BOX, [accent_rgb(shown, 0)]
    for _ in range(TAB_LIMIT):
        key(KEY_NAMES["tab"])
        if ring_state(box, accent, timeout=0.3) == "yes":
            # Space hides the chrome, the panel with it: the toggle is read on the page layout by the caller, not on the box.
            key(KEY_NAMES["space"])
            return
    sys.exit(f"appearance-compact: #appearance-compact not reached within {TAB_LIMIT} Tab presses")


def appearance_live(height):
    """From the focused theme radio: four Tabs (accent, background, card, compact), one more to the checked Density radio,
    Down selects Dense, Shift+Tab back to the checkbox, Space. Blind past the opener: the checkbox ring moves with the panel's
    notices, so the result is read from the stored appearance by the caller."""
    open_appearance(height, "appearance-live")
    for _ in range(5):
        key(KEY_NAMES["tab"])
    time.sleep(0.3)  # the focus has reached the radio (and the panel has scrolled) before the arrow
    key(KEY_NAMES["down"])
    time.sleep(0.5)  # the change is stored before the focus moves on
    key_with((SHIFT,), KEY_NAMES["tab"])
    time.sleep(0.3)  # the focus is back on the checkbox before Space
    key(KEY_NAMES["space"])


def choose_theme(theme, height):
    """Tab to #appearance-open, Enter, arrow to THEME, Shift+Tab to the close button, Enter. Returns the theme observed after."""
    shown, start, _ = open_appearance(height, "cue-shots")
    wanted = THEMES.index(theme)
    for _ in range(abs(wanted - (start - 1))):
        key(KEY_NAMES["down"] if wanted > start - 1 else KEY_NAMES["up"])
        time.sleep(0.3)
    observed = wait_until(lambda: observed_theme(height) == theme and theme, 3.0) or observed_theme(height)
    for _ in range(TAB_LIMIT):  # the close button comes before the groups in the document
        key_with((SHIFT,), KEY_NAMES["tab"])
        if ring_state(APPEARANCE_CLOSE_BOX, [accent_rgb(theme, 0)], timeout=0.3) == "yes":
            key(KEY_NAMES["enter"])
            break
    else:
        sys.exit(f"cue-shots: the close button was not reached within {TAB_LIMIT} Shift+Tab presses")
    time.sleep(0.5)
    return observed


def margin_probe(width):
    """Window background in the top card margin, right of the interface column (never covered by a view)."""
    return (CHROME_WIDTH + (width - CHROME_WIDTH) // 2, 4)


def theme_switch(count, width, height):
    """COUNT switches Light <-> Dark by arrow key from the Appearance section (story #945). Per switch, the time from the key
    to the new sidebar colour (chrome class) and to a changed margin pixel (window background repainted), in ms; `none` when
    not seen within 2 s. The key's XTest delivery is inside the time: an upper bound of the UI message to paint time."""
    shown, start, _ = open_appearance(height, "theme-switch")
    if shown != "light" or start != THEMES.index("light") + 1:
        sys.exit(f"theme-switch: start from the stored Light theme, got shown={shown} focus={start}")
    for n in range(1, count + 1):
        going = "dark" if n % 2 else "light"
        before = pixel(*margin_probe(width))
        t0 = time.monotonic()
        key(KEY_NAMES["down"] if going == "dark" else KEY_NAMES["up"])
        seen = {}
        while time.monotonic() - t0 < 2.0 and len(seen) < 2:
            if "chrome" not in seen and observed_theme(height) == going:
                seen["chrome"] = time.monotonic() - t0
            if "margin" not in seen and pixel(*margin_probe(width)) != before:
                seen["margin"] = time.monotonic() - t0
            time.sleep(0.001)  # no core spin inside the timed window
        show = lambda k: f"{seen[k] * 1000:.1f}" if k in seen else "none"
        print(f"switch {n} to={going} chrome_ms={show('chrome')} margin_ms={show('margin')}", flush=True)
        time.sleep(0.3)  # settle: the next switch starts from a repainted window


def theme_pick(themes, height):
    """Choose each of THEMES in turn by arrow key (strace scenario: several theme changes in one run)."""
    shown, start, _ = open_appearance(height, "theme-pick")
    at = start - 1
    for theme in themes:
        wanted = THEMES.index(theme)
        for _ in range(abs(wanted - at)):
            key(KEY_NAMES["down"] if wanted > at else KEY_NAMES["up"])
            time.sleep(0.3)
        at = wanted
        resolved = "light" if theme == "system" else theme  # System follows the desktop scheme (Light in scheme-e2e until the portal change)
        # Poll: the first read, 0.5 s after the key, can miss the repaint under strace -f.
        seen = wait_until(lambda: observed_theme(height) == resolved and resolved, 3.0) or observed_theme(height)
        print(f"picked {theme} sidebar={seen}", flush=True)


def cue_shots(out_dir, theme, width, height):
    if theme not in THEMES[1:]:
        sys.exit(f"cue-shots: THEME must be one of {', '.join(THEMES[1:])}, got {theme!r}")
    os.makedirs(out_dir, exist_ok=True)
    print(f"theme_observed={choose_theme(theme, height)}", flush=True)
    before = region_bytes(AI_MESSAGES)
    since = log_size()
    click(AI_OPEN_X, ai_button_y(height, "cue-shots"))
    # The shell lines prove the click opened the panel; PANEL_DRAWN is not used: it reads dark text, the Dark themes draw light text.
    expect_line("open", since=since)
    expect_line("shown", since=since, prefix="ai panel ")
    # The shell line proves the layout, not the paint (X gets it later): wait for the message list to change before reading pixels.
    panel = wait_until(lambda: region_bytes(AI_MESSAGES) not in (None, before), 5.0)
    print(f"panel_observed={'yes' if panel else 'no'}", flush=True)
    print(f"select_face_pixel={hex_pixel(*CUE_SELECT_FACE)}", flush=True)
    shot(os.path.join(out_dir, f"{theme}-select-closed.png"), width, height)
    closed = region_bytes(CUE_POPUP_AREA)
    click(*AI_SELECT)
    opened = wait_until(lambda: region_bytes(CUE_POPUP_AREA) != closed, 3.0)
    print(f"popup_observed={'yes' if opened else 'no'}", flush=True)
    settled = stable_hash(lambda: region_bytes(CUE_POPUP_AREA), 3.0, msg=None)  # the popup animates: rest pixel only once two reads agree
    print(f"popup_settled={'yes' if settled else 'no'}", flush=True)
    print(f"option_rest_pixel={hex_pixel(*CUE_OPTION)}", flush=True)  # before the pointer arrives: the probe must change
    hover(*CUE_OPTION)
    print(f"option_hover_pixel={hex_pixel(*CUE_OPTION)}", flush=True)
    shot(os.path.join(out_dir, f"{theme}-option-hover.png"), width, height)
    key(KEY_NAMES["escape"])
    time.sleep(0.5)
    print(f"button_rest_pixel={hex_pixel(*CUE_BUTTON_BORDER)}", flush=True)
    hover(*CUE_BUTTON)
    print(f"button_hover_pixel={hex_pixel(*CUE_BUTTON_BORDER)}", flush=True)
    shot(os.path.join(out_dir, f"{theme}-button-hover.png"), width, height)


def keys_view_check(row):
    """`configured=yes|no field_text=yes|no` of the provider row of the open keys view."""
    dy = row * KEYS_ROW_STEP
    probe = lambda r: "yes" if region_has((r[0], r[1] + dy, r[2], r[3]), text_dark) else "no"
    return f"configured={probe(KEYS_REMOVE_AREA)} field_text={probe(KEYS_FIELD_AREA)}"


def parse_origin(text):
    """VIGIE_ORIGIN "X Y": the client origin when the window manager's frame shifts the window origin (wm_focus_scenario.sh); None when unset."""
    if not text:
        return None
    try:
        x, y = (int(v) for v in text.split())
    except ValueError:
        sys.stderr.write(f'usage: VIGIE_ORIGIN="X Y" (two integers), got {text!r}\n')
        sys.exit(2)
    return x, y


def main():
    global ORIGIN
    if sys.argv[1:2] == ["marker-color"]:
        print(f"#{MARKER_COLOR:06x}")
        return
    if sys.argv[1:2] == ["sidebar-colour"]:
        theme = sys.argv[2] if len(sys.argv) > 2 else ""
        found = [f"#{c:06x}" for c, name in SIDEBAR_BG.items() if name == theme]
        if not found:
            sys.exit(f"sidebar-colour: unknown theme {theme!r}, want one of {sorted(SIDEBAR_BG.values())}")
        print(found[0])
        return
    if sys.argv[1:2] == ["accent-colour"]:
        theme = sys.argv[2] if len(sys.argv) > 2 else ""
        if theme not in SIDEBAR_BG.values():
            sys.exit(f"accent-colour: unknown theme {theme!r}, want one of {sorted(SIDEBAR_BG.values())}")
        print(f"#{accent_rgb(theme, 0):06x}")  # Blue, the default accent
        return
    origin = parse_origin(os.environ.get("VIGIE_ORIGIN"))
    geometry = window_geometry()
    x, y = geometry[:2]
    width, height = client_size(geometry, origin)
    ORIGIN = (x, y) if origin is None else origin
    page = (CHROME_WIDTH + (width - CHROME_WIDTH) // 2, height // 2)
    cmd = sys.argv[1]
    if cmd == "probe":
        print(*active_row(height))
    elif cmd == "probe-stable":  # one process, stable_read: the row counts once two reads agree and one tab shows (fresh_row of measure-scenarios.sh)
        top_bottom = stable_read(height, "probe-stable", probe_judge, PROBE_STABLE_TIMEOUT)
        print((top_bottom[0] + top_bottom[1]) // 2, top_bottom[1])
    elif cmd == "open":
        print(*open_tabs(int(sys.argv[2]), height))
    elif cmd == "switch":
        count, switches = int(sys.argv[2]), int(sys.argv[3])
        if not wait_pixel(*page, PAGE_COLOR):
            sys.exit(f"center pixel {pixel(*page):06x} is not the page color {PAGE_COLOR:06x}")
        rows = open_tabs(count, height)
        blank = pixel(*page)
        if blank == PAGE_COLOR:
            sys.exit("page vide et page de couleur indiscernables")
        print(f"couleur_page={PAGE_COLOR:06x} couleur_vide={blank:06x}", file=sys.stderr)
        click(150, rows[0])  # départ sur l'onglet 1 : la première bascule part d'un état connu
        if not wait_pixel(*page, PAGE_COLOR):
            sys.exit("retour à l'onglet 1 : page de couleur jamais affichée")
        time.sleep(0.3)
        target = 0
        for _ in range(switches):
            target = count - 1 if target == 0 else 0
            expected = PAGE_COLOR if target == 0 else blank
            click(150, rows[target])
            t0 = time.monotonic()
            if not wait_pixel(*page, expected):
                sys.exit("pixel attendu jamais atteint")
            # page : le pixel coloré n'apparaît qu'après show(). vide : le noir apparaît dès hide(), borne basse.
            print(f"{'page' if target == 0 else 'vide'} {(time.monotonic() - t0) * 1000:.2f}")
            time.sleep(0.3)
    elif cmd == "typing":
        wait_row(height, None)  # interface dessinée
        click(*ADDRESS_FIELD)
        time.sleep(0.5)
        end = time.monotonic() + float(sys.argv[2])
        while time.monotonic() < end:
            for text in TEXTS:
                clear_field()
                type_text(text)
                mark_driven()
    elif cmd == "history":
        wait_row(height, None)  # interface dessinée
        click(44, 140)  # « Historique » : sous « Nouvel onglet » (un onglet)
        time.sleep(1)
        type_text("filler 999")
        time.sleep(1)
        click(250, 134)  # « Supprimer » de la première ligne
        time.sleep(1)
        click(150, 549)  # « Tout effacer » (10 lignes restantes) : demande la confirmation
        time.sleep(0.3)
        click(150, 549)  # « Confirmer l'effacement »
        time.sleep(1)
        click(244, 76)  # « Fermer »
        time.sleep(1)
        mark_driven()
    elif cmd == "layout":
        failure = layout_failure(int(sys.argv[2]), int(sys.argv[3]))
        if failure:
            sys.exit(f"layout: {failure}")
    elif cmd == "sidebar-pixel":
        print(hex_pixel(*sidebar_probe(height)))
    elif cmd == "shot":
        shot(sys.argv[2], width, height)
    elif cmd == "click":
        click_root(int(sys.argv[2]), int(sys.argv[3]))  # root coordinates: may target another window
        time.sleep(1)
    elif cmd == "keys-open":
        time.sleep(1)  # no wait_row: with no active white tab (keychain absent) it would fail
        click(*keys_open_xy(height))
        time.sleep(1)
        mark_driven()
    elif cmd == "keys-set":
        keys_set(int(sys.argv[2]), sys.argv[3])
        mark_driven()
    elif cmd == "keys-view-check":
        print(keys_view_check(int(sys.argv[2])))
    elif cmd == "keys-remove":
        keys_remove(int(sys.argv[2]))
        mark_driven()
    elif cmd == "keys-cycle":
        # Opens the view, then runs save, replace, remove cycles (OpenAI row) for SECONDS.
        time.sleep(1)
        click(*keys_open_xy(height))
        time.sleep(1)
        end = time.monotonic() + float(sys.argv[2])
        while time.monotonic() < end:
            for value in ("sk-vigie-cycle-one", "sk-vigie-cycle-two"):
                keys_set(1, value)
            keys_remove(1)
            mark_driven()
    elif cmd == "address":
        wait_row(height, None)  # interface drawn
        click(*ADDRESS_FIELD)
    elif cmd == "keys-open-xy":
        print(*keys_open_xy(height))  # single source for shell scenarios that click the tab themselves
    elif cmd == "keys-close":
        click(*KEYS_CLOSE)
        time.sleep(0.5)
    elif cmd == "ai-open":
        if sys.argv[2:] == ["any-theme"]:  # story #945: the active row is read in the Light palette, any theme shows the sidebar colour
            wait_drawn(height, "ai panel")
        else:
            wait_row(height, None, timeout=20.0, failure="ai panel: the interface was not drawn within 20 s")  # the first paint after the ready marker can be slow
        since = log_size()
        click(AI_OPEN_X, ai_button_y(height))
        expect_line("open", since=since)
        expect_line("shown", since=since, prefix="ai panel ")  # the line proves the layout (clicks hit-test the DOM); the paint reaches X asynchronously
        expect_state(PANEL_DRAWN)  # bounded poll: a single check missed 2/20 (16/20) and 1/20 under strace
        mark_driven()
    elif cmd == "ai-select":
        index = provider_index(sys.argv[2])  # refused before the first click
        since = log_size()
        click(*AI_SELECT)
        time.sleep(0.5)  # the list pops up: nothing observable before the keys
        for _ in range(index + 1):
            key(0xFF54)  # Down
            time.sleep(0.1)
        key(0xFF0D)
        expect_line(f"select {PROVIDERS[index]}", since=since)
        mark_driven()
    elif cmd == "ai-type":
        click(*AI_PROMPT)
        time.sleep(0.3)
        type_text(sys.argv[2])
        expect_state(FIELD_FILLED)
        mark_driven()
    elif cmd == "appearance-walk":
        appearance_walk(sys.argv[2], sys.argv[3], width, height)
        mark_driven()
    elif cmd == "appearance-compact":
        appearance_compact(height)
        mark_driven()
    elif cmd == "appearance-live":
        appearance_live(height)
        mark_driven()
    elif cmd == "theme-switch":
        theme_switch(int(sys.argv[2]), width, height)
        mark_driven()
    elif cmd == "theme-pick":
        theme_pick(sys.argv[2:], height)
        mark_driven()
    elif cmd == "cue-shots":
        cue_shots(sys.argv[2], sys.argv[3], width, height)
        mark_driven()
    elif cmd == "ai-key":
        # Keyboard only, no click: shows where the focus is (Enter in the field, Escape, Tab from the field reaches Send).
        # enter2: two Enters 30 ms apart (a double press).
        name = sys.argv[2]
        if name == "enter2":
            key(KEY_NAMES["enter"])
            time.sleep(0.03)
            key(KEY_NAMES["enter"])
        elif name == "shift-tab":
            key_with((SHIFT,), KEY_NAMES["tab"])
        elif name == "enter-repeat":
            repeat_key(KEY_NAMES["enter"], 1.0)
        elif name in KEY_NAMES:
            key(KEY_NAMES[name])
        else:
            sys.exit(f"ai-key: unknown key {name!r}; usage: ai-key {'|'.join(['enter2', 'shift-tab', 'enter-repeat', *KEY_NAMES])}")
        time.sleep(0.3)
        mark_driven()
    elif cmd == "ai-wait-panel":
        expect_state(PANEL_DRAWN, timeout=float(sys.argv[2]) if sys.argv[2:] else 5.0)  # no click: the panel opened by a key or a replay
        mark_driven()
    elif cmd == "ai-chord":
        chord_toggle()  # Ctrl+Shift+A, no wait for the interface: the scenario times it
        time.sleep(0.3)
        mark_driven()
    elif cmd == "ai-keys-text":
        # Types TEXT with no click, then exits 0 when the field shows it (focus is in the field) and 3 when it stays empty; any other code is a driver failure.
        type_text(sys.argv[2])
        # Polls up to 2 s: the paint reaches X asynchronously, and a field that stays empty is the expected answer of K3.
        sys.exit(0 if wait_state(FIELD_FILLED, timeout=2.0) else 3)
    elif cmd == "ai-send":
        expect_state(FIELD_FILLED)
        since = log_size()
        click(*AI_SEND)
        expect_line("send", since=since)
        mark_driven()
    elif cmd == "ai-stop-ms":
        if region_has(AI_STATUS, dark):
            sys.exit("ai-stop-ms: the status line already shows text: no send is streaming")
        click(*AI_STOP)
        t0 = time.monotonic()  # click() ends with XFlush
        wait_until(lambda: region_has(AI_STATUS, dark), 5.0, "ai-stop-ms: the status line shows nothing within 5 s of the click", interval=0)
        print(f"{(time.monotonic() - t0) * 1000:.1f}")
        mark_driven()
    elif cmd == "ai-echo-ms":
        def readable_columns():
            n = dark_columns(AI_FIELD)
            if n < 0:
                sys.exit("ai-echo-ms: cannot read the window pixels")
            return n

        count = int(sys.argv[2])
        click(*AI_PROMPT)
        time.sleep(0.3)
        for _ in range(count):
            before = readable_columns()
            key(ord("m"))  # a wide glyph: the caret alone (a thin bar) never adds ECHO_COLUMNS columns
            t0 = time.monotonic()
            wait_until(lambda: readable_columns() >= before + ECHO_COLUMNS, ECHO_GIVE_UP, interval=0.001)
            print(f"{(time.monotonic() - t0) * 1000:.1f}")  # a key with no echo prints the give-up bound: a lower bound, never under a limit below it
            time.sleep(0.25)
        mark_driven()
    elif cmd == "ai-frame-times":
        start = time.monotonic()
        end = start + float(sys.argv[2])
        last, step = region_bytes(AI_MESSAGES), 0
        if last is None:
            sys.exit("ai-frame-times: cannot read the window pixels")
        while time.monotonic() < end:
            if step % 20 == 0:  # a wheel step every ~20 captures
                wheel(AI_MESSAGES[0] + 50, AI_MESSAGES[1] + 50, 5 if (step // 20) % 2 == 0 else 4)
            step += 1
            now = region_bytes(AI_MESSAGES)
            if now is None:
                sys.exit("ai-frame-times: cannot read the window pixels")
            if now != last:
                last = now
                print(f"{(time.monotonic() - start) * 1000:.1f}")
            time.sleep(0.002)
        mark_driven()
    elif cmd == "ai-scroll-hold":
        # Story #802 AC2: while an answer streams, the list at the bottom follows it; after a wheel up over the list the view
        # must stay put. Prints `following=0|1 held=0|1`. Needs a stream long enough to scroll (stream-fast). No wheel back
        # down: the stream grows the list faster than a wheel step, so the bottom is never caught again at that rate.
        def capture():
            x, y, w, h = AI_MESSAGES
            raw = region_bytes((x, y, w - 16, h))  # without the scrollbar: its thumb shrinks as the answer grows
            if raw is None:
                sys.exit("ai-scroll-hold: cannot read the window pixels")
            return raw

        before = capture()
        time.sleep(1.0)
        following = before != capture()
        for _ in range(5):
            wheel(AI_MESSAGES[0] + 50, AI_MESSAGES[1] + 50, 4)
            time.sleep(0.05)
        time.sleep(0.5)
        before = capture()
        time.sleep(1.0)
        held = before == capture()
        print(f"following={int(following)} held={int(held)}")
        mark_driven()
    elif cmd == "ai-area":
        # Hash of the pixels of a region (story #759): `ai-area` = the message list, `ai-area address` = the address field. Equal hashes = same content.
        # shortcut: the cursor and the animations of the panel are not masked; a flaky hash reads as FAIL, never PASS, then fix the region.
        x, y, w, h = area_region(sys.argv[2:])

        def area_hash():
            raw = region_bytes((x, y, w, h))
            if raw is None:
                sys.exit("ai-area: cannot read the window pixels")
            return hashlib.sha256(raw).hexdigest()[:16]

        print(stable_hash(area_hash))
    elif cmd == "alive":
        # The window answers a tab switch: "New tab" adds a row and moves the active one; prints the ms it took
        # (the caller holds the limit; argv[2] = give-up seconds, default 5). Never drawn: exits non-zero (the drive failed).
        # Two clicks in a row that move nothing: prints "frozen" (the window, not the drive). One click that moves nothing is retried once;
        # a move after the retry cannot tell a lost click from a late one, so it prints "retried" (never a time: NOT-VERIFIED, not PASS).
        give_up = float(sys.argv[2]) if len(sys.argv) > 2 else 5.0
        first, bottom = wait_row(height, None, timeout=give_up)
        click(150, bottom + 20)
        t0 = time.monotonic()
        if wait_row(height, first, timeout=give_up, failure=None):
            print(f"{(time.monotonic() - t0) * 1000:.0f}")
        else:
            click(150, bottom + 20)
            print("retried" if wait_row(height, first, timeout=give_up, failure=None) else "frozen")
    elif cmd == "idle":
        wait_row(height, None)
        mark_driven()
    elif cmd == "search":
        wait_row(height, None)  # interface dessinée
        click(*ADDRESS_FIELD)
        time.sleep(0.5)
        type_text(sys.argv[2])
        key(0xFF0D)  # Return
        mark_driven()
    else:
        sys.exit(f"commande inconnue : {cmd}")


if __name__ == "__main__":
    main()
