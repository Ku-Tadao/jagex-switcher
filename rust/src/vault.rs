//! Saved profiles: profiles.json, DPAPI-encrypted credential files, JX_* parsing and name rules.
//! File formats match the C# app so either app can read the other's vault.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub type Result<T> = std::result::Result<T, String>;

const ENCRYPTED_PREFIX: &str = "JagexSwitcher-DPAPI:v1\n";
const REQUIRED_KEYS: [&str; 5] = ["JX_DISPLAY_NAME", "JX_SESSION_ID", "JX_CHARACTER_ID", "JX_ACCESS_TOKEN", "JX_REFRESH_TOKEN"];

static VAULT: Mutex<()> = Mutex::new(());

/// Held by everything that changes the vault, because the startup session check writes it while the user works.
/// Not reentrant. Never hold it across network, WebView2 or starting a process.
pub fn lock() -> MutexGuard<'static, ()> {
    VAULT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every location the switcher touches. Tests point these at a temp folder.
#[derive(Clone, Debug)]
pub struct Paths {
    pub vault_root: PathBuf,
    pub live_creds: PathBuf,
    pub runelite_exe: PathBuf,
    pub runelite_settings: PathBuf,
    pub jagex_launcher_exe: PathBuf,
}

impl Paths {
    pub fn from_env() -> Self {
        let dir = |var: &str| PathBuf::from(std::env::var_os(var).unwrap_or_default());
        Self {
            vault_root: dir("APPDATA").join("jagex-account-switcher"),
            live_creds: dir("USERPROFILE").join(".runelite").join("credentials.properties"),
            runelite_exe: dir("LOCALAPPDATA").join("RuneLite").join("RuneLite.exe"),
            runelite_settings: dir("LOCALAPPDATA").join("RuneLite").join("settings.json"),
            jagex_launcher_exe: dir("ProgramFiles(x86)").join("Jagex Launcher").join("JagexLauncher.exe"),
        }
    }

    pub fn creds_dir(&self) -> PathBuf {
        self.vault_root.join("credentials")
    }

    pub fn tools_dir(&self) -> PathBuf {
        self.vault_root.join("tools")
    }

    pub fn profiles_file(&self) -> PathBuf {
        self.vault_root.join("profiles.json")
    }

