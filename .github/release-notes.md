Native Windows x64 build (Rust + GPUI). Unsigned: Windows SmartScreen may show an unrecognized app warning when you run it.

## What's new: sessions are checked before launch, and can renew themselves

**Why profiles "randomly" stopped working.** Jagex Launcher gives RuneLite a session ID and nothing to renew it with. That session expires after a while (in testing, in under two days). The switcher used to start RuneLite with it anyway, so you landed on a client that could not log in.

**Now, for every profile.** When you press **Play**, the switcher first asks Jagex whether the saved session is still accepted. This is one quick request and does not start the game. If the session has expired you get a clear message instead of a broken client.

**Captured profiles (the default, unchanged).** *Open launcher & capture* and *Add Current* still only copy the session that the official Jagex Launcher created. These cannot be renewed: when one expires, sign in through Jagex Launcher and re-import the profile.

**New and optional: Sign in with Jagex (experimental).** *Add Account > Sign in with Jagex…*

1. Confirm the warning. A window opens with Jagex's own sign-in page; type your login and 2FA there. The switcher never sees your password.
2. One profile is saved per character on that Jagex account.
3. From then on, **Play** renews an expired session in the background (a few seconds) and launches. The status line shows "Jagex session renewed". A Jagex window only appears if Jagex wants you to sign in again.

**Please read before using it.** This option signs in to Jagex directly, the way unofficial launchers such as Bolt do, instead of copying what the official launcher made. To renew sessions it keeps a sign-in token on your PC, encrypted for your Windows user. Jagex does not officially support third-party sign-ins, so this is a grey area. Use it at your own risk, or keep using capture.

**Good to know**

- Existing profiles are not converted. A profile you captured earlier stays a captured profile; signing in adds its own self-renewing profile for the same character, and you can remove the old one.
- To sign the switcher out of a Jagex account, delete the `jagex` and `webview` folders in `%APPDATA%\jagex-account-switcher`.
- The sign-in window needs the Microsoft Edge WebView2 runtime, which Windows 10 and 11 normally include.
- Long confirmation and error messages now wrap instead of being cut off.
