//! Jagex account sign-in without Jagex Launcher, the same public OAuth flow Bolt uses.
//!
//! 1. Launcher client (public, PKCE) signs in and returns a refresh token we keep, encrypted, per Jagex account.
//! 2. That token's id_token is the hint for a consent request on the game client, which returns a game id_token.
//! 3. The game id_token buys a game session ID, which is what RuneLite gets as JX_SESSION_ID.
//!
//! Refresh = step 1 by refresh token (pure HTTP) + step 2 with `prompt=none` in a hidden window (signed-in cookies),
//! falling back to a visible window only when Jagex says it needs the user.

use crate::vault::{self, Paths, Result};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::Duration;

const ORIGIN: &str = "https://account.jagex.com";
const LAUNCHER_CLIENT: &str = "com_jagex_auth_desktop_launcher";
const LAUNCHER_REDIRECT: &str = "https://secure.runescape.com/m=weblogin/launcher-redirect";
const GAME_CLIENT: &str = "1fddee4e-b100-4f4e-b2b0-097f9088f9d2";
const GAME_REDIRECT: &str = "http://localhost";
const SESSIONS_URL: &str = "https://auth.jagex.com/game-session/v1/sessions";
const ACCOUNTS_URL: &str = "https://auth.jagex.com/game-session/v1/accounts";

#[derive(Debug, Clone, PartialEq)]
pub struct Character {
    pub id: String,
    pub display_name: String,
}

pub struct SignedIn {
    pub session_id: String,
    pub characters: Vec<Character>,
}

// Lock order: RENEWING, then EXCHANGE or `vault::lock()`. Those last two are never held together.

/// One renewal or sign-in at a time: Jagex replaces the refresh token on use, so two at once would race for it.
static RENEWING: Mutex<()> = Mutex::new(());
/// Held from spending a token until its replacement is on disk.
static EXCHANGE: Mutex<()> = Mutex::new(());

// ---- small helpers ----

