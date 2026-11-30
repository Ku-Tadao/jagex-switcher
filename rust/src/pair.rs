//! Pair transfer: share a saved profile with another PC through a one-time cloudflared tunnel and an 8-digit code.
//! Wire format matches the C# app, so either app can send to the other.

use crate::vault::{self, Paths, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

const CLOUDFLARED_URL: &str = "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe";
const MAX_FAILED_ATTEMPTS: u32 = 5;
const SESSION_TTL: Duration = Duration::from_secs(15 * 60);
const TUNNEL_WAIT: Duration = Duration::from_secs(30);
const RECEIVE_TIMEOUT: Duration = Duration::from_secs(20);
const READY_TEXT: &str = "Pair transfer is ready. Use Jagex Switcher Receive Pair with the pairing code.";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Package {
    #[serde(rename = "profileName", default)]
    pub profile_name: String,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    #[serde(default)]
    pub credentials: String,
}

#[derive(Serialize, Deserialize)]
struct PairRequest {
    #[serde(default)]
    code: Option<String>,
}

/// Uniform 8-digit code from the OS CSPRNG.
pub fn create_code() -> String {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    const RANGE: u32 = 100_000_000;
    let limit = u32::MAX - u32::MAX % RANGE;
    loop {
        let mut bytes = [0u8; 4];
        // SAFETY: fills a stack buffer we own.
        let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        assert!(status.is_ok(), "BCryptGenRandom failed");
        let n = u32::from_le_bytes(bytes);
        if n < limit {
            return format!("{:08}", n % RANGE);
        }
    }
}

/// `https://host[:port]/anything` -> `https://host[:port]/pair`. Plain http only for loopback.
pub fn endpoint_from_url(url: &str) -> Result<String> {
    let bad = || "Enter the pair URL from the sending PC.".to_string();
    let url = url.trim();
    let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(bad());
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    let host = authority.rsplit_once('@').map_or(authority.as_str(), |(_, h)| h);
    let host = if host.starts_with('[') { host.split(']').next().map(|h| &h[1..]).unwrap_or_default() } else { host.split(':').next().unwrap_or_default() };
    if host.is_empty() || authority.contains(char::is_whitespace) {
        return Err(bad());
    }
    let loopback = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if scheme == "http" && !loopback {
        return Err("Pair URL must use https.".into());
    }
    Ok(format!("{scheme}://{authority}/pair"))
}

fn codes_match(expected: &str, candidate: Option<&str>) -> bool {
    let (a, b) = (expected.as_bytes(), candidate.unwrap_or_default().trim().as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---- Sending side ----

struct Shared {
    /// Taken on close so the socket is released and late requests are refused at once.
    server: Mutex<Option<Arc<tiny_http::Server>>>,
    package: Package,
    code: String,
    closed: AtomicBool,
    failed: AtomicU32,
    cloudflared: Mutex<Option<Child>>,
    on_closed: Box<dyn Fn(String) + Send + Sync>,
}

impl Shared {
    fn close(&self, reason: Option<&str>) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(server) = self.server.lock().unwrap().take() {
            server.unblock();
        }
        if let Some(mut child) = self.cloudflared.lock().unwrap().take() {
            // ponytail: kills cloudflared itself, not a tree; it starts no children of its own.
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(reason) = reason {
            (self.on_closed)(reason.to_string());
        }
    }

    fn handle(&self, mut request: tiny_http::Request) {
        use tiny_http::Method;
        let reply = |request: tiny_http::Request, status: u16, body: String, json: bool| {
            let kind = if json { "application/json; charset=utf-8" } else { "text/plain; charset=utf-8" };
            let header = tiny_http::Header::from_bytes("Content-Type", kind).unwrap();
            let _ = request.respond(tiny_http::Response::from_string(body).with_status_code(status).with_header(header));
        };

        if *request.method() == Method::Get {
            return reply(request, 200, READY_TEXT.into(), false);
        }
        if *request.method() != Method::Post || request.url().split('?').next() != Some("/pair") {
            return reply(request, 404, "Not found.".into(), false);
        }
        let mut body = String::new();
        let sized = request.body_length().is_some_and(|n| (1..=2048).contains(&n));
        if !sized || request.as_reader().take(2048).read_to_string(&mut body).is_err() {
            return reply(request, 400, "Bad pair request.".into(), false);
        }
        let Ok(pair) = serde_json::from_str::<PairRequest>(&body) else {
            return reply(request, 400, "Bad pair request.".into(), false);
        };
        if self.closed.load(Ordering::SeqCst) {
            return reply(request, 410, "Pair share closed.".into(), false);
        }
        if !codes_match(&self.code, pair.code.as_deref()) {
            if self.failed.fetch_add(1, Ordering::SeqCst) + 1 >= MAX_FAILED_ATTEMPTS {
                reply(request, 403, "Too many failed attempts. Pair share closed.".into(), false);
                return self.close(Some("Pair share closed after too many failed code attempts."));
            }
            thread::sleep(Duration::from_millis(750));
            return reply(request, 403, "Pair code did not match.".into(), false);
        }
        reply(request, 200, serde_json::to_string_pretty(&self.package).unwrap_or_default(), true);
        self.close(Some("Pair transfer completed."));
    }
}

/// A running share. Dropping it closes the server and the tunnel without firing `on_closed`.
pub struct Share {
    shared: Arc<Shared>,
    pub code: String,
    pub port: u16,
    pub tunnel_url: String,
}

impl Share {
    /// Serves `package` on a free loopback port. No tunnel yet; `start_share` adds one.
    pub fn serve(package: Package, code: String, on_closed: impl Fn(String) + Send + Sync + 'static) -> Result<Self> {
        let server = tiny_http::Server::http("127.0.0.1:0").map_err(|e| format!("Could not open a local port: {e}"))?;
        let port = server.server_addr().to_ip().map(|a| a.port()).ok_or("Could not open a local port.")?;
        let server = Arc::new(server);
        let shared = Arc::new(Shared {
            server: Mutex::new(Some(server.clone())),
            package,
            code: code.clone(),
            closed: AtomicBool::new(false),
            failed: AtomicU32::new(0),
            cloudflared: Mutex::new(None),
            on_closed: Box::new(on_closed),
        });
        let serving = shared.clone();
        thread::spawn(move || {
            // Ends when close() unblocks it; dropping `server` here then closes the socket.
            for request in server.incoming_requests() {
                let handler = serving.clone();
                // One thread per request so a wrong-code delay never blocks the next request.
                thread::spawn(move || handler.handle(request));
            }
        });
        Ok(Self { shared, code, port, tunnel_url: String::new() })
    }

    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::SeqCst)
    }

    /// Stops sharing without notifying (the user pressed Stop).
    pub fn stop(&self) {
        self.shared.close(None);
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.shared.close(None);
    }
}

/// Blocking: reads the profile, makes sure cloudflared exists (downloading it once), opens the tunnel.
pub fn start_share(paths: &Paths, profile: &str, on_closed: impl Fn(String) + Send + Sync + 'static) -> Result<Share> {
    vault::assert_profile_name(profile)?;
    if !vault::read_profiles(paths)?.contains(profile) {
        return Err(format!("Unknown profile '{profile}'."));
    }
    let cred_path = paths.cred_path(profile);
    if !cred_path.exists() {
        return Err(format!("Vault credentials missing for '{profile}'. Re-import after logging in."));
    }
    let credentials = vault::read_vault_credentials(&cred_path)?;
    let display_name = vault::display_name_from_text(&credentials).filter(|d| !d.is_empty()).ok_or_else(|| {
        format!("Vault credentials for '{profile}' have no JX_DISPLAY_NAME=. Re-import this profile.")
    })?;
    let cloudflared = ensure_cloudflared(paths)?;
    let package = Package { profile_name: profile.into(), display_name, credentials };
    let mut share = Share::serve(package, create_code(), on_closed)?;
    share.tunnel_url = open_tunnel(&share, &cloudflared)?;

    let ttl = Arc::downgrade(&share.shared);
    thread::spawn(move || {
        thread::sleep(SESSION_TTL);
        if let Some(shared) = ttl.upgrade() {
            shared.close(Some("Pair transfer expired after 15 minutes. Create a new pair if you still need it."));
        }
    });
    Ok(share)
}

fn open_tunnel(share: &Share, cloudflared: &PathBuf) -> Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(cloudflared)
        .args(["tunnel", "--url", &format!("http://127.0.0.1:{}", share.port)])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "Could not start cloudflared. Try deleting %APPDATA%\\jagex-account-switcher\\tools\\cloudflared.exe so the app can download a fresh copy.".to_string())?;

    let (tx, rx) = mpsc::channel();
    let pipes: [Box<dyn Read + Send>; 2] = [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
    for pipe in pipes {
        let tx = tx.clone();
        // Keeps draining after the URL shows up so cloudflared never blocks on a full pipe.
        thread::spawn(move || {
            for line in BufReader::new(pipe).split(b'\n').map_while(std::result::Result::ok) {
                let line = String::from_utf8_lossy(&line);
                if let Some(url) = find_tunnel_url(&line) {
                    let _ = tx.send(url);
                }
            }
        });
    }
    drop(tx);
    *share.shared.cloudflared.lock().unwrap() = Some(child);

    match rx.recv_timeout(TUNNEL_WAIT) {
        Ok(url) => Ok(url),
        Err(mpsc::RecvTimeoutError::Timeout) => Err("Timed out waiting for cloudflared to create a trycloudflare URL.".into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("cloudflared exited before creating a tunnel URL.".into()),
    }
}

/// First `https://<label>.trycloudflare.com` in a cloudflared log line.
pub fn find_tunnel_url(line: &str) -> Option<String> {
    const SUFFIX: &str = ".trycloudflare.com";
    let lower = line.to_ascii_lowercase();
    let mut from = 0;
    while let Some(start) = lower[from..].find("https://").map(|i| i + from) {
        let label_start = start + "https://".len();
        let label_len = lower[label_start..].bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'-').count();
        if label_len > 0 && lower[label_start + label_len..].starts_with(SUFFIX) {
            return Some(line[start..label_start + label_len + SUFFIX.len()].to_string());
        }
        from = label_start;
    }
    None
}

