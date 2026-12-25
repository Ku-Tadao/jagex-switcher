use crate::runelite;
use crate::vault::{self, CredentialStatus, Paths};
use std::fs;
use std::path::PathBuf;

pub(crate) const CREDS: &str = "# RuneLite\nJX_DISPLAY_NAME=Oak Ember\nJX_SESSION_ID=s\nJX_CHARACTER_ID=c\nJX_ACCESS_TOKEN=tok=en\nJX_REFRESH_TOKEN=r\n";

/// A throwaway sandbox standing in for %APPDATA%, %USERPROFILE% and %LOCALAPPDATA%.
pub(crate) struct Sandbox {
    root: PathBuf,
    pub(crate) paths: Paths,
}

impl Sandbox {
    pub(crate) fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("jx-switcher-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self { paths: paths_in(&root), root }
    }

    pub(crate) fn login(&self, text: &str) {
        fs::create_dir_all(self.paths.live_creds.parent().unwrap()).unwrap();
        fs::write(&self.paths.live_creds, text).unwrap();
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn paths_in(root: &std::path::Path) -> Paths {
    Paths {
        vault_root: root.join("vault"),
        live_creds: root.join("home/.runelite/credentials.properties"),
        runelite_exe: root.join("RuneLite/RuneLite.exe"),
        runelite_settings: root.join("RuneLite/settings.json"),
        jagex_launcher_exe: root.join("Jagex Launcher/JagexLauncher.exe"),
    }
}

#[test]
fn self_check_passes() {
    crate::self_check().unwrap();
}

#[test]
fn parse_reports_missing_keys() {
    let err = vault::parse_jx("JX_DISPLAY_NAME=a\nJX_SESSION_ID=b").unwrap_err();
    assert_eq!(err, "Vault credentials missing JX_CHARACTER_ID, JX_ACCESS_TOKEN, JX_REFRESH_TOKEN. Capture this character again.");
    assert!(vault::parse_jx("JX_DISPLAY_NAME=a\r\nJX_SESSION_ID=b\r\nJX_CHARACTER_ID=c\r\nJX_ACCESS_TOKEN=d\r\nJX_REFRESH_TOKEN=e\r\n").is_ok());
}

#[test]
fn names() {
    let taken = |n: &str| ["Main", "Main_2"].iter().any(|t| t.eq_ignore_ascii_case(n));
    assert_eq!(vault::resolve_available_name(" main ", taken), "main_3");
    assert_eq!(vault::resolve_available_name("!!", taken), "Profile");
    assert_eq!(vault::assert_profile_name(" ").unwrap_err(), "Profile name is required.");
    assert!(vault::assert_profile_name("a b").unwrap_err().starts_with("Invalid profile name."));
    assert!(vault::assert_profile_name("Main-alt_2").is_ok());
}

#[test]
fn import_encrypts_and_records_metadata() {
    let sb = Sandbox::new("import");
    let p = &sb.paths;
    assert!(vault::import(p, "").unwrap_err().starts_with("No live credentials at "));

    sb.login(&format!("\u{feff}{CREDS}"));
    assert_eq!(vault::import(p, "").unwrap(), "OakEmber");
    let stored = fs::read_to_string(p.cred_path("OakEmber")).unwrap();
    assert!(stored.starts_with("JagexSwitcher-DPAPI:v1\n") && !stored.contains("tok=en"));
    assert_eq!(vault::read_vault_credentials(&p.cred_path("OakEmber")).unwrap(), CREDS);

    let list = vault::get_profiles(p).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].display_name.as_str(), list[0].status), ("Oak Ember", CredentialStatus::Ready));

    // Re-import under a different casing keeps the stored key and lastPlayedAt.
    let mut profiles = vault::read_profiles(p).unwrap();
    profiles.get_mut("OakEmber").unwrap().last_played_at = Some("2026-01-01T00:00:00+01:00".into());
    vault::save_profiles(p, &profiles).unwrap();
    assert_eq!(vault::import(p, "oakember").unwrap(), "OakEmber");
    let list = vault::get_profiles(p).unwrap();
    assert_eq!((list.len(), list[0].last_played_at.as_str()), (1, "2026-01-01T00:00:00+01:00"));

    // A second import with a blank name gets a suffix.
    assert_eq!(vault::import(p, "").unwrap(), "OakEmber_2");

    sb.login("JX_DISPLAY_NAME=\nJX_SESSION_ID=s\nJX_CHARACTER_ID=c\nJX_ACCESS_TOKEN=a\nJX_REFRESH_TOKEN=r");
    assert!(vault::import(p, "Blank").unwrap_err().starts_with("Credentials have no JX_DISPLAY_NAME="));
}

