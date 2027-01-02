#!/usr/bin/env bash
# Compact-mode evidence (#1117, epic #1100, ADR-0017, ADR-0014 C3 method): the thresholds of the epic's measurement
# table, proven on the integrated vigie-shell under Xvfb + openbox. Every check is a named case that fails loudly and
# prints its figures as `EVIDENCE name key=value ...` lines (stdout) for the PR.
#   compact-evidence.sh                 all cases, on the release binary (built first)
#   ONLY=<case> compact-evidence.sh     one case
#   compact-evidence.sh --units         the committed unit and X11 checks behind the Dense and stored-file criteria
# Cases: chord-latency (< 100 ms), hover-latency (< 200 ms), hover-latency-reduced-motion (same, gtk-enable-animations
# = false), c3-keystrokes (24 of 24), view-allocation (0 px), hostile (card on), popup-keeps-chrome, dock-left-strut.
# The startup, memory and network figures come from measure-scenarios.sh (SEED_COMPACT=1 startup, SEED_COMPACT=1 memory --tabs 1, compact-net).
# Runs: LAT_RUNS (default 10) samples per latency check; every sample must be under the limit, median and max are printed.
# Reuses the helpers of wm_focus_scenario.sh (sourced, nothing runs from it).
source "$(dirname "$0")/wm_focus_scenario.sh"

LAT_RUNS=${LAT_RUNS:-10}
# Printed only when the case has not failed: a fixed pass value after a `fail` would mislead when copied.
evidence() { [ -e "${tmp:-}/failed.${case_name:-}" ] || echo "EVIDENCE $*"; }

# Page whose title logs every printable key its keydown handler sees (a chord key "S" would show) and its own size.
# The hostile page adds: the maximum z-index, a fullscreen request on load, on click and every 200 ms, and paint to all four edges.
HOSTILE_PAGE='<body style="margin:0;background:#aa2222">
<div style="position:fixed;inset:0;z-index:2147483647;background:#aa2222"></div>
<div style="position:fixed;left:0;top:0;bottom:0;width:300px;z-index:2147483646;background:#aa2222"></div>
<script>let log="";const fs=()=>{try{const p=document.documentElement.requestFullscreen();if(p&&p.catch)p.catch(()=>{})}catch(e){}};
function r(){document.title="in="+log+"|f="+document.hasFocus()}
addEventListener("keydown",e=>{if(e.key.length===1){log+=e.key;r()}});
addEventListener("click",fs);fs();setInterval(()=>{fs();r()},200);r()</script>'

# appearance_on: the stored appearance of the compact cases of this script: compact on, card ON (the criteria say so).
appearance_on() { store_appearance light blue tint true "$XDG_CONFIG_HOME" true; }
# run_ev NAME PAGE FUNC: a compact case, card on, on a fresh shell.
run_ev() {
  appearance_on; compact_case=1
  run_case "$@"
  compact_case=; card_off "$XDG_CONFIG_HOME"
}

# latency_verdict NAME LIMIT_MS MS...: prints median and max, fails when any sample reaches the limit.
latency_verdict() {
  local name=$1 limit=$2 sorted n median max; shift 2
  sorted=$(printf '%s\n' "$@" | sort -n); n=$#
  median=$(sed -n "$(((n + 1) / 2))p" <<<"$sorted"); max=$(tail -n1 <<<"$sorted")
  evidence "$name" "runs=$n" "first_ms=$1" "median_ms=$median" "max_ms=$max" "limit_ms=$limit" "samples_ms=$*"
  [ "$max" -lt "$limit" ] || fail "$name: max ${max} ms is not under ${limit} ms (samples: $*)"
}

c_chord_latency() { local hidden i ms list=()
  park_pointer; settle
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  for i in $(seq "$LAT_RUNS"); do
    ms=$(python3 -I "$here/compact_probe.py" chord $BAR_REGION) || { fail "no chrome pixel after the chord (run $i)"; return 1; }
    list+=("$ms")
    xin chord ctrl,shift s; await_back "$hidden" "the chord did not hide the chrome again (run $i)" || return 1
  done
  latency_verdict chord-latency 100 "${list[@]}"; }

c_hover_latency() { local hidden i ms list=()
  park_pointer; settle
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  for i in $(seq "$LAT_RUNS"); do
    ms=$(python3 -I "$here/compact_probe.py" move "$((ox + 1))" "$INPUT_Y" $BAR_REGION) || { fail "no chrome pixel on the edge (run $i)"; return 1; }
    list+=("$ms")
    park_pointer; await_back "$hidden" "the pointer back on the page did not hide the chrome (run $i)" || return 1
  done
  latency_verdict "${case_name}" 200 "${list[@]}"; }

