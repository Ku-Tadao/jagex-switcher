# Rewrite plan: Rust + GPUI

**Written:** 2026-11-30

Goal: replace the C# / Avalonia app with a native Rust app on GPUI with the same features, the same vault format, and a faster, smaller binary. The C# app stays in the repo and keeps shipping until the Rust app reaches parity.

---

## Stack

| Concern | Choice | Notes |
|---|---|---|
| UI | `gpui-kit` (Longbridge, v0.12) | Bundles a matching GPUI and the styled components: input, dialog, list, notification, menu, kbd, switch, progress, theme. Pin the exact version; GPUI is pre-1.0. |
| Win32 | `windows` crate | DPAPI (`CryptProtectData` / `CryptUnprotectData`), single-instance mutex, `MessageBoxW`, process snapshot, high contrast (`SystemParametersInfoW`, `GetSysColor`). |
| JSON | `serde`, `serde_json` | Keep RuneLite `settings.json` as `serde_json::Value` so unknown keys survive. |
| HTTP | `tiny_http` (pair server), `ureq` + rustls (pair client, cloudflared download) | Blocking on worker threads. No tokio. |
| Random / encoding | `getrandom`, `base64` | Constant-time code compare is a few lines; no extra crate. |
| Icon / version info | `embed-resource` or `winresource` | Reuse `Assets/app.ico`. |

No regex crate: profile names and pair codes are checked by hand.

## Layout

One crate, next to the current app until cutover:

```text
rust/
  Cargo.toml
  build.rs            # icon + version resource
  assets/             # landscape.jpg, mark.png, app.ico
  src/
    main.rs           # single instance, --self-check, window
    vault.rs          # profiles.json, credentials, DPAPI, JX parsing
    runelite.rs       # settings.json capture flag, launching, process checks
    pair.rs           # send (server + cloudflared) and receive
    ui/               # sidebar, stage, dialogs, theme
```

Split `vault`, `runelite` and `pair` into a separate crate only if testing them without GPUI turns out to be slow.

---

## Compatibility rules (do not break existing users)

- Vault stays at `%APPDATA%\jagex-account-switcher\`, with the same files: `profiles.json`, `credentials\<name>.properties`, `tools\cloudflared.exe`, `ui-theme.txt`.
- `profiles.json` schema unchanged: `{ "profiles": { name: { displayName, importedAt, lastPlayedAt } } }`, ISO-8601 timestamps, keys case-insensitive, written sorted and atomically (`.tmp` + rename).
- Credential files: `JagexSwitcher-DPAPI:v1\n` + base64 of DPAPI (CurrentUser, no entropy). Still read old plaintext files.
- Pair protocol unchanged so a Rust PC and a C# PC can transfer to each other: `POST /pair` with `{"code":"…"}`, response `{profileName, displayName, credentials}`.
- RuneLite capture flag: `--insecure-write-credentials` in `clientArguments`; ensure `jvmArguments` exists.

---

## Phases

### 0. Spike (go / no-go)

A throwaway window that proves GPUI can do the hard visual parts on Windows:

1. Custom title bar over the artwork, with working drag, min/max/close and snap.
2. `landscape.jpg` cover-fitted, anchored top-right, with the two gradient overlays.
3. Text input with placeholder, focus ring and selection.
4. Modal dialog over a dimmed workspace with enter animation (fade + 14px slide, 220ms ease-out).
5. Release build: measure exe size, cold start to first frame, idle RAM. Compare with the current C# build.

**Gate:** if 1–4 work and the numbers beat the C# build, continue. Backdrop blur (the C# app blurs the workspace behind dialogs) may not exist in GPUI. A darker scrim is an acceptable substitute.

### 1. Core port (`vault.rs`, `runelite.rs`)

Port `SwitcherService` minus pairing, with unit tests that mirror `SelfCheck`:

- JX parsing: only `JX_` lines, split on first `=`, values may contain `=`, required keys `JX_DISPLAY_NAME`, `JX_SESSION_ID`, `JX_CHARACTER_ID`, `JX_ACCESS_TOKEN`, `JX_REFRESH_TOKEN`.
- Name rules: `[A-Za-z0-9_-]+`; resolve strips other characters, falls back to `Profile`, suffixes `_2`, `_3`… case-insensitively.
- Import, add-account completion (import → capture off → delete live file), play (env vars, `lastPlayedAt`), rename (including case-only rename via temp file), remove, forget all.
- Credential status: `Ready` / `Missing credentials` / `Unreadable credentials`.
- Process checks for `JagexLauncher`, `RuneLite`, `osclient`.
- **Interop test:** a vault written by the C# app must load and play from the Rust core, and the reverse.

### 2. Pair transfer (`pair.rs`)

- Sender: free loopback port, one-use server, cloudflared (next to exe, then cached, else download to `.download` and rename), parse `https://*.trycloudflare.com` from stdout/stderr within 30s.
- Limits to keep: 8-digit code from a CSPRNG, constant-time compare, body 1–2048 bytes, 750ms delay on a wrong code, close after 5 wrong codes, 15-minute expiry, close after one success, kill the cloudflared process tree on close.
- Receiver: https only (http allowed for loopback), 20s timeout, error body shown as the message.
- **Interop test:** Rust → C# and C# → Rust transfers.