#[test]
fn statuses_and_legacy_plaintext() {
    let sb = Sandbox::new("status");
    let p = &sb.paths;
    sb.login(CREDS);
    for name in ["Plain", "Broken", "Gone"] {
        vault::import(p, name).unwrap();
    }
    fs::write(p.cred_path("Plain"), CREDS).unwrap();
    fs::write(p.cred_path("Broken"), "JagexSwitcher-DPAPI:v1\nnot-base64!").unwrap();
    fs::remove_file(p.cred_path("Gone")).unwrap();
    let status: Vec<_> = vault::get_profiles(p).unwrap().into_iter().map(|i| (i.name, i.status)).collect();
    assert_eq!(
        status,
        [("Broken".into(), CredentialStatus::NeedsReimport), ("Gone".into(), CredentialStatus::Missing), ("Plain".into(), CredentialStatus::Ready)]
    );
}

#[test]
fn rename_remove_forget() {
    let sb = Sandbox::new("rename");
    let p = &sb.paths;
    sb.login(CREDS);
    vault::import(p, "Main").unwrap();
    vault::import(p, "Alt").unwrap();

    assert_eq!(vault::rename(p, "Main", "alt").unwrap_err(), "Profile 'alt' already exists.");
    assert_eq!(vault::rename(p, "Nope", "X").unwrap_err(), "Unknown profile 'Nope'.");
    vault::rename(p, "Main", "Iron").unwrap();
    vault::rename(p, "Iron", "IRON").unwrap();
    let names: Vec<_> = vault::get_profiles(p).unwrap().into_iter().map(|i| (i.name, i.status)).collect();
    assert_eq!(names, [("Alt".into(), CredentialStatus::Ready), ("IRON".into(), CredentialStatus::Ready)]);
    let on_disk: Vec<_> = fs::read_dir(p.creds_dir()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert!(on_disk.contains(&"IRON.properties".to_string()), "{on_disk:?}");

    vault::remove(p, "iron").unwrap();
    assert!(!p.cred_path("IRON").exists());
    assert_eq!(vault::remove(p, "iron").unwrap_err(), "Unknown profile 'iron'.");

    vault::forget_all(p).unwrap();
    assert!(vault::get_profiles(p).unwrap().is_empty() && !p.creds_dir().exists());
}

#[test]
fn failed_rename_keeps_the_old_profile() {
    let sb = Sandbox::new("rename-fail");
    let p = &sb.paths;
    sb.login(CREDS);
    vault::import(p, "Main").unwrap();
    // A folder in the temp file's place makes saving profiles.json fail.
    let blocker = p.vault_root.join("profiles.json.tmp");
    for new in ["Iron", "MAIN"] {
        fs::create_dir(&blocker).unwrap();
        assert!(vault::rename(p, "Main", new).unwrap_err().starts_with("Could not write "));
        let list = vault::get_profiles(p).unwrap();
        assert_eq!((list.len(), list[0].name.as_str(), list[0].status), (1, "Main", CredentialStatus::Ready));
        assert!(new == "MAIN" || !p.cred_path(new).exists());

        fs::remove_dir(&blocker).unwrap();
        vault::rename(p, "Main", new).unwrap();
        let list = vault::get_profiles(p).unwrap();
        assert_eq!((list.len(), list[0].name.as_str(), list[0].status), (1, new, CredentialStatus::Ready));
        vault::rename(p, new, "Main").unwrap();
    }
}

#[test]
fn concurrent_changes_keep_the_vault_whole() {
    let sb = Sandbox::new("race");
    let p = &sb.paths;
    sb.login(CREDS);
    vault::import(p, "Kept").unwrap();
    for i in 0..20 {
        vault::import(p, &format!("Old{i}")).unwrap();
    }
    std::thread::scope(|s| {
        s.spawn(|| (0..20).for_each(|i| assert_eq!(vault::import(p, &format!("New{i}")).unwrap(), format!("New{i}"))));
        s.spawn(|| (0..20).for_each(|i| vault::remove(p, &format!("Old{i}")).unwrap()));
    });
    let list = vault::get_profiles(p).unwrap();
    assert_eq!(list.len(), 21);
    assert!(list.iter().all(|i| !i.name.starts_with("Old") && i.status == CredentialStatus::Ready));
}

#[test]
fn reads_csharp_style_profiles_json() {
    let sb = Sandbox::new("csjson");
    let p = &sb.paths;
    fs::create_dir_all(&p.vault_root).unwrap();
    fs::write(
        p.profiles_file(),
        "\u{feff}{\n  \"profiles\": {\n    \"Main\": {\n      \"displayName\": \"Oak\",\n      \"importedAt\": \"2026-11-30T19:01:02.1234567\\u002B01:00\",\n      \"lastPlayedAt\": null\n    }\n  }\n}",
    )
    .unwrap();
    let profiles = vault::get_profiles(p).unwrap();
    assert_eq!(profiles[0].imported_at, "2026-11-30T19:01:02.1234567+01:00");
    assert_eq!(profiles[0].status, CredentialStatus::Missing);
    vault::save_profiles(p, &vault::read_profiles(p).unwrap()).unwrap();
    assert!(fs::read_to_string(p.profiles_file()).unwrap().contains("\"lastPlayedAt\": null"));
}

#[test]
fn capture_flag_round_trip() {
    let sb = Sandbox::new("capture");
    let p = &sb.paths;
    assert!(!runelite::is_capture_enabled(p).unwrap());
    runelite::set_capture_enabled(p, true).unwrap();
    assert!(runelite::is_capture_enabled(p).unwrap());

    fs::write(&p.runelite_settings, r#"{"clientArguments":["--debug","", 5, "--insecure-write-credentials"],"jvmArguments":["-Xmx1g"],"other":true}"#).unwrap();
    runelite::set_capture_enabled(p, true).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p.runelite_settings).unwrap()).unwrap();
    assert_eq!(v["clientArguments"], serde_json::json!(["--debug", "--insecure-write-credentials"]));
    assert_eq!((v["jvmArguments"][0].as_str(), v["other"].as_bool()), (Some("-Xmx1g"), Some(true)));

    runelite::set_capture_enabled(p, false).unwrap();
    assert!(!runelite::is_capture_enabled(p).unwrap());

    fs::write(&p.runelite_settings, "[1,2]").unwrap();
    runelite::set_capture_enabled(p, false).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p.runelite_settings).unwrap()).unwrap();
    assert_eq!(v, serde_json::json!({"clientArguments": [], "jvmArguments": []}));
}

