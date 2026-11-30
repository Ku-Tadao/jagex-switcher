#![allow(dead_code)] // ponytail: lifted once the phase 3 UI calls everything
mod pair;
mod runelite;
mod vault;

#[cfg(test)]
mod tests;

fn main() {
    if std::env::args().any(|a| a == "--self-check") {
        match self_check() {
            Ok(()) => println!("Self-check passed."),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    // ponytail: UI lands in phase 3; until then this binary only runs the self-check.
    eprintln!("Jagex Switcher (Rust) - UI not built yet. Run with --self-check.");
}

/// Same checks as the C# `--self-check`.
fn self_check() -> vault::Result<()> {
    let env = vault::parse_jx(
        "JX_DISPLAY_NAME=SelfCheck\nJX_SESSION_ID=session\nJX_CHARACTER_ID=character\nJX_ACCESS_TOKEN=abc=123\nJX_REFRESH_TOKEN=refresh\nNOT_JX=ignored\nJX_EMPTY=\n# comment",
    )?;
    if env.len() != 6 || env["JX_DISPLAY_NAME"] != "SelfCheck" || env["JX_ACCESS_TOKEN"] != "abc=123" || env["JX_EMPTY"] != "" {
        return Err("JX environment parse self-check failed.".into());
    }
    let code = pair::create_code();
    if code.len() != 8 || !code.bytes().all(|b| b.is_ascii_digit()) || pair::endpoint_from_url("https://example.trycloudflare.com")? != "https://example.trycloudflare.com/pair" {
        return Err("Pair transfer self-check failed.".into());
    }
    if pair::endpoint_from_url("http://example.com").is_ok() || pair::endpoint_from_url("http://127.0.0.1:9999")? != "http://127.0.0.1:9999/pair" {
        return Err("Pair URL scheme self-check failed.".into());
    }
    let taken = |n: &str| ["Main", "SelfCheck"].iter().any(|t| t.eq_ignore_ascii_case(n));
    if vault::resolve_available_name("Self Check", taken) != "SelfCheck_2" || vault::resolve_available_name("", taken) != "Profile" {
        return Err("Profile name resolution self-check failed.".into());
    }
    if vault::dpapi::unprotect(&vault::dpapi::protect(b"dpapi")?)? != b"dpapi" {
        return Err("DPAPI self-check failed.".into());
    }
    Ok(())
}