fn ensure_cloudflared(paths: &Paths) -> Result<PathBuf> {
    if let Some(local) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("cloudflared.exe"))).filter(|p| p.exists()) {
        return Ok(local);
    }
    let cached = paths.tools_dir().join("cloudflared.exe");
    if cached.exists() {
        return Ok(cached);
    }
    std::fs::create_dir_all(paths.tools_dir()).map_err(|e| format!("Could not create the tools folder: {e}"))?;
    let temp = cached.with_extension("exe.download");
    let download = || -> std::result::Result<(), String> {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(180))).build().into();
        let mut response = agent.get(CLOUDFLARED_URL).call().map_err(|e| e.to_string())?;
        let mut file = std::fs::File::create(&temp).map_err(|e| e.to_string())?;
        std::io::copy(&mut response.body_mut().as_reader(), &mut file).map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&temp, &cached).map_err(|e| e.to_string())
    };
    download().map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("Could not download cloudflared: {e}")
    })?;
    Ok(cached)
}

// ---- Receiving side ----

/// Blocking: fetches the package from the sender and saves it into the vault. Returns the profile name used.
pub fn receive(paths: &Paths, tunnel_url: &str, code: &str, profile_name: &str) -> Result<String> {
    if code.trim().is_empty() {
        return Err("Pair code is required.".into());
    }
    let endpoint = endpoint_from_url(tunnel_url)?;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(RECEIVE_TIMEOUT)).http_status_as_error(false).build().into();
    let request = serde_json::to_string(&PairRequest { code: Some(code.trim().to_string()) }).map_err(|e| e.to_string())?;
    let mut response = agent
        .post(&endpoint)
        .header("Content-Type", "application/json; charset=utf-8")
        .send(request)
        .map_err(|e| format!("Pair transfer failed: {e}"))?;
    let status = response.status();
    let body = response.body_mut().read_to_string().map_err(|e| format!("Pair transfer failed: {e}"))?;
    if !status.is_success() {
        return Err(if body.trim().is_empty() {
            format!("Pair transfer failed: {} {}", status.as_u16(), status.canonical_reason().unwrap_or_default())
        } else {
            body.trim().to_string()
        });
    }
    let package: Package = serde_json::from_str(&body).map_err(|_| "Pair transfer returned an empty response.".to_string())?;
    if package.credentials.trim().is_empty() {
        return Err("Pair transfer returned no credentials.".into());
    }
    let desired = if !profile_name.trim().is_empty() {
        profile_name
    } else if !package.display_name.trim().is_empty() {
        &package.display_name
    } else {
        &package.profile_name
    };
    let name = vault::resolve_profile_name(paths, desired)?;
    vault::save_profile_credentials(paths, &name, &package.credentials)?;
    Ok(name)
}