#[test]
fn add_account_flow_and_play_errors() {
    let sb = Sandbox::new("flow");
    let p = &sb.paths;
    assert_eq!(runelite::prepare_login(p).unwrap(), "No live credentials.properties to clear.");
    assert!(!runelite::has_captured_credentials(p));
    sb.login(CREDS);
    assert!(runelite::has_captured_credentials(p));
    runelite::set_capture_enabled(p, true).unwrap();
    assert_eq!(runelite::complete_add_account(p, "").unwrap(), "OakEmber");
    assert!(!p.live_creds.exists() && !runelite::is_capture_enabled(p).unwrap());

    assert_eq!(runelite::play(p, "Nope").unwrap_err(), "Unknown profile 'Nope'.");
    assert!(runelite::play(p, "OakEmber").unwrap_err().starts_with("RuneLite not found at "));
    fs::remove_file(p.cred_path("OakEmber")).unwrap();
    assert_eq!(runelite::play(p, "OakEmber").unwrap_err(), "Vault credentials missing for 'OakEmber'. Capture this character again.");
    assert!(runelite::start_jagex_launcher(p).unwrap_err().starts_with("Jagex Launcher not found at "));
}

// ---- Interop with the C# app. Run with JX_INTEROP_DIR set; see .local/interop. ----