# Reduced motion: GTK reads gtk-enable-animations from $XDG_CONFIG_HOME/gtk-3.0/settings.ini.
run_reduced() {
  mkdir -p "$XDG_CONFIG_HOME/gtk-3.0"
  printf '[Settings]\ngtk-enable-animations = false\n' >"$XDG_CONFIG_HOME/gtk-3.0/settings.ini"
  run_ev "$@"
  rm -f "$XDG_CONFIG_HOME/gtk-3.0/settings.ini"
}

# C3 reproduction (ADR-0014): click the chrome input, type abc, click the page input, type xyz, hide/show; 4 rounds.
# Page side: the page log must read xyz four times. Chrome side: after each round "abc" is complete in the bar (typed
# again over the selection it gives the same pixels; a lost key gives another set).
c_c3_keystrokes() { local round first second
  park_pointer; settle
  for round in 1 2 3 4; do
    xin chord ctrl,shift s; settle   # show: the chord focuses the chrome
    click "$BAR_X" "$BAR_Y" 0.05
    xin chord ctrl a; xin type abc; settle
    first=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
    xin chord ctrl a; xin type abc; settle
    second=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
    [ -n "$(comm -12 <(echo "$first") <(echo "$second"))" ] || fail "round $round: 'abc' did not fully reach the chrome input"
    click "$BLANK_X" "$BLANK_Y" 0.05   # the page view takes the click; the chrome hides
    await_focus true
    xin type xyz; settle
  done
  expect_input xyzxyzxyzxyz
  evidence c3-keystrokes rounds=4 page_keys=12 page_log="$(probe title)"; }

# Page view allocation: its innerWidth x innerHeight do not move on reveal or hide, by chord or by hover.
c_view_allocation() { local hidden base
  park_pointer; settle
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  base=$(page_size) && [ -n "$base" ] || { fail "the page reports no size: '$(probe title)'"; return 1; }
  check_size() { settle; [ "$(page_size)" = "$base" ] || fail "$1: page view $base -> $(page_size)"; }
  xin chord ctrl,shift s; await_change "$hidden" "the chord did not reveal" $BAR_REGION && check_size "chord reveal"
  xin chord ctrl,shift s; await_back "$hidden" "the chord did not hide" && check_size "chord hide"
  xin move "$((ox + 1))" "$INPUT_Y"; settle; expect_shown "$hidden" "hover did not reveal"; check_size "hover reveal"
  park_pointer; await_back "$hidden" "leaving the edge did not hide" && check_size "hover hide"
  evidence view-allocation size="$base" changes_px=0; }

# Hostile page, card on: the chrome's pixels, clicks and keys stay the chrome's; the page never sees the chord.
c_hostile() { local hidden size0
  size0=$(probe size) || { fail "no window size"; return 1; }
  click "$BLANK_X" "$BLANK_Y" 0.05; await_focus true   # page focus and a user gesture for its fullscreen attempts
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  xin chord ctrl,shift s
  await_change "$hidden" "the chord did not reveal the chrome over the hostile page" $BAR_REGION || return 1
  sleep 2   # the page retries its fullscreen request every 200 ms
  expect_shown "$hidden" "the hostile page covers the revealed chrome"
  [ "$(probe size)" = "$size0" ] || fail "the window size changed: $size0 -> $(probe size) (fullscreen attempt)"
  expect_input ""                                   # the page saw no Ctrl+Shift+S
  click "$BAR_X" "$BAR_Y" 0.05; bar_types           # the click reaches the chrome; the keys land in it
  expect_input ""                                   # ...and not in the page
  click "$BLANK_X" "$BLANK_Y" 0.05; await_focus true; xin type ab
  expect_input ab                                   # control: the page log works, so the empty logs above mean something
  evidence hostile chrome_pixels=chrome click_reaches_chrome=yes keys_stay_in_chrome=yes chord_seen_by_page=no; }

