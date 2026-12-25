//! RuneLite settings (the credential capture flag), launching RuneLite / Jagex Launcher, and process checks.

use crate::jagex;
use crate::vault::{self, Paths, Result};
use serde_json::{Map, Value};
use std::fs;

pub const CAPTURE_FLAG: &str = "--insecure-write-credentials";

/// settings.json as an object with `clientArguments` an array and `jvmArguments` present, like the C# app.
fn read_settings(paths: &Paths) -> Result<Map<String, Value>> {
    let mut settings = match vault::read_text(&paths.runelite_settings) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw).map_err(|e| format!("RuneLite settings.json is not valid: {e}"))? {
            Value::Object(map) => map,
            _ => Map::new(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(format!("Could not read {}: {e}", paths.runelite_settings.display())),
    };
    if !settings.get("clientArguments").is_some_and(Value::is_array) {
        settings.insert("clientArguments".into(), Value::Array(vec![]));
    }
    if settings.get("jvmArguments").is_none_or(Value::is_null) {
        settings.insert("jvmArguments".into(), Value::Array(vec![]));
    }
    Ok(settings)
}

fn client_arguments(settings: &Map<String, Value>) -> Vec<String> {
    settings["clientArguments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .collect()
}

pub fn is_capture_enabled(paths: &Paths) -> Result<bool> {
    Ok(client_arguments(&read_settings(paths)?).iter().any(|a| a == CAPTURE_FLAG))
}

pub fn set_capture_enabled(paths: &Paths, enabled: bool) -> Result<()> {
    let mut settings = read_settings(paths)?;
    let mut args: Vec<String> = client_arguments(&settings).into_iter().filter(|a| a != CAPTURE_FLAG).collect();
    if enabled {
        args.push(CAPTURE_FLAG.into());
    }
    settings.insert("clientArguments".into(), args.into());
    let dir = paths.runelite_settings.parent().ok_or("Could not resolve RuneLite settings directory.")?;
    fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    vault::write_atomic(&paths.runelite_settings, &json)
}

pub fn prepare_login(paths: &Paths) -> Result<&'static str> {
    if !paths.live_creds.exists() {
        return Ok("No live credentials.properties to clear.");
    }
    fs::remove_file(&paths.live_creds).map_err(|e| format!("Could not delete {}: {e}", paths.live_creds.display()))?;
    Ok("Cleared live credentials.properties. Jagex Launcher session unchanged.")
}

pub fn has_captured_credentials(paths: &Paths) -> bool {
    vault::read_text(&paths.live_creds).is_ok_and(|text| vault::parse_jx(&text).is_ok())
}

/// Enables capture, clears the live file, and opens the Jagex Launcher on RuneLite.
pub fn begin_add_account(paths: &Paths) -> Result<()> {
    set_capture_enabled(paths, true)?;
    prepare_login(paths)?;
    start_jagex_launcher(paths)
}

/// Add Current and Re-import: saves RuneLite's login unless Jagex already rejects it. Offline, it is saved unchecked.
pub fn import(paths: &Paths, profile_name: &str) -> Result<String> {
    if let Some(problem) = vault::read_text(&paths.live_creds).ok().and_then(|t| vault::parse_jx(&t).ok()).and_then(|env| session_problem(&env)) {
        return Err(format!("RuneLite's saved login can't be used. {problem} Start the character from Jagex Launcher again, then add it."));
    }
    vault::import(paths, profile_name)
}

/// Imports the captured login, turns capture off, and deletes the live plaintext file.
pub fn complete_add_account(paths: &Paths, profile_name: &str) -> Result<String> {
    let name = import(paths, profile_name)?;
    set_capture_enabled(paths, false)?;
    if paths.live_creds.exists() {
        fs::remove_file(&paths.live_creds).map_err(|e| format!("Could not delete {}: {e}", paths.live_creds.display()))?;
    }
    Ok(name)
}

/// What the priority list found for a profile.
#[derive(Clone, Debug, PartialEq)]
pub enum Session {
    /// Jagex accepts the saved session, or could not be reached.
    Valid,
    Renewed,
    Expired(String),
}