### 3. Main window

- Sidebar (312px): brand, "Profiles" + count, search with Ctrl F hint, profile list (gradient initial avatar, ready dot, name, subtitle, last played), empty / no-match text, Add account, Transfer, Settings.
- Stage: artwork, capture badge, status pill, character name (46px), profile / last played / saved, Play (Enter hint), Capture again (instead of Play when not ready, next to it when the session expired), Manage. Welcome panel when there are no profiles.
- Toast (5s, fades, top over artwork, above an open dialog), top busy bar.
- Opens on the most recently played profile; window 1160×760, min 940×650, centered.

### 4. Dialogs

Add, capture progress, manage, transfer (send / receive segmented), settings, confirm, error. Behaviour to keep:

- Field drafts survive closing and reopening a dialog.
- Errors inside form dialogs show inline; elsewhere as an error dialog.
- Enter in a text field runs the dialog's primary button; Esc or a scrim click closes (and cancels capture).
- Confirm before overwriting a profile, removing one, or forgetting all.
- Capture: 1s poll; abort if `osclient` runs or RuneLite runs without the launcher; require two stable ticks before saving; turn capture off on cancel, on error and on window close.
- Play turns capture off unless "Keep capture enabled when playing" is set.
- Paste pair info pulls the URL and the 8-digit code out of the clipboard text.

### 5. Input, themes, accessibility

- Shortcuts: Enter play, Ctrl+F search, Ctrl+N add, F2 manage, Del remove, F5 refresh, Up/Down in search moves selection, Esc clears search, double-click plays, right-click menu (Play, Rename / manage, Capture again, Remove).
- Single instance (`Local\JagexSwitcher.SingleInstance` + message box). Block closing while an operation runs.
- Theme: System / Dark / Light saved to `ui-theme.txt`. High contrast: system colours, artwork hidden, live switch.
- **Accessibility check:** Avalonia exposes names to screen readers today. Verify how much GPUI supports on Windows; if it is far behind, decide whether that blocks cutover.
  - Result: gpui-pre 0.3.15 ships AccessKit with a Windows UIA adapter. Elements with an id and a role are exposed. Buttons, the profile list, inputs, theme radios, the capture checkbox, dialogs, the context menu and the title bar buttons now carry roles and names, verified with a UI Automation tree dump. The toast and dialog errors are live regions. Not a cutover blocker.

### 6. Checks and release

- `cargo test` replaces the service half of `JagexSwitcher.VisualCheck`; `--self-check` (DPAPI round trip, parsing, URL rules) stays for the published exe.
- UI checks: `ui::flow_tests` drives the launcher in GPUI's headless `TestApp` against a sandbox vault (Ctrl+N, Ctrl+F search, Esc, F2, Delete + Enter). Rendering is not headless, so screenshots stay a by-hand step per release.
- Release profile: `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`; static CRT in `rust/.cargo/config.toml`; release builds use the Windows subsystem (no console).
- CI: `release.yml` runs `cargo test`, `cargo build --release`, copies the exe to `publish/JagexSwitcher.exe`, runs the self-check and keeps the release naming. It only runs on `main`, so it takes effect at cutover.

### 7. Cutover

Done 2026-11-30. Vault and pair-transfer interop with the C# app re-run green both ways before removal. The Rust exe is the release, README, `docs/ACCOUNT_SWITCHER.md` and `publish-app.cmd` point at `rust/`, and `app/` and `JagexSwitcher.sln` are deleted.

---

## Risks

- **GPUI churn:** pin `gpui-kit` exactly and commit `Cargo.lock`; upgrade on purpose, not by accident.
- **Accessibility** was a risk; phase 5 found AccessKit support and named the controls (see phase 5).
- **Backdrop blur** and **custom title bar** behaviour on Windows (phase 0 gate).
- **Icons:** the C# app uses Segoe Fluent Icons glyphs; use those through the system font or the gpui-kit icon set.
