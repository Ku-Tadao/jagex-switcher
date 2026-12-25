#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod jagex;
mod pair;
mod runelite;
mod ui;
mod vault;

#[cfg(test)]
mod tests;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--jagex-auth") {
        jagex::run_auth_window(&args[2..]);
    }
    if args.iter().any(|a| a == "--self-check") {
        match self_check() {
            Ok(()) => println!("Self-check passed."),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if !single_instance() {
        return;
    }
    ui::run();
}

/// Holds `Local\JagexSwitcher.SingleInstance` for the process lifetime, like the C# app.
fn single_instance() -> bool {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MessageBoxW};
    use windows::core::w;
    // Debug builds use their own name so they run next to the installed app.
    let name = if cfg!(debug_assertions) { w!(r"Local\JagexSwitcher.SingleInstance.Dev") } else { w!(r"Local\JagexSwitcher.SingleInstance") };
    let created = unsafe { CreateMutexW(None, true, name) };
    if created.is_ok() && unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
        return true; // the handle leaks on purpose; Windows releases it at exit
    }
    unsafe { MessageBoxW(None, w!("Jagex Switcher is already running."), w!("Jagex Switcher"), MB_ICONINFORMATION) };
    false
}

/// Same checks as the C# `--self-check`.
fn self_check() -> vault::Result<()> {
    let env = vault::parse_jx(
        "JX_DISPLAY_NAME=SelfCheck\nJX_SESSION_ID=session\nJX_CHARACTER_ID=character\nJX_ACCESS_TOKEN=abc=123\nJX_REFRESH_TOKEN=refresh\nNOT_JX=ignored\nJX_EMPTY=\n# comment",
    )?;
    if env.len() != 6 || env["JX_DISPLAY_NAME"] != "SelfCheck" || env["JX_ACCESS_TOKEN"] != "abc=123" || !env["JX_EMPTY"].is_empty() {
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