fn interop_root() -> PathBuf {
    PathBuf::from(std::env::var("JX_INTEROP_DIR").expect("set JX_INTEROP_DIR"))
}

/// Reads the vault the C# app wrote into $JX_INTEROP_DIR/from-csharp.
#[test]
#[ignore]
fn interop_read_csharp_vault() {
    let p = paths_in(&interop_root().join("from-csharp"));
    let list = vault::get_profiles(&p).unwrap();
    let summary: Vec<_> = list.iter().map(|i| (i.name.as_str(), i.display_name.as_str(), i.status)).collect();
    assert_eq!(summary, [("CsAlt", "Cs Alt", CredentialStatus::Ready), ("CsMain", "Cs Main", CredentialStatus::Ready)]);
    assert!(list.iter().all(|i| chrono::DateTime::parse_from_rfc3339(&i.imported_at).is_ok()));
    assert!(runelite::is_capture_enabled(&p).unwrap());
}

/// Writes a vault into $JX_INTEROP_DIR/from-rust for the C# app to read.
#[test]
#[ignore]
fn interop_write_rust_vault() {
    let root = interop_root().join("from-rust");
    let _ = fs::remove_dir_all(&root);
    let p = paths_in(&root);
    fs::create_dir_all(p.live_creds.parent().unwrap()).unwrap();
    for (name, display) in [("RsMain", "Rs Main"), ("RsAlt", "Rs Alt")] {
        fs::write(&p.live_creds, CREDS.replace("Oak Ember", display)).unwrap();
        vault::import(&p, name).unwrap();
    }
    runelite::set_capture_enabled(&p, true).unwrap();
    let mut profiles = vault::read_profiles(&p).unwrap();
    profiles.get_mut("RsMain").unwrap().last_played_at = Some(vault::now_iso());
    vault::save_profiles(&p, &profiles).unwrap();
}

/// Read-only: lists the real vault's statuses (counts only, no names or tokens).
#[test]
#[ignore]
fn real_vault_statuses() {
    let list = vault::get_profiles(&Paths::from_env()).unwrap();
    let count = |s| list.iter().filter(|i| i.status == s).count();
    println!(
        "profiles={} ready={} missing={} reimport={} capture={:?}",
        list.len(),
        count(CredentialStatus::Ready),
        count(CredentialStatus::Missing),
        count(CredentialStatus::NeedsReimport),
        runelite::is_capture_enabled(&Paths::from_env())
    );
}

// ---- Pair transfer ----

use crate::pair;

#[test]
fn pair_urls_and_codes() {
    assert_eq!(pair::endpoint_from_url(" HTTPS://Ab-1.trycloudflare.com/x?y#z ").unwrap(), "https://ab-1.trycloudflare.com/pair");
    assert_eq!(pair::endpoint_from_url("http://localhost:5/").unwrap(), "http://localhost:5/pair");
    assert_eq!(pair::endpoint_from_url("http://[::1]:5").unwrap(), "http://[::1]:5/pair");
    assert_eq!(pair::endpoint_from_url("http://10.0.0.1").unwrap_err(), "Pair URL must use https.");
    assert_eq!(pair::endpoint_from_url("ftp://x").unwrap_err(), "Enter the pair URL from the sending PC.");
    assert_eq!(pair::endpoint_from_url("example.com").unwrap_err(), "Enter the pair URL from the sending PC.");
    assert_eq!(
        pair::find_tunnel_url("INF |  https://www.cloudflare.com  | https://quiet-river-12.trycloudflare.com  |").as_deref(),
        Some("https://quiet-river-12.trycloudflare.com")
    );
    assert_eq!(pair::find_tunnel_url("https://api.trycloudflare.com.evil/"), Some("https://api.trycloudflare.com".into()));
    assert_eq!(pair::find_tunnel_url("no url here"), None);
    let codes: std::collections::HashSet<_> = (0..50).map(|_| pair::create_code()).collect();
    assert!(codes.len() > 45 && codes.iter().all(|c| c.len() == 8));
}

