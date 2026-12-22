# D-Bus contracts (session bus)

## `nashi-inputd` → `io.github.beratkaanakcan.Nashi.Input`

- Bus name: `io.github.beratkaanakcan.Nashi.Input`
- Object: `/io/github/beratkaanakcan/Nashi/Input`
- Interface: `io.github.beratkaanakcan.Nashi.Input1`

### Signals

| Signal | Args | When |
|---|---|---|
| `DragStarted` | — | Primary button held ≥ `drag_hold_ms` (default 120) **and** pointer moved ≥ `drag_move_px` (default 8, summed relative/abs motion) |
| `ChordStarted` | `s mode` (`convert`/`tools`/`actions`) | During a drag, a mapped modifier goes down (or is already held when the drag starts). Re-emitted with a new mode if the modifier changes |
| `ChordReleased` | — | The modifier is released while still dragging (UI keeps the overlay; user may still drop) |
| `ChordCancelled` | — | A key other than the modifiers went down while a modifier was held, after a wheel was shown in this drag: the modifier was part of a shortcut such as Alt+Tab. The UI hides an undropped overlay at once. Only with `ignore_shortcuts` |
| `WheelScrolled` | `i steps` | Mouse wheel notches (`REL_WHEEL`, positive = away from the user) during a drag in which a wheel was shown and not cancelled. The UI switches wheels: scrolling down → next mode (convert → tools → actions, wrapping) |
| `DragEnded` | — | Primary button released (any device) |

### Methods / properties

| Member | Type | Notes |
|---|---|---|
| `GetState()` | → `(b dragging, s mode)` | `mode` empty when no chord |
| `Reload()` | → `()` | Re-read config (also on `SIGHUP`). Returns `org.freedesktop.DBus.Error.Failed` and keeps the previous config when the file is invalid |
| `Enabled` | property `b`, read/write | When false, no signals (exception: switching it off mid-drag emits one final `DragEnded` so the UI never keeps a stuck overlay). Runtime only; `Reload()` resets it to the config value. Emits `PropertiesChanged` |
| `Version` | property `s` | crate version |

### Config `~/.config/nashi/inputd.toml`

```toml
enabled = true
drag_hold_ms = 120
drag_move_px = 8
chord_delay_ms = 150
ignore_shortcuts = true
[chords]
shift = "convert"
ctrl  = "tools"
alt   = "actions"
meta  = "none"
```

`[chords]` keys: `shift`, `ctrl`, `alt`, `meta` (Super/Windows key); values `"convert"`, `"tools"`, `"actions"` or `"none"`/`""` (unmapped). Keys left out keep the defaults above (`meta` is unmapped by default because KWin uses Meta+drag to move windows). `chord_delay_ms` (0..=2000): a modifier opens a wheel only after it has been held this long (a modifier already held that long when the drag starts counts at once), so a quick Alt+Tab never flashes the wheel. `ignore_shortcuts`: when any other key goes down, every modifier held at that moment counts as part of a shortcut and opens no wheel until it is released and pressed again (see `ChordCancelled`). The daemon only learns *that* some key went down, never which one; it is not stored or logged. Unknown keys make the file invalid. The Nashi app's Settings page rewrites this file (it keeps `enabled`, `drag_hold_ms`, `drag_move_px` and any comments it does not understand, writes all four chord keys, `chord_delay_ms` and `ignore_shortcuts`, renames a temp file into place) and then calls `Reload()`.

### Semantics (clients must handle)

- Several modifiers held: the most recently pressed one wins; releasing it falls back to the newest one still held. `ChordStarted` is re-emitted only when the mode changes, so it can arrive several times per drag.
- A drag may start without a chord; a chord may come and go during a drag.
- After `ChordCancelled` a new `ChordStarted` in the same drag shows the wheel again.
- `WheelScrolled` arrives only while a wheel is shown; clients may also switch modes themselves (arrows, keys) and must accept a later `ChordStarted` overriding that choice.
- `DragEnded` is emitted only after `DragStarted`, may arrive without a preceding `ChordReleased`, and is also emitted when the daemon is disabled or stopped mid-drag. Treat it as "hide the overlay unless a drop arrives".
- A press that never reaches the hold/move thresholds emits nothing.
- `GetState()` returns `(false, "")` when idle.

