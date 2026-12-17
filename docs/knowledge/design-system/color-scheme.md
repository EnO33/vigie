# Design system — reading the OS colour scheme on X11 (story #929, epic #927, ADR-0016 §6)

Research, no product code. Throwaway prototype: branch `spike/927-color-scheme`, SHA **`2710d442f3ac2b943efc1b6826d7f497187d3539`**
(never merged; `spike/color/src/main.rs`). Machine: `gtk 0.19.0` (GTK 3.24.49, `pkg-config --modversion gtk+-3.0`), `zbus =5.19.0`,
Xvfb :77 1280x800x24, `dbus-run-session` as the private bus. Built with `cargo build --offline` in `spike/color`.

## Verdict

| Question | Answer |
|---|---|
| 1. Portal through `zbus` 5.19.0 | **Works.** `ReadOne` then `SettingChanged`. Features `blocking-api` + `async-io` (the keyring already enables both). |
| 2. GTK `Settings` | Under Xvfb: `gtk-theme-name=Some("Adwaita") prefer-dark=false`. Not the OS preference. `notify::gtk-theme-name` on a real change: **not verified** (no XSETTINGS daemon here). |
| 3. `ashpd` | **Not needed**, not measured. |
| 4. No portal | Typed error, `light`, failure in 0.7 ms (no bus) / 2.3 ms (bus, no portal); bound 50 ms by `recv_timeout`. |
| 5. Harness | `dbus-daemon` present (`/usr/bin/dbus-daemon`). A fake portal served by `zbus` on a private bus works. |
| 6. strace | 0 `AF_INET`/`AF_INET6`, only `AF_UNIX`. |

## Commands and output

Fake portal answering `1`, then emitting `SettingChanged` with `2` after 4 s:

```
dbus-run-session -- bash -c "$B fake 1 & sleep 1; strace -f -e trace=connect -o /tmp/st.txt timeout 9 $B portal; grep -c AF_INET /tmp/st.txt; grep -c AF_UNIX /tmp/st.txt"
fake portal up, color-scheme=1
dark (read in 10.1193ms)
fake emitted SettingChanged -> 2
light (SettingChanged, no restart)
0
2
```

Bus without portal and no bus at all:

```
dbus-run-session -- $B portal
error Unavailable(call): org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.portal.Desktop was not provided by any .service files -> light (after 2.3466ms)
env -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR=/nonexistent $B portal
error Unavailable(connect): Failed to connect to address `unix:path=/nonexistent/bus`: No such file or directory (os error 2) -> light (after 694.8µs)
```

GTK: `DISPLAY=:77 $B gtk` → `gtk-theme-name=Some("Adwaita") prefer-dark=false`.

## Notes and limits

- strace window: the 30 s of the issue was **not** run; the client ran about 9 s under `strace -f -e trace=connect` (0 inet, 2 `AF_UNIX`).
  Positive control: `python3` connecting to `127.0.0.1:9` under the same strace gives 1 `AF_INET` line.
- `cargo tree`: not run on a product crate; the claim "no new crate" rests on the feature set equalling the keyring's
  (`cargo tree -i zbus -e features` shows `blocking-api` and `async-io` already enabled). Verify in the adapter story.
- `Timeout` is by construction (`recv_timeout`); no run made the bus answer slowly.
- Real desktop (GNOME/KDE portal backends), Wayland, signal on a real settings change: not verified.
- The prototype's follow loop blocks a thread forever; the product needs a way to stop it.