fn package() -> pair::Package {
    pair::Package { profile_name: "Main".into(), display_name: "Oak Ember".into(), credentials: CREDS.into() }
}

#[test]
fn pair_loopback_transfer() {
    let sb = Sandbox::new("pair-ok");
    let (tx, rx) = std::sync::mpsc::channel();
    let share = pair::Share::serve(package(), "12345678".into(), move |r| tx.send(r).unwrap()).unwrap();
    let url = format!("http://127.0.0.1:{}", share.port);

    let get = ureq::get(&url).call().unwrap().body_mut().read_to_string().unwrap();
    assert!(get.starts_with("Pair transfer is ready."));

    assert_eq!(pair::receive(&sb.paths, &url, " 12345678 ", "").unwrap(), "OakEmber");
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(), "Pair transfer completed.");
    assert!(share.is_closed());
    let list = vault::get_profiles(&sb.paths).unwrap();
    assert_eq!((list[0].display_name.as_str(), list[0].status), ("Oak Ember", CredentialStatus::Ready));
    // One-time: the second receive fails.
    assert!(pair::receive(&sb.paths, &url, "12345678", "").is_err());
}

#[test]
fn pair_wrong_codes_close_the_share() {
    let sb = Sandbox::new("pair-bad");
    let (tx, rx) = std::sync::mpsc::channel();
    let share = pair::Share::serve(package(), "12345678".into(), move |r| tx.send(r).unwrap()).unwrap();
    let url = format!("http://127.0.0.1:{}", share.port);
    assert_eq!(pair::receive(&sb.paths, &url, "", "").unwrap_err(), "Pair code is required.");
    for _ in 0..4 {
        assert_eq!(pair::receive(&sb.paths, &url, "00000000", "").unwrap_err(), "Pair code did not match.");
    }
    assert_eq!(pair::receive(&sb.paths, &url, "00000000", "").unwrap_err(), "Too many failed attempts. Pair share closed.");
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(), "Pair share closed after too many failed code attempts.");
    assert!(pair::receive(&sb.paths, &url, "12345678", "").is_err());
    assert!(vault::get_profiles(&sb.paths).unwrap().is_empty());
}

#[test]
fn pair_rejects_bad_requests() {
    let share = pair::Share::serve(package(), "12345678".into(), |_| {}).unwrap();
    let url = format!("http://127.0.0.1:{}", share.port);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let status = |r: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>| r.unwrap().status().as_u16();
    assert_eq!(status(agent.post(format!("{url}/other")).send("{}")), 404);
    assert_eq!(status(agent.post(format!("{url}/pair")).send("not json")), 400);
    assert_eq!(status(agent.post(format!("{url}/pair")).send("x".repeat(3000))), 400);
    assert!(!share.is_closed());
}

/// Receives from the C# share at $JX_PAIR_URL (code 24681357).
#[test]
#[ignore]
fn interop_receive_from_csharp() {
    let sb = Sandbox::new("pair-cs");
    let url = std::env::var("JX_PAIR_URL").expect("set JX_PAIR_URL");
    assert_eq!(pair::receive(&sb.paths, &url, "24681357", "").unwrap(), "CsShared");
    let list = vault::get_profiles(&sb.paths).unwrap();
    assert_eq!((list[0].display_name.as_str(), list[0].status), ("Cs Shared", CredentialStatus::Ready));
}

/// Shares to C#: writes the URL to $JX_INTEROP_DIR/rust-share.txt (code 13572468), waits for the handoff.
#[test]
#[ignore]
fn interop_share_to_csharp() {
    let (tx, rx) = std::sync::mpsc::channel();
    let pkg = pair::Package {
        profile_name: "RsShared".into(),
        display_name: "Rs Shared".into(),
        credentials: CREDS.replace("Oak Ember", "Rs Shared"),
    };
    let share = pair::Share::serve(pkg, "13572468".into(), move |r| tx.send(r).unwrap()).unwrap();
    fs::write(interop_root().join("rust-share.txt"), format!("http://127.0.0.1:{}", share.port)).unwrap();
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(90)).unwrap(), "Pair transfer completed.");
}

