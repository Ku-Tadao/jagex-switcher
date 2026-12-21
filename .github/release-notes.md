Native Windows x64 build (Rust + GPUI). Unsigned: Windows SmartScreen may show an unrecognized app warning when you run it.

## What's new: one clear order for picking a session

For every character, the switcher now picks a session in this order:

1. **The profile's saved session**, if Jagex still accepts it.
2. **A new session from Sign in with Jagex**, if one of your sign-ins in the switcher has this character. This now works for *every* profile of that character, however it was added. Before, re-importing or capturing a signed-in character quietly turned its renewal off.
3. **Otherwise the profile shows "Session expired"**: sign in through Jagex Launcher and capture the character again, or use Sign in with Jagex.

**When it runs.** In the background as soon as the app opens, so an expired session is usually renewed before you press Play. It runs again when you press **Play**. The background check never opens a window. If Jagex wants you to confirm the sign-in, that happens when you press Play.

**Real status in the list.** A profile whose session can't be used now shows **Session expired** in red, instead of "Ready to launch".

**No more importing dead logins.** *Add Current* and *Re-import* now check RuneLite's saved login with Jagex first and refuse one that has already expired, instead of saving a session that can't log in.

**Sign in with Jagex is still experimental.** It signs in to Jagex directly, the way unofficial launchers such as Bolt do, and keeps an encrypted sign-in token on your PC. Jagex does not officially support third-party sign-ins, so this is a grey area. Use it at your own risk, or keep using capture.

**Also fixed:** long error messages inside dialogs wrap instead of running off the edge.
