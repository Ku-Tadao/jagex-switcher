Native Windows x64 build (Rust + GPUI). Unsigned: Windows SmartScreen may show an unrecognized app warning when you run it.

**Sign in with Jagex is still experimental.** It signs in to Jagex directly, the way unofficial launchers such as Bolt do, and keeps an encrypted sign-in token on your PC. Jagex does not officially support third-party sign-ins, so this is a grey area. Use it at your own risk, or keep using capture.

## Fixing a profile that stopped working

- **Capture again** replaces **Re-import session** everywhere. It opens Jagex Launcher and saves the new session in the same profile. The old button read a file that the app itself deletes after each capture, so it usually had nothing to import.
- An expired profile now says why it expired, and **Capture again** sits next to **Play in RuneLite**. Play is still worth trying first if you use Sign in with Jagex, because it can renew the session.
- If the saved session looks usable, you are asked before it is replaced.
- A saved login that cannot be read is now shown as **Unreadable credentials**.

## The window

- The app icon is shown at the top left.
- Minimize, maximize and close are easy to see in the light theme too, where they were dark on dark artwork.
- Messages appear above an open dialog, and long ones wrap instead of being cut off.
- The profile list scrolls to the selected profile when you move with the arrow keys.
- Small grey text, the selected theme in light mode and the keyboard focus outline are easier to see.
- A right click beside an open dialog no longer selects another profile behind it.
- If something is still running, the app says so. Before, a click could do nothing at all.

## Settings and dialogs

- **Add account** explains each option above its button. **Add Current** is now called **Import current login**.
- **Forget all profiles** is in the main part of Settings, next to **Open vault folder**.
- Advanced capture controls have one button to turn capture on or off. **Prepare login** is now **Clear RuneLite login**, and **Capture login** is now **Open launcher with capture on**.
- In Transfer, **Create secure pair** is now **Create pair**. It only appears when a profile is selected.

## Your saved data

- **Forget all profiles** also signs the app out of Jagex: it deletes the saved sign-in tokens and the sign-in window's cookies.
- The startup session check and your own changes can no longer overwrite each other.
- If renaming a profile fails partway, the profile stays as it was.
- The app no longer closes while it is replacing a sign-in token in the background, so the new token is not lost.
- The sign-in address is no longer part of a command line that other programs on your PC can read.

## When Jagex or Windows gets in the way

- If your PC cannot connect to Jagex, Play waits about 5 seconds for the session check instead of 20.
- If the sign-in window cannot open, the app tells you to install or repair the Microsoft Edge WebView2 Runtime. Before, it said that the sign-in was cancelled.
- A damaged sign-in file no longer blocks signing in to that account again.

## Screen readers

- The minimize, maximize and close buttons have names.
- Messages and dialog errors are passed to the screen reader as they appear.
- Pressing a profile in the list selects that profile, also when it is scrolled out of view.