    pub fn cred_path(&self, profile: &str) -> PathBuf {
        self.creds_dir().join(format!("{profile}.properties"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialStatus {
    Ready,
    Missing,
    NeedsReimport,
}

impl CredentialStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Missing => "Missing credentials",
            Self::NeedsReimport => "Unreadable credentials",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProfileInfo {
    pub name: String,
    pub display_name: String,
    pub imported_at: String,
    pub last_played_at: String,
    pub status: CredentialStatus,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProfileMeta {
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
    #[serde(rename = "importedAt", default)]
    pub imported_at: Option<String>,
    #[serde(rename = "lastPlayedAt", default)]
    pub last_played_at: Option<String>,
}

/// profiles.json. Keys compare case-insensitively, like the C# dictionary; the stored spelling is kept.
#[derive(Debug, Default)]
pub struct Profiles(pub BTreeMap<String, ProfileMeta>);

impl Profiles {
    pub fn key(&self, name: &str) -> Option<String> {
        self.0.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.key(name).is_some()
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut ProfileMeta> {
        let key = self.key(name)?;
        self.0.get_mut(&key)
    }

    pub fn remove(&mut self, name: &str) -> Option<ProfileMeta> {
        let key = self.key(name)?;
        self.0.remove(&key)
    }

    /// Updates the existing entry under its stored spelling, or inserts a new one.
    pub fn set(&mut self, name: &str, meta: ProfileMeta) {
        let key = self.key(name).unwrap_or_else(|| name.to_string());
        self.0.insert(key, meta);
    }

    pub fn sorted(&self) -> Vec<(&String, &ProfileMeta)> {
        let mut entries: Vec<_> = self.0.iter().collect();
        entries.sort_by_key(|(k, _)| k.to_ascii_lowercase());
        entries
    }
}

pub fn read_profiles(paths: &Paths) -> Result<Profiles> {
    let raw = match fs::read_to_string(paths.profiles_file()) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Profiles::default()),
        Err(e) => return Err(format!("Could not read profiles.json: {e}")),
    };
    let raw = raw.trim_start_matches('\u{feff}');
    if raw.trim().is_empty() {
        return Ok(Profiles::default());
    }

    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        profiles: Option<BTreeMap<String, Option<ProfileMeta>>>,
    }
    let file: File = serde_json::from_str(raw).map_err(|e| format!("profiles.json is not valid: {e}"))?;
    let mut profiles = Profiles::default();
    for (name, meta) in file.profiles.unwrap_or_default() {
        profiles.set(&name, meta.unwrap_or_default());
    }
    Ok(profiles)
}

/// The caller holds `vault::lock()`.
pub fn save_profiles(paths: &Paths, profiles: &Profiles) -> Result<()> {
    let mut ordered = serde_json::Map::new();
    for (name, meta) in profiles.sorted() {
        ordered.insert(name.clone(), serde_json::to_value(meta).map_err(|e| e.to_string())?);
    }
    let json = serde_json::to_string_pretty(&serde_json::json!({ "profiles": ordered })).map_err(|e| e.to_string())?;
    fs::create_dir_all(&paths.vault_root).map_err(|e| format!("Could not create the vault folder: {e}"))?;
    write_atomic(&paths.profiles_file(), &json)
}

pub fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let write = || {
        let mut file = fs::File::create(&temp)?;
        file.write_all(content.as_bytes())?;
        // Without this, a power cut can keep the rename and lose the contents.
        file.sync_all()?;
        drop(file);
        // std::fs::rename replaces an existing file on Windows.
        fs::rename(&temp, path)
    };
    write().map_err(|e| format!("Could not write {}: {e}", path.display()))
}

pub fn read_text(path: &Path) -> std::io::Result<String> {
    fs::read_to_string(path).map(|s| s.trim_start_matches('\u{feff}').to_string())
}

/// Reads a vault credential file, decrypting it when it carries the DPAPI prefix. Old plaintext files pass through.
pub fn read_vault_credentials(path: &Path) -> Result<String> {
    let raw = read_text(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let Some(encoded) = raw.strip_prefix(ENCRYPTED_PREFIX) else {
        return Ok(raw);
    };
    let bytes = BASE64.decode(encoded.trim()).map_err(|e| format!("Vault credentials are damaged: {e}"))?;
    String::from_utf8(dpapi::unprotect(&bytes)?).map_err(|e| format!("Vault credentials are damaged: {e}"))
}

pub fn write_vault_credentials(path: &Path, credentials: &str) -> Result<()> {
    let encrypted = dpapi::protect(credentials.as_bytes())?;
    write_atomic(path, &format!("{ENCRYPTED_PREFIX}{}", BASE64.encode(encrypted)))
}

/// Keeps `JX_*` lines, splitting on the first `=`; fails when a required key is missing.
pub fn parse_jx(text: &str) -> Result<BTreeMap<String, String>> {
    let mut env = BTreeMap::new();
    for line in text.lines() {
        if !line.starts_with("JX_") {
            continue;
        }
        if let Some(eq) = line.find('=') {
            env.insert(line[..eq].to_string(), line[eq + 1..].to_string());
        }
    }
    let missing: Vec<_> = REQUIRED_KEYS.iter().filter(|k| !env.contains_key(**k)).copied().collect();
    if !missing.is_empty() {
        return Err(format!("Vault credentials missing {}. Capture this character again.", missing.join(", ")));
    }
    Ok(env)
}

pub fn display_name_from_text(credentials: &str) -> Option<String> {
    credentials.lines().find_map(|line| line.strip_prefix("JX_DISPLAY_NAME=")).map(|v| v.trim().to_string())
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

pub fn assert_profile_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err("Profile name is required.".into());
    }
    if !name.chars().all(is_name_char) {
        return Err("Invalid profile name. Use letters, numbers, hyphen, or underscore only.".into());
    }
    Ok(())
}

/// Strips characters a profile name cannot hold, falls back to `Profile`, and adds `_2`, `_3`… until the name is free.
pub fn resolve_available_name(desired: &str, taken: impl Fn(&str) -> bool) -> String {
    let base: String = desired.trim().chars().filter(|c| is_name_char(*c)).collect();
    let base = if base.is_empty() { "Profile".to_string() } else { base };
    let mut name = base.clone();
    let mut suffix = 2;
    while taken(&name) {
        name = format!("{base}_{suffix}");
        suffix += 1;
    }
    name
}

pub fn credential_status(paths: &Paths, profile: &str) -> CredentialStatus {
    let path = paths.cred_path(profile);
    if !path.exists() {
        return CredentialStatus::Missing;
    }
    match read_vault_credentials(&path).and_then(|text| parse_jx(&text)) {
        Ok(_) => CredentialStatus::Ready,
        Err(_) => CredentialStatus::NeedsReimport,
    }
}

pub fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, false)
}

