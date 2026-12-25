# Jagex Switcher

**Your characters. One place to play.**

A Windows account switcher for Old School RuneScape and RuneLite. Save a profile for each character, find the one you want, and launch RuneLite with its saved session.

[Download the latest release](https://github.com/Ku-Tadao/jagex-switcher/releases/latest) · [Setup guide](docs/ACCOUNT_SWITCHER.md) · [Privacy](docs/PRIVACY.md)

![Jagex Switcher switching between sample characters, adding an account, managing and transferring a profile, and changing theme](docs/assets/launcher.webp)

*Sample accounts shown. Built with Rust and GPUI, with dark, light, and Windows high-contrast support.*

## What it does

- **Switch characters:** searchable profiles with character names, session status, and last-played timestamps.
- **Capture once:** guided setup through Jagex Launcher saves the character you launch in RuneLite.
- **Keep sessions local:** saved credentials are encrypted for your Windows user account.
- **Move to another PC:** optional pairing transfers one profile using a temporary URL and an eight-digit code.
- **Stay in control:** rename, capture again, or remove profiles, with confirmation before a saved session is replaced or deleted.

## Get started

You need **Windows x64**, **Jagex Launcher**, and **RuneLite** installed for the same Windows user. The release is a single native executable with nothing else to install. Downloads require repository access while this project is private.

1. Download `JagexSwitcher.exe` from [Releases](https://github.com/Ku-Tadao/jagex-switcher/releases/latest) and run it.
2. Close any running RuneLite or official game client, then choose **Add account**.
3. Optionally name the profile and select **Open launcher & capture**.
4. Sign in through Jagex Launcher, select your character, and launch **RuneLite**. Keep Jagex Launcher open while capture completes.
5. Once the profile appears, select it and choose **Play in RuneLite** for future launches.

Repeat capture for each character. A blank profile name uses the captured character name. **Import current login** in the same dialog saves the login RuneLite last wrote to this PC, without guided capture.

Saved sessions expire after a while. The switcher picks a working session for each character in this order:

1. The profile's saved session, if Jagex still accepts it.
2. A new session from a **Sign in with Jagex** sign-in that has this character (see below). This works for every profile of that character, however you added it.
3. Otherwise the profile shows **Session expired**: choose **Capture again** and start the character from Jagex Launcher. The new session replaces the old one in the same profile.

This check runs in the background when the app opens and again when you press **Play**, without starting the game. **Import current login** refuses a RuneLite login that Jagex has already rejected. The switcher never sees or stores your Jagex password.

### Optional: Sign in with Jagex (experimental)

Captured sessions cannot be renewed, because Jagex Launcher only hands RuneLite a session ID. If you want profiles that renew themselves, **Add account > Sign in with Jagex…** signs in to your Jagex account in a window inside the switcher instead.

1. Read the warning and confirm. A window opens with Jagex's own sign-in page. Enter your login and 2FA there.
2. The switcher saves one profile per character on that Jagex account.
3. From then on, expired sessions for those characters renew by themselves when the app opens or when you press **Play**. A Jagex window only appears, after you press **Play**, if Jagex asks you to confirm the sign-in.

**This is a grey area.** Capture only copies a session that the official Jagex Launcher created. This option signs in to Jagex directly, the way unofficial launchers such as Bolt do, and keeps an encrypted sign-in token on your PC so it can request new game sessions. Jagex does not officially support third-party sign-ins. Use it at your own risk, or stay with capture.

## Transfer a profile

1. On the sending PC, select a profile and open **Transfer > Send > Create pair**.
2. On the other PC, open **Transfer > Receive**, paste the **Pair URL** and **Pair code**, and choose **Receive profile**.
3. Keep the sending app open until the import finishes.

Both PCs need internet access. On first send, the app downloads Cloudflare's `cloudflared` helper and caches it locally. Sharing closes after one successful transfer, 15 minutes, five incorrect code attempts, **Stop sharing**, or app exit.

Transfer sends session credentials over HTTPS through Cloudflare Tunnel. It is not end-to-end encrypted by the app. Treat the URL and code as sensitive and use this only between devices you control. The receiving PC encrypts the imported credentials for its own Windows user.

## Storage and privacy

The vault lives outside the application and repository:

```text
%APPDATA%\jagex-account-switcher\
  profiles.json       Profile names, character names, and timestamps
  credentials\        Windows DPAPI-encrypted session files
  jagex\              Encrypted sign-in tokens, only if you use Sign in with Jagex
  webview\            Cookies of the Jagex sign-in window, only if you use it
  tools\              Cloudflare Tunnel helper, downloaded on first send
```

Credential encryption is tied to your Windows user, so copying the vault to another PC is not a supported transfer method. Profile metadata is not encrypted.

**Forget all profiles** deletes the saved profiles and also signs the switcher out of Jagex. To sign out and keep the profiles, close the app and delete the `jagex` and `webview` folders.

Guided capture temporarily enables RuneLite's credential export. After a successful capture, the app disables it and deletes the live export. Cancelling capture also disables export. Normal **Play** disables capture unless you explicitly keep it enabled in advanced settings.

There is no app analytics service or developer-operated backend. See the [privacy policy](docs/PRIVACY.md) for local storage and optional network activity.

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| Enter | Play the selected character from the profile list or search box |
| Ctrl+F | Search profiles (Up/Down picks a result, Escape clears) |
| Ctrl+N | Add an account |
| F5 | Refresh profiles |
| F2 | Open profile management and rename |
| Delete | Remove the selected profile after confirmation |
| Escape | Close a dialog or cancel guided capture |

Right-click a profile to play it, manage it, capture it again, or remove it.

## Build from source

Use Windows with Rust (stable, MSVC toolchain) and the Visual Studio C++ build tools. The app lives in `rust/`:

```powershell
cd rust
cargo test
cd ..
.\publish-app.cmd
```

The packaged app is written to `dist/JagexSwitcher.exe`, and publishing runs the executable's self-check. Tests use throwaway sandbox folders and synthetic credentials, including a headless run of the launcher's keyboard flows, so they never touch your real vault.

Pushes to `main` run the [release workflow](.github/workflows/release.yml), test the app, and attach the executable to a new GitHub Release.

- [Account setup and implementation details](docs/ACCOUNT_SWITCHER.md)

## License and contributions

Jagex Switcher uses a custom source-available license. Personal, non-commercial use of an unmodified copy is permitted. Publishing modified versions and commercial use are not permitted. Contributions are welcome through pull requests under the [contribution agreement](CONTRIBUTING.md).

GitHub allows public repositories to be forked. The license sets the permitted use of the code, but cannot disable GitHub's fork feature.

---

An independent project, not affiliated with or endorsed by Jagex or RuneLite. RuneScape and Old School RuneScape belong to Jagex. The landscape is original decorative artwork, not an official game screenshot.