/// Real cloudflared tunnel with synthetic credentials. Uses the cached cloudflared from the real vault.
/// Flaky by nature: quick tunnels sometimes never get an edge route (Cloudflare error 1033), C# app included.
#[test]
#[ignore]
fn tunnel_end_to_end() {
    let (sender, receiver) = (Sandbox::new("tunnel-send"), Sandbox::new("tunnel-recv"));
    fs::create_dir_all(sender.paths.tools_dir()).unwrap();
    fs::copy(Paths::from_env().tools_dir().join("cloudflared.exe"), sender.paths.tools_dir().join("cloudflared.exe")).unwrap();
    sender.login(CREDS);
    vault::import(&sender.paths, "Main").unwrap();

    let started = std::time::Instant::now();
    let share = pair::start_share(&sender.paths, "Main", |_| {}).unwrap();
    println!("tunnel {} after {:?}", share.tunnel_url, started.elapsed());
    // A fresh trycloudflare hostname takes a moment to exist, and Windows caches a too-early "no such host".
    std::thread::sleep(std::time::Duration::from_secs(20));
    let mut last = String::new();
    for _ in 0..20 {
        match pair::receive(&receiver.paths, &share.tunnel_url, &share.code, "") {
            Ok(name) => {
                println!("received as {name} after {:?}", started.elapsed());
                assert!(share.is_closed());
                return;
            }
            Err(e) => last = e,
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    panic!("never received: {last}");
}

#[test]
fn paste_pair_info() {
    use crate::ui::parse_pair;
    let (url, code) = parse_pair("Pair URL: https://a-b.trycloudflare.com\r\nPair code: 12345678");
    assert_eq!((url.as_deref(), code.as_deref()), (Some("https://a-b.trycloudflare.com"), Some("12345678")));
    // Digits inside the URL or longer runs are not the code.
    assert_eq!(parse_pair("https://x12345678.trycloudflare.com 123456789"), (Some("https://x12345678.trycloudflare.com".into()), None));
    assert_eq!(parse_pair("nothing here"), (None, None));
}

#[test]
fn classifies_jagex_session_responses() {
    use crate::jagex::parse_characters;
    let list = r#"[{"accountId":"123","displayName":"Oak","userHash":"x"}]"#;
    assert_eq!(parse_characters(200, list).unwrap().unwrap()[0].id, "123");
    assert_eq!(parse_characters(401, "").unwrap(), None);
    assert!(parse_characters(503, "").is_err());
    assert!(parse_characters(200, "not json").is_err());
}

#[test]
fn parses_jagex_redirects() {
    use crate::jagex::{is_redirect, redirect_params};
    let q = redirect_params("https://secure.runescape.com/m=weblogin/launcher-redirect?code=a%2Bb&state=s1");
    assert_eq!((q["code"].as_str(), q["state"].as_str()), ("a+b", "s1"));
    let j = redirect_params("jagex:code=c1,state=s2,intent=social_auth");
    assert_eq!((j["code"].as_str(), j["state"].as_str()), ("c1", "s2"));
    let f = redirect_params("http://localhost/#code=x&id_token=h.p.s&state=s3");
    assert_eq!((f["id_token"].as_str(), f["state"].as_str()), ("h.p.s", "s3"));
    assert_eq!(redirect_params("http://localhost/#error=login_required&state=s")["error"], "login_required");
    assert!(is_redirect("http://localhost/#code=1") && is_redirect("jagex:code=1") && !is_redirect("http://localhost.evil.com/"));
    assert!(!is_redirect("https://account.jagex.com/oauth2/auth?redirect_uri=http://localhost"));
}

#[test]
fn sessions_land_in_every_profile_of_a_character() {
    use crate::jagex::{Character, SignedIn, save_characters};
    let sb = Sandbox::new("sessions");
    let p = &sb.paths;
    for (name, id) in [("Main", "c1"), ("MainCopy", "c1"), ("Other", "c9"), ("Removed", "c2")] {
        sb.login(&CREDS.replace("JX_CHARACTER_ID=c", &format!("JX_CHARACTER_ID={id}")));
        vault::import(p, name).unwrap();
    }
    vault::remove(p, "Removed").unwrap();
    let session = |name: &str| vault::parse_jx(&vault::read_vault_credentials(&p.cred_path(name)).unwrap()).unwrap()["JX_SESSION_ID"].clone();
    let character = |id: &str, name: &str| Character { id: id.into(), display_name: name.into() };
    let signed = SignedIn { session_id: "new".into(), characters: vec![character("c1", "Oak Ember"), character("c2", "Removed")] };

    assert_eq!(save_characters(p, &signed, false).unwrap(), ["Main", "MainCopy"]);
    assert_eq!((session("Main"), session("MainCopy"), session("Other")), ("new".into(), "new".into(), "s".into()));
    assert!(!vault::read_profiles(p).unwrap().contains("Removed") && !p.cred_path("Removed").exists());

    assert_eq!(save_characters(p, &signed, true).unwrap(), ["Main", "MainCopy", "Removed"]);
    assert_eq!(session("Removed"), "new");
}

#[test]
fn stored_sign_ins() {
    use crate::jagex::{Account, load_account, save_account, sign_out};
    let sb = Sandbox::new("sign-ins");
    let p = &sb.paths;
    sign_out(p).unwrap(); // nothing to delete yet
    assert!(load_account(p, "a-1").unwrap().is_none());
    assert!(load_account(p, "../profiles").is_err());

    let account = Account { token: "t1".into(), characters: vec!["c1".into(), "c2".into()] };
    save_account(p, "a-1", &account).unwrap();
    let file = p.vault_root.join("jagex/a-1.dat");
    assert!(!fs::read_to_string(&file).unwrap().contains("t1"));
    let loaded = load_account(p, "a-1").unwrap().unwrap();
    assert_eq!((loaded.token, loaded.characters), (account.token.clone(), account.characters.clone()));

    // From before the character list.
    vault::write_vault_credentials(&file, "t0").unwrap();
    let old = load_account(p, "a-1").unwrap().unwrap();
    assert_eq!((old.token.as_str(), old.characters.len()), ("t0", 0));

    // Unreadable, but a new sign-in can replace it.
    fs::write(&file, "JagexSwitcher-DPAPI:v1\nnot-base64!").unwrap();
    assert!(load_account(p, "a-1").is_err());
    save_account(p, "a-1", &account).unwrap();
    assert_eq!(load_account(p, "a-1").unwrap().unwrap().token, "t1");

    let webview = p.vault_root.join("webview");
    fs::create_dir_all(webview.join("EBWebView")).unwrap();
    fs::write(webview.join("EBWebView/Cookies"), "x").unwrap();
    sb.login(CREDS);
    vault::import(p, "Main").unwrap();
    sign_out(p).unwrap();
    assert!(!file.exists() && !file.parent().unwrap().exists() && !webview.exists());
    assert_eq!(vault::get_profiles(p).unwrap().len(), 1);
}

/// Live: renews every saved profile through the stored Jagex sign-ins. `cargo test live_refresh -- --ignored --nocapture`
#[test]
#[ignore]
fn live_refresh() {
    let paths = crate::vault::Paths::from_env();
    // The priority list on every saved profile, as Play runs it, then proof the session in the file works.
    let names: Vec<String> = crate::vault::read_profiles(&paths).unwrap().sorted().into_iter().map(|(n, _)| n.clone()).collect();
    for name in names {
        let started = std::time::Instant::now();
        let env = crate::vault::parse_jx(&crate::vault::read_vault_credentials(&paths.cred_path(&name)).unwrap()).unwrap();
        let valid_before = crate::jagex::characters(&env["JX_SESSION_ID"]).unwrap().is_some();
        let renewed = crate::jagex::renew_character(&paths, &env["JX_CHARACTER_ID"], true).unwrap();
        let env = crate::vault::parse_jx(&crate::vault::read_vault_credentials(&paths.cred_path(&name)).unwrap()).unwrap();
        let chars = crate::jagex::characters(&env["JX_SESSION_ID"]).unwrap();
        println!(
            "{name}: valid before={valid_before}, renewed={renewed} in {:?}, valid after={}",
            started.elapsed(),
            chars.is_some_and(|c| c.iter().any(|c| c.id == env["JX_CHARACTER_ID"]))
        );
    }
}