/// Windows DPAPI, current-user scope, no extra entropy: the same call .NET's ProtectedData makes.
pub mod dpapi {
    use super::Result;
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    use windows::core::PCWSTR;

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
    }

    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: DPAPI filled `out` with a LocalAlloc buffer of cbData bytes; copy it, then free it once.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(out.pbData.cast())));
            bytes
        }
    }

    pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: the input blob borrows `data`, which outlives the call.
        unsafe { CryptProtectData(&blob(data), PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .map_err(|e| format!("Could not encrypt credentials: {e}"))?;
        Ok(take(out))
    }

    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as above.
        unsafe { CryptUnprotectData(&blob(data), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .map_err(|e| format!("Could not decrypt credentials for this Windows user: {e}"))?;
        Ok(take(out))
    }
}

// ---- Profile operations (SwitcherService parity) ----

pub fn get_profiles(paths: &Paths) -> Result<Vec<ProfileInfo>> {
    let profiles = read_profiles(paths)?;
    Ok(profiles
        .sorted()
        .into_iter()
        .map(|(name, meta)| ProfileInfo {
            name: name.clone(),
            display_name: meta.display_name.clone().unwrap_or_default(),
            imported_at: meta.imported_at.clone().unwrap_or_default(),
            last_played_at: meta.last_played_at.clone().unwrap_or_default(),
            status: credential_status(paths, name),
        })
        .collect())
}

/// The caller holds `vault::lock()` until the name is saved.
pub fn resolve_profile_name(paths: &Paths, desired: &str) -> Result<String> {
    let profiles = read_profiles(paths)?;
    Ok(resolve_available_name(desired, |n| profiles.contains(n)))
}

/// Saves the live credentials.properties into the vault. Returns the profile name used.
pub fn import(paths: &Paths, profile_name: &str) -> Result<String> {
    let _vault = lock();
    if !paths.live_creds.exists() {
        return Err(format!("No live credentials at {}. Use Add account to capture a character.", paths.live_creds.display()));
    }
    let credentials = read_text(&paths.live_creds).map_err(|e| format!("Could not read {}: {e}", paths.live_creds.display()))?;
    let profiles = read_profiles(paths)?;
    let name = match profiles.key(profile_name).filter(|_| !profile_name.trim().is_empty()) {
        Some(existing) => existing,
        None => {
            let desired = if profile_name.trim().is_empty() { display_name_from_text(&credentials).unwrap_or_default() } else { profile_name.to_string() };
            resolve_available_name(&desired, |n| profiles.contains(n))
        }
    };
    save_profile_credentials(paths, &name, &credentials)?;
    Ok(name)
}

/// The caller holds `vault::lock()`.
pub fn save_profile_credentials(paths: &Paths, name: &str, credentials: &str) -> Result<()> {
    assert_profile_name(name)?;
    let env = parse_jx(credentials)?;
    let display_name = env["JX_DISPLAY_NAME"].clone();
    if display_name.trim().is_empty() {
        return Err("Credentials have no JX_DISPLAY_NAME=. Re-login with --insecure-write-credentials enabled.".into());
    }
    fs::create_dir_all(paths.creds_dir()).map_err(|e| format!("Could not create the vault folder: {e}"))?;
    write_vault_credentials(&paths.cred_path(name), credentials)?;

    let mut profiles = read_profiles(paths)?;
    let last_played_at = profiles.get_mut(name).and_then(|m| m.last_played_at.clone());
    profiles.set(name, ProfileMeta { display_name: Some(display_name), imported_at: Some(now_iso()), last_played_at });
    save_profiles(paths, &profiles)
}

pub fn rename(paths: &Paths, old: &str, new: &str) -> Result<()> {
    let _vault = lock();
    assert_profile_name(old)?;
    assert_profile_name(new)?;
    let mut profiles = read_profiles(paths)?;
    let Some(meta) = profiles.remove(old) else {
        return Err(format!("Unknown profile '{old}'."));
    };
    let same_ignoring_case = old.eq_ignore_ascii_case(new);
    if !same_ignoring_case && profiles.contains(new) {
        return Err(format!("Profile '{new}' already exists."));
    }
    let (old_path, new_path) = (paths.cred_path(old), paths.cred_path(new));
    if new_path.exists() && !same_ignoring_case {
        return Err(format!("Vault credentials already exist for '{new}'."));
    }
    let moved = old_path.exists() && old != new;
    if moved {
        fs::rename(&old_path, &new_path).map_err(|e| format!("Could not rename the vault credentials: {e}"))?;
    }
    profiles.0.insert(new.to_string(), meta);
    save_profiles(paths, &profiles).inspect_err(|_| {
        // profiles.json still has the old name, so the credentials must keep it too.
        if moved {
            let _ = fs::rename(&new_path, &old_path);
        }
    })
}

pub fn remove(paths: &Paths, name: &str) -> Result<()> {
    let _vault = lock();
    assert_profile_name(name)?;
    let mut profiles = read_profiles(paths)?;
    if profiles.remove(name).is_none() {
        return Err(format!("Unknown profile '{name}'."));
    }
    let path = paths.cred_path(name);
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("Could not delete {}: {e}", path.display()))?;
    }
    save_profiles(paths, &profiles)
}

pub fn forget_all(paths: &Paths) -> Result<()> {
    let _vault = lock();
    let creds = paths.creds_dir();
    if creds.exists() {
        fs::remove_dir_all(&creds).map_err(|e| format!("Could not delete {}: {e}", creds.display()))?;
    }
    let file = paths.profiles_file();
    if file.exists() {
        fs::remove_file(&file).map_err(|e| format!("Could not delete {}: {e}", file.display()))?;
    }
    Ok(())
}