/// An unreachable Jagex fails within seconds, so Play is not held up. A server that answers slowly gets the full 20.
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_resolve(Some(Duration::from_secs(5)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn random_b64(bytes: usize) -> String {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut buf = vec![0u8; bytes];
    // SAFETY: fills our own buffer.
    let status = unsafe { BCryptGenRandom(None, &mut buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "BCryptGenRandom failed");
    B64URL.encode(buf)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    // SAFETY: pseudo-handle hash into a 32-byte buffer.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    assert!(status.is_ok(), "BCryptHash failed");
    out
}

fn encode(params: &[(&str, &str)]) -> String {
    fn esc(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    }
    params.iter().map(|(k, v)| format!("{k}={}", esc(v))).collect::<Vec<_>>().join("&")
}

fn decode_component(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => match s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(v) => {
                    out.push(v);
                    i += 3;
                    continue;
                }
                None => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Query/fragment params from any of the redirect shapes: `?a=b&c=d`, `#a=b&c=d`, `jagex:a=b,c=d`.
pub(crate) fn redirect_params(url: &str) -> BTreeMap<String, String> {
    let (body, sep) = if let Some(rest) = url.strip_prefix("jagex:") {
        (rest, ',')
    } else if let Some(i) = url.find('#') {
        (&url[i + 1..], '&')
    } else if let Some(i) = url.find('?') {
        (&url[i + 1..], '&')
    } else {
        ("", '&')
    };
    body.split(sep)
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (decode_component(k), decode_component(v)))
        .collect()
}

pub(crate) fn jwt_claims(token: &str) -> Result<Value> {
    let payload = token.split('.').nth(1).ok_or("Jagex returned a malformed token.")?;
    let bytes = B64URL.decode(payload.trim_end_matches('=')).map_err(|_| "Jagex returned a malformed token.")?;
    serde_json::from_slice(&bytes).map_err(|_| "Jagex returned a malformed token.".into())
}

// ---- token store: %APPDATA%\jagex-account-switcher\jagex\<sub>.dat, DPAPI ----

fn token_path(paths: &Paths, sub: &str) -> Result<std::path::PathBuf> {
    if sub.is_empty() || !sub.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("Unexpected Jagex account id.".into());
    }
    Ok(paths.vault_root.join("jagex").join(format!("{sub}.dat")))
}

/// A stored sign-in: its refresh token, and the character IDs on the account (empty until first learned).
#[derive(Default)]
pub(crate) struct Account {
    pub(crate) token: String,
    pub(crate) characters: Vec<String>,
}

pub(crate) fn save_account(paths: &Paths, sub: &str, account: &Account) -> Result<()> {
    let path = token_path(paths, sub)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| format!("Could not create the vault folder: {e}"))?;
    vault::write_vault_credentials(&path, &format!("{}\ncharacters={}", account.token, account.characters.join(",")))
}

/// Files from before the character list hold only the token.
pub(crate) fn load_account(paths: &Paths, sub: &str) -> Result<Option<Account>> {
    let path = token_path(paths, sub)?;
    if !path.exists() {
        return Ok(None);
    }
    let text = vault::read_vault_credentials(&path)?;
    let mut lines = text.lines();
    let token = lines.next().unwrap_or_default().trim().to_string();
    let characters = lines.find_map(|l| l.strip_prefix("characters=")).map_or(vec![], |ids| ids.split(',').filter(|id| !id.is_empty()).map(str::to_string).collect());
    Ok(Some(Account { token, characters }))
}

pub fn forget_account(paths: &Paths, sub: &str) {
    if let Ok(p) = token_path(paths, sub) {
        let _ = std::fs::remove_file(p);
    }
}

// ---- HTTP steps ----

struct LauncherTokens {
    id_token: String,
    refresh_token: String,
    sub: String,
}

fn token_request(form: &[(&str, &str)]) -> std::result::Result<LauncherTokens, (u16, String)> {
    let mut res = agent()
        .post(format!("{ORIGIN}/oauth2/token"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .send(encode(form))
        .map_err(|e| (0, format!("Could not reach Jagex: {e}")))?;
    let status = res.status().as_u16();
    let body = res.body_mut().read_to_string().unwrap_or_default();
    if status != 200 {
        let err = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["error"].as_str().map(str::to_string)).unwrap_or_default();
        return Err((status, format!("Jagex token request failed ({status} {err}).")));
    }
    let v: Value = serde_json::from_str(&body).map_err(|_| (0, "Jagex sent an unreadable token response.".to_string()))?;
    let id_token = v["id_token"].as_str().unwrap_or_default().to_string();
    let sub = jwt_claims(&id_token).map_err(|e| (0, e))?["sub"].as_str().unwrap_or_default().to_string();
    Ok(LauncherTokens { refresh_token: v["refresh_token"].as_str().unwrap_or_default().to_string(), id_token, sub })
}

/// Spends a sign-in code or refresh token. The new refresh token is on disk before this returns.
fn exchange(paths: &Paths, form: &[(&str, &str)]) -> std::result::Result<(LauncherTokens, Account), (u16, String)> {
    let _in_flight = EXCHANGE.lock().unwrap_or_else(PoisonError::into_inner);
    let tokens = token_request(form)?;
    // A damaged old file must not cost us the new token. The character list is learned again in `finish`.
    let mut account = load_account(paths, &tokens.sub).ok().flatten().unwrap_or_default();
    if !tokens.refresh_token.is_empty() {
        account.token = tokens.refresh_token.clone();
        save_account(paths, &tokens.sub, &account).map_err(|e| (0, e))?;
    }
    Ok((tokens, account))
}

/// Blocks every later token exchange. False while one is in flight: ending the process then would lose the new token.
/// Permanent for this process, so call it only when the app is about to close.
#[expect(dead_code, reason = "the UI does not call this yet")]
pub fn stop_token_exchanges() -> bool {
    match EXCHANGE.try_lock() {
        Err(TryLockError::WouldBlock) => false,
        held => {
            std::mem::forget(held);
            true
        }
    }
}

fn create_session(game_id_token: &str) -> Result<String> {
    let mut res = agent()
        .post(SESSIONS_URL)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .send(serde_json::json!({ "idToken": game_id_token }).to_string())
        .map_err(|e| format!("Could not reach Jagex: {e}"))?;
    let status = res.status().as_u16();
    let body = res.body_mut().read_to_string().unwrap_or_default();
    let v: Value = serde_json::from_str(&body).unwrap_or_default();
    match v["sessionId"].as_str() {
        Some(id) if status == 200 => Ok(id.to_string()),
        _ => Err(format!("Jagex refused to create a game session ({status} {}).", v["code"].as_str().unwrap_or(""))),
    }
}

/// `Ok(None)` = Jagex says the session is no longer valid. `Err` = couldn't tell (offline, outage).
pub fn characters(session_id: &str) -> Result<Option<Vec<Character>>> {
    let mut res = agent()
        .get(ACCOUNTS_URL)
        .header("Authorization", &format!("Bearer {session_id}"))
        .header("Accept", "application/json")
        .call()
        .map_err(|e| format!("Could not reach Jagex: {e}"))?;
    parse_characters(res.status().as_u16(), &res.body_mut().read_to_string().unwrap_or_default())
}

pub(crate) fn parse_characters(status: u16, body: &str) -> Result<Option<Vec<Character>>> {
    match status {
        401 | 403 => Ok(None),
        200 => {
            let list: Vec<Value> = serde_json::from_str(body).map_err(|_| "Jagex sent an unreadable character list.")?;
            Ok(Some(
                list.iter()
                    .filter_map(|a| Some(Character { id: a["accountId"].as_str()?.to_string(), display_name: a["displayName"].as_str().unwrap_or("").to_string() }))
                    .collect(),
            ))
        }
        s => Err(format!("Jagex session check failed ({s}).")),
    }
}

// ---- browser steps (helper process) ----

#[derive(Clone, Copy, PartialEq)]
enum Window {
    Visible,
    Hidden,
}

/// Runs this exe in `--jagex-auth` mode and returns the redirect URL it caught.
fn browse(paths: &Paths, url: &str, window: Window) -> Result<String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    // Unit tests run from the test binary, which has no helper mode: use the built app instead.
    let exe = if cfg!(test) { concat!(env!("CARGO_MANIFEST_DIR"), "/target/debug/jagex-switcher.exe").into() } else { std::env::current_exe().map_err(|e| e.to_string())? };
    let mode = if window == Window::Hidden { "hidden" } else { "visible" };
    let mut child = Command::new(exe)
        .args(["--jagex-auth", mode, &webview_dir(paths).to_string_lossy()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not open the sign-in window: {e}"))?;
    // The URL carries an id_token, and command lines are readable by other processes. A failed write shows in the exit code.
    let _ = writeln!(child.stdin.take().unwrap(), "{url}");
    // Hidden attempts must finish quickly or they're waiting on a user who can't see them.
    if window == Window::Hidden {
        let deadline = std::time::Instant::now() + Duration::from_secs(25);
        while child.try_wait().map_err(|e| e.to_string())?.is_none() {
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                return Err("needs-user".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).map_err(|e| e.to_string())?;
    let status = child.wait().map_err(|e| e.to_string())?;
    out.lines().find_map(|l| l.strip_prefix("redirect ")).map(str::to_string).ok_or_else(|| match status.code() {
        Some(3 | 4) => "Could not open the sign-in window. Install or repair the Microsoft Edge WebView2 Runtime.".into(),
        _ => "Sign-in was cancelled.".into(),
    })
}

fn webview_dir(paths: &Paths) -> std::path::PathBuf {
    paths.vault_root.join("webview")
}

/// Asks the game client for an id_token, hinted with the launcher id_token. Returns the game id_token.
fn game_id_token(paths: &Paths, launcher_id_token: &str, window: Window) -> Result<String> {
    let (state, nonce) = (random_b64(24), random_b64(24));
    let prompt = if window == Window::Hidden { "none" } else { "consent" };
    let url = format!(
        "{ORIGIN}/oauth2/auth?{}",
        encode(&[
            ("id_token_hint", launcher_id_token),
            ("nonce", &nonce),
            ("prompt", prompt),
            ("redirect_uri", GAME_REDIRECT),
            ("response_type", "id_token code"),
            ("state", &state),
            ("client_id", GAME_CLIENT),
            ("scope", "openid offline"),
        ])
    );
    let params = redirect_params(&browse(paths, &url, window)?);
    if let Some(err) = params.get("error") {
        return Err(if window == Window::Hidden { "needs-user".into() } else { format!("Jagex sign-in failed: {err}.") });
    }
    if params.get("state") != Some(&state) {
        return Err("Sign-in response did not match the request.".into());
    }
    let token = params.get("id_token").ok_or("Jagex did not return a game token.")?;
    if jwt_claims(token)?["nonce"].as_str() != Some(nonce.as_str()) {
        return Err("Sign-in response did not match the request.".into());
    }
    Ok(token.clone())
}

/// `interactive`: may show a Jagex window when Jagex wants the user. The startup check passes false.
fn finish(paths: &Paths, tokens: LauncherTokens, mut account: Account, interactive: bool) -> Result<SignedIn> {
    // Try silently first: the cookies of the last sign-in are usually enough.
    let game_token = match game_id_token(paths, &tokens.id_token, Window::Hidden) {
        Err(e) if e == "needs-user" && interactive => game_id_token(paths, &tokens.id_token, Window::Visible)?,
        Err(e) if e == "needs-user" => return Err("Jagex wants you to confirm the sign-in. Press Play.".into()),
        other => other?,
    };
    let session_id = create_session(&game_token)?;
    let characters = characters(&session_id)?.ok_or("Jagex rejected the new session.")?;
    account.characters = characters.iter().map(|c| c.id.clone()).collect();
    save_account(paths, &tokens.sub, &account)?;
    Ok(SignedIn { session_id, characters })
}

/// Full interactive sign-in. The user types their password into Jagex's own page; we never see it.
pub fn sign_in(paths: &Paths) -> Result<SignedIn> {
    let (state, verifier) = (random_b64(24), random_b64(48));
    let challenge = B64URL.encode(sha256(verifier.as_bytes()));
    let url = format!(
        "{ORIGIN}/oauth2/auth?{}",
        encode(&[
            ("auth_method", ""),
            ("login_type", ""),
            ("flow", "launcher"),
            ("response_type", "code"),
            ("client_id", LAUNCHER_CLIENT),
            ("redirect_uri", LAUNCHER_REDIRECT),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("prompt", "login"),
            ("scope", "openid offline gamesso.token.create user.profile.read"),
            ("state", &state),
        ])
    );
    let params = redirect_params(&browse(paths, &url, Window::Visible)?);
    if params.get("state") != Some(&state) {
        return Err("Sign-in response did not match the request.".into());
    }
    let code = params.get("code").ok_or("Jagex did not return a sign-in code.")?;
    // Not before the window closes: a background renewal must not wait for the user to type.
    let _one_at_a_time = RENEWING.lock().unwrap_or_else(PoisonError::into_inner);
    let (tokens, account) = exchange(paths, &[
        ("grant_type", "authorization_code"),
        ("client_id", LAUNCHER_CLIENT),
        ("code", code),
        ("code_verifier", &verifier),
        ("redirect_uri", LAUNCHER_REDIRECT),
    ])
    .map_err(|(_, e)| e)?;
    finish(paths, tokens, account, true)
}

/// New game session from the stored refresh token.
fn refresh(paths: &Paths, sub: &str, interactive: bool) -> Result<SignedIn> {
    let account = load_account(paths, sub)?.ok_or("No saved Jagex sign-in for this account. Sign in again.")?;
    let (tokens, account) = match exchange(paths, &[("grant_type", "refresh_token"), ("client_id", LAUNCHER_CLIENT), ("refresh_token", &account.token)]) {
        Ok(done) => done,
        Err((400 | 401, _)) => {
            forget_account(paths, sub);
            return Err("The saved Jagex sign-in has expired. Sign in with Jagex again.".into());
        }
        Err((_, e)) => return Err(e),
    };
    if tokens.sub != sub {
        return Err("Jagex returned a different account.".into());
    }
    finish(paths, tokens, account, interactive)
}

/// Jagex accounts signed in through the switcher.
fn accounts(paths: &Paths) -> Vec<String> {
    let dir = paths.vault_root.join("jagex");
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".dat").map(str::to_string)).collect()
}

/// A new session for `character` from a stored sign-in that has it; it lands in every profile of every character on
/// that account. `Ok(false)`: no stored sign-in has this character.
pub fn renew_character(paths: &Paths, character: &str, interactive: bool) -> Result<bool> {
    let _one_at_a_time = RENEWING.lock().unwrap_or_else(PoisonError::into_inner);
    // Sign-ins known to have the character first, then ones whose characters are not known yet.
    let mut candidates: Vec<(bool, String)> = accounts(paths)
        .into_iter()
        .filter_map(|sub| {
            let account = load_account(paths, &sub).ok()??;
            let known = account.characters.iter().any(|c| c == character);
            (known || account.characters.is_empty()).then_some((!known, sub))
        })
        .collect();
    candidates.sort();
    let mut failure = None;
    for (_, sub) in candidates {
        match refresh(paths, &sub, interactive) {
            Ok(signed) if signed.characters.iter().any(|c| c.id == character) => {
                save_characters(paths, &signed, false)?;
                return Ok(true);
            }
            Ok(_) => {}
            Err(e) => failure = Some(e),
        }
    }
    failure.map_or(Ok(false), Err)
}

/// Writes the session into every profile of each character on the account, however the profile was added.
/// `create` adds a profile for a character that has none.
pub fn save_characters(paths: &Paths, signed: &SignedIn, create: bool) -> Result<Vec<String>> {
    let _vault = vault::lock();
    let existing: Vec<(String, String)> = vault::read_profiles(paths)?
        .sorted()
        .into_iter()
        .filter_map(|(name, _)| Some((name.clone(), vault::parse_jx(&vault::read_vault_credentials(&paths.cred_path(name)).ok()?).ok()?.remove("JX_CHARACTER_ID")?)))
        .collect();
    let mut names = Vec::new();
    for c in &signed.characters {
        let mut targets: Vec<String> = existing.iter().filter(|(_, id)| *id == c.id).map(|(name, _)| name.clone()).collect();
        if targets.is_empty() && create {
            targets.push(vault::resolve_profile_name(paths, &c.display_name)?);
        }
        for name in targets {
            let display = if c.display_name.is_empty() { &name } else { &c.display_name };
            let text = format!("JX_DISPLAY_NAME={display}\nJX_SESSION_ID={}\nJX_CHARACTER_ID={}\nJX_ACCESS_TOKEN=\nJX_REFRESH_TOKEN=\n", signed.session_id, c.id);
            vault::save_profile_credentials(paths, &name, &text)?;
            names.push(name);
        }
    }
    Ok(names)
}

/// Deletes every stored Jagex sign-in and the sign-in window's cookies. Saved profiles stay.
#[cfg_attr(not(test), expect(dead_code, reason = "the UI does not call this yet"))]
pub fn sign_out(paths: &Paths) -> Result<()> {
    let _no_renewal = RENEWING.lock().unwrap_or_else(PoisonError::into_inner);
    let remove = |dir: &std::path::Path| std::fs::remove_dir_all(dir).or_else(|e| if dir.exists() { Err(e) } else { Ok(()) });
    let tokens = paths.vault_root.join("jagex");
    remove(&tokens).map_err(|e| format!("Could not delete {}: {e}", tokens.display()))?;
    let webview = webview_dir(paths);
    let mut tries = 1;
    while let Err(e) = remove(&webview) {
        if tries == 5 {
            return Err(format!("The saved Jagex sign-ins are deleted, but {} is still in use: {e}. Delete that folder yourself.", webview.display()));
        }
        tries += 1;
        // WebView2 processes keep their files open for a moment after a sign-in window closes.
        std::thread::sleep(Duration::from_millis(300));
    }
    Ok(())
}

// ---- helper process ----

/// `--jagex-auth <hidden|visible> <webview dir>`, with the URL on stdin: one WebView2 window that prints the first Jagex
/// redirect and exits. Exit codes: 1 closed or timed out, 2 bad arguments, 3 no window, 4 no WebView2.
pub fn run_auth_window(args: &[String]) -> ! {
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    use tao::window::WindowBuilder;
    let [mode, data_dir] = args else { std::process::exit(2) };
    if mode == "hidden" {
        // The switcher stops us after 25 s. This is for when it closed first and nobody would.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(30));
            std::process::exit(1);
        });
    }
    let mut url = String::new();
    if std::io::stdin().read_line(&mut url).is_err() || url.trim().is_empty() {
        std::process::exit(2);
    }
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Sign in to Jagex")
        .with_inner_size(tao::dpi::LogicalSize::new(480.0, 720.0))
        .with_visible(mode != "hidden")
        .build(&event_loop)
        .unwrap_or_else(|_| std::process::exit(3));
    let mut context = wry::WebContext::new(Some(data_dir.into()));
    let _webview = wry::WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url.trim())
        .with_navigation_handler(|target: String| {
            if is_redirect(&target) {
                println!("redirect {target}");
                std::process::exit(0);
            }
            true
        })
        .build(&window)
        .unwrap_or_else(|_| std::process::exit(4));
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            std::process::exit(1);
        }
    })
}

pub(crate) fn is_redirect(url: &str) -> bool {
    url.starts_with("jagex:") || url.starts_with(LAUNCHER_REDIRECT) || url.starts_with("http://localhost/") || url.starts_with("http://localhost#") || url == GAME_REDIRECT
}