Devices: all evdev devices that report `BTN_LEFT` (mice, touchpads) or `KEY_LEFTSHIFT` (keyboards); hot-plug via inotify on `/dev/input`. Never grab devices (no `EVIOCGRAB`).

Touchpad tap-and-drag: the compositor (libinput) turns "tap, then touch again and move" into a button press, but evdev never reports `BTN_LEFT` for it. On touchpads (`BTN_TOUCH` + `BTN_TOOL_FINGER` + `ABS_X/Y`, not `INPUT_PROP_DIRECT`) the daemon therefore treats a single-finger tap (≤ 200 ms, ≤ ~2 mm of motion, no physical click, no `BTN_TOOL_DOUBLETAP`…) followed within 300 ms by a new touch as the primary button going down, and every finger lifting as it going up. The normal `drag_hold_ms` / `drag_move_px` thresholds still apply, so a plain double-tap (double click) emits nothing. A physical click during a tap-drag is merged into the same button (one down, one up).

## `nashi` app → `io.github.beratkaanakcan.Nashi`

- Object `/io/github/beratkaanakcan/Nashi`, interface `io.github.beratkaanakcan.Nashi1`
- `ShowWheel(as paths, s mode)` — show the wheel at the cursor for these files (`mode` may be empty → `convert`). Used by `nashi --wheel FILE…`, the Dolphin service menu and the global shortcut.
- `ShowWheelFromClipboard(s mode)` — files from the clipboard `text/uri-list`.
- `Activate()` — raise the Home window.
- The same object also implements the standard `org.freedesktop.Application` interface (`Activate(a{sv})`, `Open(as uris, a{sv})`, `ActivateAction`). `nashi FILE…` forwards to `Open` (opens Home with the files queued); both read the `activation-token` platform-data key so Wayland can raise the window. `Nashi1.Activate()` is kept for scripts but cannot pass a token.
- `nashi --wheel [--mode m]` with no files maps to `ShowWheelFromClipboard(mode)`.
- On Wayland the cursor position is unknown to clients, so `ShowWheel` centres the wheel on the primary screen.

### Additions (v0.2)

- `Download(s url)` — open the download dialog for this URL (http/https only).
- `DownloadClipboard()` — open the download dialog with the link from the clipboard (Wayland: the dialog takes focus and reads the clipboard then). Bound to `nashi --download-clipboard` and the `.desktop` action `DownloadClipboard`, so users can give it a global shortcut (default suggestion Ctrl+Shift+D) in System Settings → Shortcuts.
- `ToggleShelf()` / `AddToShelf(as paths)` — show/hide the Float shelf, or add files to it (shows it).
- `ShowWindowPlacer()` — open the window placement picker (`nashi --windows`, desktop action `PlaceWindow`, tray entry). Choosing a layout loads a short script into KWin (`org.kde.KWin` `/Scripting` `loadScript`, then the script's `run`) that moves the topmost normal window that is not Nashi's own: not minimised, not full screen, on the current virtual desktop. KDE Plasma only; elsewhere the picker says KWin was not found. Bind `nashi --windows` to a global shortcut in System Settings → Keyboard → Shortcuts.
- `ForegroundWindow(s app, s desktopFile, b fullScreen)` — the window in front: its `resourceClass`, its `desktopFileName` and whether it is full screen; empty names when there is none. Called by the `nashi-foreground` KWin script that the app loads into `org.kde.KWin` `/Scripting` while it runs (and again when KWin restarts) and unloads when it quits. The script calls the app's *unique* bus name, so it can never start Nashi. While a full-screen window or an app from the user's list is in front, the app ignores `ChordStarted`; Nashi's own windows and file managers are exempt from the full-screen rule. The names stay in memory and are not logged; only apps the user picks are saved. Without KWin nothing is paused.