/// The priority list: the saved session if Jagex still accepts it, else a new one from a Jagex sign-in that has the
/// character, else expired. `interactive` lets Jagex show its window when it wants the user (Play, not the startup check).
pub fn ensure_session(paths: &Paths, name: &str, interactive: bool) -> Result<Session> {
    let env = vault::parse_jx(&vault::read_vault_credentials(&paths.cred_path(name))?)?;
    let Some(problem) = session_problem(&env) else { return Ok(Session::Valid) };
    Ok(match jagex::renew_character(paths, &env["JX_CHARACTER_ID"], interactive) {
        Ok(true) => Session::Renewed,
        Ok(false) => Session::Expired(format!("{problem} Sign in with Jagex, or capture this character again.")),
        Err(e) => Session::Expired(format!("{problem} {e}")),
    })
}

pub fn play(paths: &Paths, name: &str) -> Result<String> {
    vault::assert_profile_name(name)?;
    if !vault::read_profiles(paths)?.contains(name) {
        return Err(format!("Unknown profile '{name}'."));
    }
    let cred_path = paths.cred_path(name);
    if !cred_path.exists() {
        return Err(format!("Vault credentials missing for '{name}'. Re-import after logging in."));
    }
    vault::parse_jx(&vault::read_vault_credentials(&cred_path)?)?;
    if !paths.runelite_exe.exists() {
        return Err(format!("RuneLite not found at {}. Install from https://runelite.net", paths.runelite_exe.display()));
    }
    let note = match ensure_session(paths, name, true)? {
        Session::Valid => "",
        Session::Renewed => " (Jagex session renewed)",
        Session::Expired(problem) => return Err(format!("'{name}': {problem}")),
    };
    let env = vault::parse_jx(&vault::read_vault_credentials(&cred_path)?)?;
    std::process::Command::new(&paths.runelite_exe)
        .envs(&env)
        .spawn()
        .map_err(|e| format!("Could not start RuneLite: {e}"))?;
    // The game is running by now, so a failure here must not read as a failed launch.
    let _vault = vault::lock();
    if let Ok(mut profiles) = vault::read_profiles(paths)
        && let Some(meta) = profiles.get_mut(name)
    {
        meta.last_played_at = Some(vault::now_iso());
        let _ = vault::save_profiles(paths, &profiles);
    }
    Ok(note.into())
}

/// Why the saved session can't log in, or None when it can (or Jagex couldn't be reached: don't block offline play).
fn session_problem(env: &std::collections::BTreeMap<String, String>) -> Option<String> {
    if cfg!(test) {
        return None; // unit tests stay offline; the live tests call Jagex directly
    }
    match jagex::characters(&env["JX_SESSION_ID"]) {
        Ok(None) => Some("The saved Jagex session has expired.".into()),
        Ok(Some(list)) if !list.iter().any(|c| c.id == env["JX_CHARACTER_ID"]) => Some("This character is no longer on the saved Jagex account.".into()),
        _ => None,
    }
}

/// ShellExecute rather than CreateProcess: the Jagex Launcher may ask for elevation.
pub fn start_jagex_launcher(paths: &Paths) -> Result<()> {
    if !paths.jagex_launcher_exe.exists() {
        return Err(format!("Jagex Launcher not found at {}", paths.jagex_launcher_exe.display()));
    }
    shell_open(&paths.jagex_launcher_exe.to_string_lossy(), Some("--launch=osrs_runelite"))
}

pub fn shell_open(file: &str, args: Option<&str>) -> Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};
    let path = HSTRING::from(file);
    let args = args.map(HSTRING::from);
    // SAFETY: all strings are NUL-terminated HSTRINGs that live across the call.
    let code = unsafe {
        ShellExecuteW(None, w!("open"), &path, args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())), PCWSTR::null(), SW_SHOWNORMAL)
    };
    // Values above 32 mean success.
    if code.0 as usize > 32 { Ok(()) } else { Err(format!("Could not open {file} (error {})", code.0 as usize)) }
}

pub fn is_jagex_launcher_running() -> bool {
    is_process_running("JagexLauncher")
}

pub fn is_runelite_running() -> bool {
    is_process_running("RuneLite")
}

pub fn is_official_client_running() -> bool {
    is_process_running("osclient")
}

fn is_process_running(name: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let target = format!("{name}.exe");
    // SAFETY: the snapshot handle is closed once; the entry struct is sized before use.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut ok = Process32FirstW(snapshot, &mut entry).is_ok();
        while ok {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case(&target) {
                found = true;
                break;
            }
            ok = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}