# Popup (#1162 point 4): the chrome stays shown while the pointer is on an open chrome popup. Only the context menu is
# measured: the chrome's only <select> is the AI panel's provider picker, and an open panel pins the chrome by itself
# (reveal.rs panel_pins_chrome), so that half holds by construction and is covered by c_reveal_picker, not here.
# The panel stays closed: the chrome is revealed by the chord, the menu is opened on the address field, and the pointer
# moves onto the menu where it lies below the chrome's bar, over the page side.
c_popup_keeps_chrome() { local hidden before menu
  park_pointer
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  xin chord ctrl,shift s
  await_change "$hidden" "the chord did not reveal the chrome" $BAR_REGION || return 1
  menu="$((ox + 20)) $((oy + 30)) 260 200"
  before=$(digests $menu) || { fail "pixel probe failed"; return 1; }
  xin rclick "$BAR_X" "$BAR_Y"
  await_change "$before" "the context menu did not open" $menu || return 1
  xin move "$((ox + 100))" "$((oy + 200))"; settle   # onto the menu, below the bar
  expect_shown "$hidden" "the chrome hid while the pointer was on the context menu"
  evidence popup-keeps-chrome context_menu=shown select=by-construction-not-measured; }

# Dock (#1162 point 5): openbox, Vigie maximized, a dock at x = 0 with a left strut. Records whether hover reveals; the
# chord must reveal in that setup. The real KWin desktop is not verified here.
c_dock_left_strut() { local hidden hover=yes
  python3 -I "$here/dock_window.py" dock 40 & dock_pid=$!
  trap 'kill "$dock_pid" 2>/dev/null || true' EXIT
  sleep 1
  python3 -I "$here/dock_window.py" maximize || { fail "no Vigie window to maximize"; return 1; }
  settle
  origin=$(probe origin) && read -r ox oy <<<"$origin" && [ -n "${oy:-}" ] || { fail "cannot read the window origin"; return 1; }
  [ "$ox" -ge 40 ] || { fail "the window starts at x=$ox: the dock strut was not honoured"; return 1; }
  set_regions
  park_pointer; settle
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  xin move 1 "$INPUT_Y"; settle
  [ -z "$(comm -12 <(echo "$hidden") <(digests $BAR_REGION))" ] || hover=no
  park_pointer; await_back "$hidden" "the chrome did not hide after the pointer left the edge" || return 1
  xin chord ctrl,shift s
  await_change "$hidden" "the chord did not reveal the chrome with a dock at x = 0" $BAR_REGION
  evidence dock-left-strut window_x="$ox" hover_reveals="$hover" chord_reveals=yes kwin=not-verified; }

run_all() {
  local rc=0
  setup_run
  printf '%s' "$HOSTILE_PAGE" >"$site/hostile.html"
  if ! compgen -G "$tmp/failed.*" >/dev/null; then
    run_ev       chord-latency                 probe.html c_chord_latency
    run_ev       hover-latency                 probe.html c_hover_latency
    run_reduced  hover-latency-reduced-motion  probe.html c_hover_latency
    run_ev       c3-keystrokes                 keys.html  c_c3_keystrokes
    run_ev       view-allocation               size.html  c_view_allocation
    run_ev       hostile                       hostile.html c_hostile
    run_ev       popup-keeps-chrome            probe.html c_popup_keeps_chrome
    run_ev       dock-left-strut               probe.html c_dock_left_strut
  fi
  compgen -G "$tmp/failed.*" >/dev/null && rc=1
  return "$rc"
}

# units: Dense and the stored file, by the tests that already pin them (each command is printed, each must pass).
run_units() {
  local c
  unit() { echo "UNIT $*"; "$@" || { echo "FAIL [units]: $*" >&2; units_failed=1; }; }
  units_failed=0
  # 24 x 24 target in both densities under every theme (#1113).
  VIGIE_REQUIRE_X11=1 VIGIE_X11_ONLY=density unit xvfb-run -a cargo test -p vigie-adapter-wry --test x11 --locked
  # Contrast cross-product of every theme and accent, declared pairs and the pairs the chrome draws (ADR-0016 section 2).
  unit cargo test -p vigie-app --locked -- all_declared_pairs_pass text_pairs_need_at_least_4_5_in_every_theme
  unit cargo test -p vigie-adapter-wry --locked --lib -- declared_pairs_pass every_pair_the_chrome_draws_is_declared_in_every_theme_and_accent dense_block_declares_only_the_four_space_properties
  # A file without the new keys: compact off, Standard, bytes and mtime unchanged (ADR-0017 section 1).
  unit cargo test -p vigie-adapter-config --locked -- old_file_loads_with_defaults_and_is_not_rewritten
  return "$units_failed"
}

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
if [ "${1:-}" = --inner ]; then
  run_all
elif [ "${1:-}" = --units ]; then
  run_units
else
  export VIGIE_BIN=${VIGIE_BIN:-target/release/vigie-shell}
  cargo build --release -p vigie-shell --locked
  xvfb-run -a dbus-run-session -- "$self" --inner
fi
