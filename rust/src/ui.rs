//! Main window: sidebar, artwork stage, toast, busy bar and dialogs.

use crate::{jagex, pair, runelite};
use crate::vault::{self, CredentialStatus, Paths, ProfileInfo};
use chrono::{DateTime, Local};
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollbarMode};
use gpui_kit::component::{Theme, ThemeMode, TitleBar};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

static LANDSCAPE: &[u8] = include_bytes!("../assets/landscape.jpg");
/// The app icon at twice its size in the sidebar, so it stays sharp on scaled displays.
static MARK: &[u8] = include_bytes!("../assets/mark.png");
const LANDSCAPE_SIZE: (f32, f32) = (1536., 1024.);
const SIDEBAR: f32 = 312.;

// Palette slots; the colours live in PALETTE so theme and high contrast switch live.
const CANVAS: usize = 0;
const PANEL: usize = 1;
const RAISED: usize = 2;
const HOVER: usize = 3;
const LINE: usize = 4;
const INK: usize = 5;
const QUIET: usize = 6;
const GOLD: usize = 7;
const SELECTION: usize = 8;
const SELECTION_LINE: usize = 9;
const DANGER: usize = 10;
const READY: usize = 11;
const PRIMARY_INK: usize = 12;
const DANGER_FILL: usize = 13;
/// Text on SELECTION: ink normally, highlight text in high contrast.
const SELECTED_INK: usize = 14;
type Palette = [u32; 15];
// Neutral grounds; selection is a grey step, gold is kept for action and keyboard focus.
const DARK: Palette = [0x0C0C0D, 0x141415, 0x1E1E20, 0x27272A, 0x2C2C2F, 0xF3F0E9, 0xA6A6A6, 0xE8BE74, 0x27272A, 0x3F3F43, 0xF29A93, 0x86D6A0, 0x241A0A, 0x3A1F20, 0xF3F0E9];
const LIGHT: Palette = [0xEEF0F3, 0xFFFFFF, 0xF1F3F5, 0xE6E9ED, 0xDCE1E6, 0x171D22, 0x56636E, 0x855B20, 0xE6E9ED, 0xC9CED4, 0xA5302C, 0x2F7A45, 0x241A0A, 0xFBEAE8, 0x171D22];
// Windows system colour index per slot, as MainWindow.ApplyHighContrast maps them.
const HIGH_CONTRAST: [i32; 15] = [5, 5, 15, 15, 8, 8, 8, 13, 13, 13, 8, 8, 14, 5, 14];

thread_local! {
    static PALETTE: std::cell::Cell<(Palette, bool)> = const { std::cell::Cell::new((DARK, false)) };
}

thread_local! {
    /// False while a dialog is up, so Tab stays inside it.
    static TAB: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Makes a button a Tab stop whose border turns gold when the keyboard focuses it.
/// The button brings the border; a shadow ring would fill clear buttons and clip in scroll areas.
fn focusable(d: Stateful<Div>) -> Stateful<Div> {
    d.when(TAB.get(), |d| d.tab_index(0)).focus_visible(|s| s.border_color(c(GOLD)))
}

fn c(slot: usize) -> Rgba {
    rgb(PALETTE.get().0[slot])
}

fn high_contrast() -> bool {
    PALETTE.get().1
}

fn system_high_contrast() -> bool {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// The palette for the saved theme (0 System, 1 Dark, 2 Light), and whether it is high contrast.
fn palette_for(theme: usize, system_dark: bool) -> (Palette, bool) {
    if system_high_contrast() {
        // COLORREF is 0x00BBGGRR.
        let sys = |i| unsafe { windows::Win32::Graphics::Gdi::GetSysColor(windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX(i)) }.swap_bytes() >> 8;
        return (HIGH_CONTRAST.map(sys), true);
    }
    (if theme == 1 || theme == 0 && system_dark { DARK } else { LIGHT }, false)
}
const AVATARS: [u32; 6] = [0x8A5E1E, 0x1B6B73, 0x8A2F3B, 0x4B3E9E, 0x3F6B36, 0x34578F];

const TEXT_FONT: &str = "Segoe UI Variable Text";
const DISPLAY_FONT: &str = "Segoe UI Variable Display";
const ICON_FONT: &str = "Segoe Fluent Icons";

fn argb(argb: u32) -> Hsla {
    rgba(argb.rotate_left(8)).into()
}

fn canvas(alpha: u8) -> Hsla {
    rgba(0x0B0D1000 | alpha as u32).into()
}

fn icon(glyph: char, size: f32) -> Div {
    div().font_family(ICON_FONT).text_size(px(size)).child(glyph.to_string())
}

fn kbd(text: impl Into<SharedString>) -> Div {
    div().px(px(6.)).py(px(2.)).rounded(px(5.)).bg(c(RAISED)).border_1().border_color(c(LINE)).text_size(px(11.)).text_color(c(QUIET)).child(text.into())
}

/// A status: a dot and a plain word, never a chip.
fn status() -> Div {
    div().flex().items_center().gap_2()
}

fn eyebrow(text: &'static str) -> Div {
    div().text_size(px(12.)).text_color(rgb(0xB4B4B4)).child(text)
}

fn dot(size: f32, color: Rgba) -> Div {
    div().size(px(size)).rounded_full().bg(color)
}

/// A gold bar sliding across its parent, for work of unknown length.
fn progress(id: &'static str, millis: u64) -> impl IntoElement {
    // Every frame redraws the whole window, so cap them.
    let slide = Animation::new(Duration::from_millis(millis)).repeat().with_max_fps(30.);
    div().absolute().top_0().h_full().w(relative(0.3)).rounded_full().bg(c(GOLD)).with_animation(id, slide, |d, t| d.left(relative(-0.3 + 1.3 * t)))
}

fn primary(id: &'static str, height: f32) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .h(px(height))
        .px(px(24.))
        .rounded(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .gap_3()
        .text_color(c(PRIMARY_INK))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .map(|d| {
            if high_contrast() {
                return d.bg(c(GOLD)).hover(|d| d.opacity(0.9)).active(|d| d.opacity(0.7));
            }
            // Flat fills: no gradient, no glow.
            d.bg(rgb(0xE8BE74)).hover(|d| d.bg(rgb(0xF0CD8E))).active(|d| d.bg(rgb(0xD9AC5F)))
        })
        .border_2()
        .border_color(transparent_black())
        .map(focusable)
        .focus_visible(|s| s.border_color(c(PRIMARY_INK)))
}

fn glass(id: &'static str, height: f32) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .h(px(height))
        .px(px(20.))
        .rounded(px(14.))
        .flex()
        .items_center()
        .gap(px(10.))
        .bg(rgb(0x141415))
        .border_1()
        .border_color(rgb(0x45454A))
        .text_color(white())
        .cursor_pointer()
        .hover(|d| d.bg(rgb(0x1E1E20)).border_color(rgb(0x5C5C62)))
        .active(|d| d.bg(rgb(0x27272A)))
        .map(focusable)
}

fn subtle(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .h(px(40.))
        .flex_1()
        .rounded(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .text_size(px(13.))
        .text_color(c(QUIET))
        .cursor_pointer()
        .border_1()
        .border_color(transparent_black())
        .hover(|d| d.bg(c(HOVER)).text_color(c(INK)))
        .active(|d| d.opacity(0.7))
        .map(focusable)
}

// GPUI gradients take two stops; stacked bands make the five-stop overlay.
fn band(top: f32, height: f32, from: u8, to: u8) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(relative(top))
        .h(relative(height))
        .bg(linear_gradient(180., linear_color_stop(canvas(from), 0.), linear_color_stop(canvas(to), 1.)))
}

fn ease_out_cubic(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

fn parse_time(value: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(value).ok().map(|t| t.with_timezone(&Local))
}

/// Same wording as the C# `ProfileInfo.Ago`.
fn ago(time: DateTime<Local>) -> String {
    let span = Local::now() - time;
    let minutes = span.num_minutes();
    match () {
        _ if minutes < 1 => "Just now".into(),
        _ if minutes < 60 => format!("{minutes}m ago"),
        _ if span.num_hours() < 24 => format!("{}h ago", span.num_hours()),
        _ if span.num_days() < 2 => "Yesterday".into(),
        _ if span.num_days() < 30 => format!("{}d ago", span.num_days()),
        _ => time.format("%d %b %Y").to_string(),
    }
}

/// Stable per name, same hash as the C# app so avatars keep their colour.
fn avatar(name: &str) -> u32 {
    let hash = name.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(char::from_u32(c as u32).map_or(c as i32, |c| c.to_ascii_uppercase() as i32)));
    AVATARS[((hash & i32::MAX) as usize) % AVATARS.len()]
}

fn character(p: &ProfileInfo) -> &str {
    if p.display_name.trim().is_empty() { &p.name } else { &p.display_name }
}

type Handler = dyn Fn(&mut Launcher, &mut Window, &mut Context<Launcher>);

/// The one confirmation that deletes nothing, so its button is not red.
const SIGN_IN: &str = "I understand, sign in";

#[derive(Clone)]
enum Dialog {
    Add,
    Capture,
    Manage,
    Transfer,
    Settings,
    Confirm { title: &'static str, message: SharedString, accept: &'static str, back: Option<Box<Dialog>>, action: Rc<Handler> },
    Error(SharedString),
}

impl Dialog {
    fn key(&self) -> usize {
        match self {
            Dialog::Add => 0,
            Dialog::Capture => 1,
            Dialog::Manage => 2,
            Dialog::Transfer => 3,
            Dialog::Settings => 4,
            Dialog::Confirm { .. } => 5,
            Dialog::Error(_) => 6,
        }
    }

    /// Form dialogs show errors inline; the rest hand them to the error dialog.
    fn is_form(&self) -> bool {
        matches!(self, Dialog::Add | Dialog::Manage | Dialog::Transfer | Dialog::Settings)
    }
}

struct Capture {
    name: String,
    stage: usize,
    text: &'static str,
    stable: u32,
}

const THEMES: [&str; 3] = ["System", "Dark", "Light"];

pub struct Launcher {
    paths: Paths,
    profiles: Vec<ProfileInfo>,
    selected: Option<String>,
    list_scroll: ScrollHandle,
    /// Row and name the list last scrolled to.
    shown: Option<(usize, String)>,
    search: Entity<InputState>,
    image: Arc<Image>,
    mark: Arc<Image>,
    capture_on: bool,
    busy: bool,
    toast: Option<SharedString>,
    toast_generation: usize,
    focus: FocusHandle,
    dialog: Option<Dialog>,
    dialog_error: Option<SharedString>,
    receiving: bool,
    advanced: bool,
    keep_capture: bool,
    theme: usize,
    menu: Option<Point<Pixels>>,
    capture: Option<Capture>,
    capture_generation: usize,
    share: Option<pair::Share>,
    share_closed: Arc<Mutex<Option<String>>>,
    profile_name: Entity<InputState>,
    rename_name: Entity<InputState>,
    pair_url: Entity<InputState>,
    pair_code: Entity<InputState>,
    receive_name: Entity<InputState>,
    /// Why the startup check found a session expired, by its `imported_at`: a new session never inherits it.
    expired: HashMap<String, SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl Launcher {
    pub fn new(paths: Paths, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let search = field("Search profiles", window, cx);
        let profile_name = field("Blank uses the character name", window, cx);
        let rename_name = field("", window, cx);
        let pair_url = field("https://\u{2026}.trycloudflare.com", window, cx);
        let pair_code = field("8-digit code", window, cx);
        let receive_name = field("Blank uses the sent name", window, cx);
        let mut subscriptions = vec![cx.subscribe(&search, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        })];
        // The search box is the one Tab stop left behind a dialog's scrim; Tab steps over it.
        subscriptions.push(cx.on_focus(&search.focus_handle(cx), window, |this, window, cx| {
            if this.dialog.is_some() {
                if window.modifiers().shift { window.focus_prev(cx) } else { window.focus_next(cx) }
            }
        }));
        // Enter in any dialog field runs that dialog's primary button.
        for input in [&profile_name, &rename_name, &pair_url, &pair_code, &receive_name] {
            subscriptions.push(cx.subscribe_in(input, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.primary_action(window, cx);
                }
            }));
        }
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| weak.update(cx, |this, cx| this.may_close(cx)).unwrap_or(true));
        // ponytail: 1 s poll, because GPUI only reports ImmersiveColorSet and a high contrast toggle may not send it.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update_in(cx, |this, window, cx| this.apply_theme(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let theme = vault::read_text(&paths.vault_root.join("ui-theme.txt")).ok().and_then(|t| THEMES.iter().position(|n| *n == t.trim())).unwrap_or(0);
        let mut this = Self {
            paths,
            profiles: vec![],
            selected: None,
            list_scroll: ScrollHandle::new(),
            shown: None,
            search,
            image: Arc::new(Image::from_bytes(ImageFormat::Jpeg, LANDSCAPE.to_vec())),
            mark: Arc::new(Image::from_bytes(ImageFormat::Png, MARK.to_vec())),
            capture_on: false,
            busy: false,
            toast: None,
            toast_generation: 0,
            focus: cx.focus_handle(),
            dialog: None,
            dialog_error: None,
            receiving: false,
            advanced: false,
            keep_capture: false,
            theme,
            menu: None,
            capture: None,
            capture_generation: 0,
            share: None,
            share_closed: Arc::default(),
            profile_name,
            rename_name,
            pair_url,
            pair_code,
            receive_name,
            expired: HashMap::new(),
            _subscriptions: subscriptions,
        };
        PALETTE.set(([0; 15], false)); // no palette yet, so the first apply always runs
        this.apply_theme(window, cx);
        this.focus.focus(window, cx);
        this.reload(cx);
        // Open on the most recently played profile so Enter resumes the last session.
        this.selected = this.profiles.iter().filter_map(|p| Some((parse_time(&p.last_played_at)?, &p.name))).max().map(|(_, n)| n.clone());
        if !cfg!(test) {
            this.check_sessions(cx);
        }
        this
    }

    /// Every way of closing the window asks this first. A yes is final: Jagex sign-ins no longer renew after it.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        // Keep credential writes, transfer startup and a rotating sign-in token alive until their result is saved.
        if self.busy || !jagex::stop_token_exchanges() {
            self.status("Wait for the current operation to finish before closing.", cx);
            return false;
        }
        // Never leave capture on (or a share open) behind a closed window.
        if self.capture.take().is_some() {
            let _ = runelite::set_capture_enabled(&self.paths, false);
        }
        self.share = None;
        true
    }

    /// Runs the session priority list for every profile in the background, so expired ones renew before Play
    /// and the rest show as expired. Never opens a Jagex window; Play does that if Jagex asks.
    fn check_sessions(&mut self, cx: &mut Context<Self>) {
        let names: Vec<String> = self.profiles.iter().map(|p| p.name.clone()).collect();
        let paths = self.paths.clone();
        cx.spawn(async move |this, cx| {
            for name in names {
                // The profile may have changed or gone while the ones before it were checked.
                let saved = this.update(cx, |this, _| this.profiles.iter().find(|p| p.name == name && p.status == CredentialStatus::Ready).map(|p| p.imported_at.clone()));
                let Ok(Some(saved)) = saved else { continue };
                let paths = paths.clone();
                let Ok(session) = cx.background_executor().spawn(async move { runelite::ensure_session(&paths, &name, false) }).await else { continue };
                let _ = this.update(cx, |this, cx| {
                    match session {
                        runelite::Session::Expired(reason) if !saved.is_empty() => _ = this.expired.insert(saved, reason.into()),
                        runelite::Session::Renewed => this.reload(cx),
                        _ => return,
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        match vault::get_profiles(&self.paths) {
            Ok(profiles) => self.profiles = profiles,
            Err(e) => self.status(e, cx),
        }
        self.capture_on = runelite::is_capture_enabled(&self.paths).unwrap_or(false);
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    fn matches(&self, cx: &App) -> Vec<&ProfileInfo> {
        let q = self.query(cx);
        self.profiles.iter().filter(|p| p.name.to_lowercase().contains(&q) || p.display_name.to_lowercase().contains(&q)).collect()
    }

    /// The highlighted profile: the remembered one if the search still shows it, else the first match.
    fn current<'a>(&self, matches: &[&'a ProfileInfo]) -> Option<&'a ProfileInfo> {
        let wanted = self.selected.as_deref().unwrap_or_default();
        matches.iter().find(|p| p.name.eq_ignore_ascii_case(wanted)).or(matches.first()).copied()
    }

    fn status(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        self.toast_generation += 1;
        let generation = self.toast_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_generation == generation {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn current_name(&self, cx: &App) -> Option<String> {
        self.current(&self.matches(cx)).map(|p| p.name.clone())
    }

    /// Whether an operation is still running, saying so if it is.
    fn blocked(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy {
            self.status("Wait for the current operation to finish.", cx);
        }
        self.busy
    }

    /// Runs vault / RuneLite work off the UI thread with the busy bar showing.
    /// `done` applies a success and returns the status line; errors go to `fail`.
    fn run<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        op: impl FnOnce(&Paths) -> vault::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) -> String + 'static,
    ) {
        if self.blocked(cx) {
            return;
        }
        self.busy = true;
        cx.notify();
        let paths = self.paths.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { op(&paths) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(value) => {
                        let message = done(this, value, window, cx);
                        this.reload(cx);
                        this.status(message, cx);
                    }
                    Err(e) => {
                        // A failed capture finish already turned capture off in `op`.
                        this.capture = None;
                        this.reload(cx);
                        this.fail(e, window, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.matches(cx);
        let Some(p) = self.current(&matches) else { return };
        if p.status != CredentialStatus::Ready {
            return self.status("Capture this character again before playing; its saved credentials are not ready.", cx);
        }
        let (name, saved, keep) = (p.name.clone(), p.imported_at.clone(), self.keep_capture);
        self.run(
            window,
            cx,
            move |paths| {
                if !keep && runelite::is_capture_enabled(paths)? {
                    runelite::set_capture_enabled(paths, false)?;
                }
                let note = runelite::play(paths, &name)?;
                Ok((name, note))
            },
            move |this, (name, note), _, _| {
                let message = format!("Launched '{name}' in RuneLite{note}.");
                this.expired.remove(&saved);
                this.selected = Some(name);
                message
            },
        );
    }

    fn sidebar(&self, matches: &[&ProfileInfo], current: Option<&ProfileInfo>, cx: &mut Context<Self>) -> Div {
        let query = self.query(cx);
        let empty = if self.profiles.is_empty() {
            "No profiles yet.\nAdd an account to get started.".to_string()
        } else {
            format!("Nothing matches \u{201C}{query}\u{201D}.\nPress Esc to clear the search.")
        };
        div()
            .w(px(SIDEBAR))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .bg(c(PANEL))
            .border_r_1()
            .border_color(c(LINE))
            .px(px(14.))
            .pb(px(14.))
            .child(
                div()
                    .h(px(48.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .pl(px(6.))
                    .child(img(self.mark.clone()).size(px(20.)))
                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(QUIET)).child("Jagex Switcher")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .mt(px(14.))
                    .mb(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(6.))
                            .child(div().font_family(DISPLAY_FONT).text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(c(INK)).child("Profiles"))
                            .child(div().text_size(px(13.)).text_color(c(QUIET)).child(self.profiles.len().to_string())),
                    )
                    .child(Input::new(&self.search).prefix(icon('\u{E721}', 13.).text_color(c(QUIET))).suffix(div().text_size(px(11.)).text_color(c(QUIET)).child("Ctrl F"))),
            )
            .child(
                div()
                    .id("profiles")
                    .role(Role::ListBox)
                    .aria_label("Profiles")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(matches.is_empty(), |d| {
                        d.child(div().mx(px(12.)).my(px(36.)).text_center().text_size(px(13.)).line_height(px(21.)).text_color(c(QUIET)).child(empty))
                    })
                    .children(matches.iter().enumerate().map(|(i, p)| {
                        let selected = current.is_some_and(|c| c.name == p.name);
                        // High contrast puts every line of the selected row in highlight text.
                        let tone = move |slot| c(if selected && high_contrast() { SELECTED_INK } else { slot });
                        let ready = p.status == CredentialStatus::Ready;
                        let expired = ready && self.expired.contains_key(&p.imported_at);
                        let tile = avatar(&p.name);
                        let (name, menu_name, reader_name, weak) = (p.name.clone(), p.name.clone(), p.name.clone(), cx.weak_entity());
                        let subtitle = if !ready { p.status.label().to_string() } else if expired { "Session expired".into() } else if p.display_name.trim().is_empty() { "Ready to play".into() } else { p.display_name.clone() };
                        div()
                            .id(("profile", i))
                            .role(Role::ListBoxOption)
                            .aria_label(format!("{}, {subtitle}", p.name))
                            .aria_selected(selected)
                            .flex()
                            .items_center()
                            .gap_3()
                            .p(px(10.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(transparent_black())
                            .cursor_pointer()
                            .map(|d| if selected { d.bg(c(SELECTION)).border_color(c(SELECTION_LINE)) } else { d.hover(|d| d.bg(c(RAISED))) })
                            // Without this GPUI clicks the middle of the row, which hits another control when the row is scrolled away.
                            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    // A screen reader still reaches the rows behind a dialog, and Manage acts on the selected profile.
                                    if this.dialog.is_some() {
                                        return;
                                    }
                                    this.selected = Some(reader_name.clone());
                                    this.focus.focus(window, cx);
                                    cx.notify();
                                });
                            })
                            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                                this.selected = Some(name.clone());
                                // A clicked row stays put, so a double click lands on it twice.
                                this.shown = this.selected.clone().map(|name| (i, name));
                                this.focus.focus(window, cx);
                                if e.click_count() == 2 {
                                    this.play(window, cx);
                                }
                                cx.notify();
                            }))
                            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                if this.busy || this.capture.is_some() {
                                    return;
                                }
                                this.selected = Some(menu_name.clone());
                                this.shown = this.selected.clone().map(|name| (i, name));
                                this.menu = Some(e.position);
                                this.focus.focus(window, cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .relative()
                                    .flex_none()
                                    .size(px(40.))
                                    .rounded(px(11.))
                                    .bg(rgb(tile))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(white())
                                    .child(p.name.chars().next().map_or("?".into(), |c| c.to_uppercase().to_string()))
                                    .child(dot(11., c(if ready && !expired { READY } else { DANGER })).absolute().right(px(-3.)).bottom(px(-3.)).border_2().border_color(c(PANEL))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_color(tone(INK)).child(p.name.clone()))
                                    .child(div().truncate().text_size(px(12.)).text_color(tone(if ready && !expired { QUIET } else { DANGER })).child(subtitle)),
                            )
                            .children(parse_time(&p.last_played_at).map(|t| div().flex_none().text_size(px(11.)).text_color(tone(QUIET)).child(ago(t))))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .mt(px(12.))
                    .child(
                        div()
                            .id("add")
                            .role(Role::Button)
                            .aria_label("Add account")
                            .aria_keyshortcuts("Control+N")
                            .h(px(40.))
                            .rounded(px(10.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .bg(c(RAISED))
                            .border_1()
                            .border_color(c(LINE))
                            .text_color(c(INK))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(HOVER)))
                            .active(|d| d.opacity(0.7))
                            .map(focusable)
                            .child(icon('\u{E710}', 13.))
                            .child("Add account")
                            .on_click(cx.listener(|this, _, window, cx| this.open(Dialog::Add, window, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(subtle("transfer").aria_label("Transfer").child(icon('\u{E8AB}', 14.)).child("Transfer").on_click(cx.listener(|this, _, window, cx| this.open(Dialog::Transfer, window, cx))))
                            .child(subtle("settings").aria_label("Settings").child(icon('\u{E713}', 14.)).child("Settings").on_click(cx.listener(|this, _, window, cx| this.open(Dialog::Settings, window, cx)))),
                    ),
            )
    }

    fn stage(&self, window: &Window, current: Option<&ProfileInfo>, cx: &mut Context<Self>) -> Div {
        // Cover the stage, anchored top-right.
        let viewport = window.viewport_size();
        let (w, h) = ((viewport.width - px(SIDEBAR)).max(px(1.)), viewport.height);
        let scale = (w / px(LANDSCAPE_SIZE.0)).max(h / px(LANDSCAPE_SIZE.1));

        let content = if let Some(p) = current {
            let ready = p.status == CredentialStatus::Ready;
            let problem = self.expired.get(&p.imported_at).filter(|_| ready);
            let expired = problem.is_some();
            let played = parse_time(&p.last_played_at).map_or("Not played yet".into(), ago);
            let saved = parse_time(&p.imported_at).map_or("Unknown".into(), |t| t.format("%d %b %Y").to_string());
            let detail = |label, value: String| div().flex().flex_col().gap(px(6.)).child(eyebrow(label)).child(div().max_w(px(220.)).truncate().text_size(px(13.)).text_color(white()).child(value));
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(
                    status()
                        .child(dot(8., rgb(if ready && !expired { 0x86D6A0 } else { 0xFF8F86 })))
                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(white()).child(if expired {
                            "Session expired"
                        } else if ready {
                            "Ready to launch"
                        } else {
                            p.status.label()
                        })),
                )
                .child(div().w_full().mt(px(14.)).font_family(DISPLAY_FONT).text_size(px(32.)).font_weight(FontWeight::SEMIBOLD).text_color(white()).truncate().child(character(p).to_string()))
                .child(div().flex().gap(px(32.)).mt(px(14.)).child(detail("Profile", p.name.clone())).child(detail("Last played", played)).child(detail("Saved", saved)))
                .children(problem.map(|reason| div().mt(px(16.)).max_w(px(560.)).text_size(px(13.)).line_height(px(20.)).text_color(rgb(0xC9D0D6)).child(reason.clone())))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .mt(px(28.))
                        .child(if ready {
                            primary("play", 56.).aria_label("Play in RuneLite").aria_keyshortcuts("Enter")
                                .min_w(px(256.))
                                .text_size(px(16.))
                                .child(icon('\u{E768}', 16.))
                                .child("Play in RuneLite")
                                .child(div().ml(px(6.)).px(px(7.)).py(px(2.)).rounded(px(5.)).bg(argb(0x2E241A0A)).text_size(px(11.)).child("Enter"))
                                .on_click(cx.listener(|this, _, window, cx| this.play(window, cx)))
                        } else {
                            // A profile that cannot launch offers the fix as its main action.
                            primary("recapture", 56.).aria_label("Capture again")
                                .min_w(px(256.))
                                .text_size(px(16.))
                                .child(icon('\u{E72C}', 15.))
                                .child("Capture again")
                                .on_click(cx.listener(|this, _, window, cx| this.recapture(window, cx)))
                        })
                        // Play can still renew an expired session, so capturing again stays second.
                        .children(problem.map(|reason| {
                            glass("recapture", 56.)
                                .aria_label("Capture again")
                                .aria_description(reason.clone())
                                .child("Capture again")
                                .on_click(cx.listener(|this, _, window, cx| this.recapture(window, cx)))
                        }))
                        .child(glass("manage", 56.).aria_label("Manage").child(icon('\u{E70F}', 14.)).child("Manage").on_click(cx.listener(|this, _, window, cx| this.open_manage(window, cx)))),
                )
                .with_animation(
                    // Re-runs whenever the shown character changes.
                    SharedString::from(format!("details-{}", p.name)),
                    Animation::new(Duration::from_millis(220)).with_easing(ease_out_cubic),
                    |d, t| d.opacity(t).mt(px(10. * (1. - t))),
                )
                .into_any_element()
        } else if self.profiles.is_empty() {
            div()
                .max_w(px(520.))
                .flex()
                .flex_col()
                .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xE8BE74)).child("WELCOME"))
                .child(div().mt(px(12.)).font_family(DISPLAY_FONT).text_size(px(32.)).font_weight(FontWeight::SEMIBOLD).text_color(white()).child("Make yourself at home."))
                .child(
                    div()
                        .mt(px(14.))
                        .text_size(px(14.))
                        .line_height(px(23.))
                        .text_color(rgb(0xC9D0D6))
                        .child("Save each character once through Jagex Launcher. After that, pick a profile and you're in the game with a single click."),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .mt(px(28.))
                        .child(primary("add-first", 52.).aria_label("Add your first account").text_size(px(15.)).child(icon('\u{E710}', 13.)).child("Add your first account").on_click(cx.listener(|this, _, window, cx| this.open(Dialog::Add, window, cx))))
                        .child(glass("receive", 52.).aria_label("Receive from another PC").child("Receive from another PC").on_click(cx.listener(|this, _, window, cx| {
                            this.receiving = true;
                            this.open(Dialog::Transfer, window, cx)
                        }))),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };

        div()
            .relative()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .bg(black())
            .when(!high_contrast(), |d| d.child(img(self.image.clone()).absolute().top_0().right_0().w(px(LANDSCAPE_SIZE.0) * scale).h(px(LANDSCAPE_SIZE.1) * scale)))
            .child(band(0.0, 0.2, 0x99, 0x00))
            .child(band(0.2, 0.22, 0x00, 0x1A))
            .child(band(0.42, 0.36, 0x1A, 0xD9))
            .child(band(0.78, 0.22, 0xD9, 0xF7))
            .child(div().absolute().top_0().bottom_0().left_0().w(relative(0.6)).bg(linear_gradient(90., linear_color_stop(canvas(0x8C), 0.), linear_color_stop(canvas(0x00), 1.))))
            .when(self.capture_on, |d| {
                d.child(
                    status()
                        .absolute()
                        .left(px(40.))
                        .top(px(56.))
                        .child(dot(8., rgb(0xE8BE74)))
                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xE8BE74)).child("Capture on")),
                )
            })
            .child(div().absolute().left(px(40.)).right(px(40.)).bottom(px(48.)).child(content))
    }
}

fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
}

fn set(input: &Entity<InputState>, value: &str, window: &mut Window, cx: &mut App) {
    let value = value.to_string();
    input.update(cx, |s, cx| s.set_value(value, window, cx));
}

/// Pulls the pair URL and 8-digit code out of whatever the clipboard holds.
pub(crate) fn parse_pair(text: &str) -> (Option<String>, Option<String>) {
    let url = text.split_whitespace().find(|w| w.starts_with("https://") || w.starts_with("http://")).map(str::to_string);
    let rest = url.as_deref().map_or(text.to_string(), |u| text.replace(u, " "));
    let code = rest.split(|c: char| !(c.is_alphanumeric() || c == '_')).find(|w| w.len() == 8 && w.bytes().all(|b| b.is_ascii_digit())).map(str::to_string);
    (url, code)
}

/// One capture poll. `Ok(None)` means a captured session is on disk.
fn capture_poll(paths: &Paths) -> vault::Result<Option<(usize, &'static str)>> {
    let (launcher, runelite_on) = (runelite::is_jagex_launcher_running(), runelite::is_runelite_running());
    if runelite::is_official_client_running() {
        return Err("The official Old School client launched. Choose RuneLite in Jagex Launcher and try again.".into());
    }
    if runelite_on && !launcher {
        return Err("RuneLite is running without Jagex Launcher. Start it through Jagex Launcher to capture a session.".into());
    }
    Ok(if !launcher {
        Some((0, "Waiting for Jagex Launcher\u{2026}"))
    } else if !runelite_on {
        Some((1, "Launcher detected. Start your character in RuneLite."))
    } else if !runelite::has_captured_credentials(paths) {
        Some((2, "RuneLite detected. Waiting for the captured session\u{2026}"))
    } else {
        None
    })
}

/// Turns capture off after a failure, reporting if that fails too.
fn with_cleanup(paths: &Paths, error: String) -> String {
    match runelite::set_capture_enabled(paths, false) {
        Ok(()) => error,
        Err(cleanup) => format!("{error}\nCapture could not be disabled: {cleanup}"),
    }
}

fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(px(13.)).line_height(px(21.)).text_color(c(QUIET)).child(text.into())
}

fn divider() -> Div {
    div().h(px(1.)).bg(c(LINE))
}

fn field(label: &'static str, input: &Entity<InputState>) -> Div {
    div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(c(QUIET)).child(label)).child(Input::new(input).aria_label(label))
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_1()
        .h(px(40.))
        .px(px(16.))
        .rounded(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .bg(c(RAISED))
        .border_1()
        .border_color(c(LINE))
        .text_color(c(INK))
        .cursor_pointer()
        .hover(|d| d.bg(c(HOVER)))
        .active(|d| d.opacity(0.7))
        .map(focusable)
        .child(label)
}

fn row() -> Div {
    div().flex().gap_2()
}

impl Launcher {
    fn open(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_error = None;
        let input = match dialog {
            Dialog::Add => Some(self.profile_name.clone()),
            Dialog::Manage => Some(self.rename_name.clone()),
            Dialog::Transfer if self.receiving => Some(self.pair_url.clone()),
            _ => None,
        };
        match input {
            Some(input) => input.update(cx, |s, cx| s.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
        self.dialog = Some(dialog);
        cx.notify();
    }

    /// Esc, the close button and a scrim click. Closing capture cancels it; closing a confirm goes back.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The captured login is being saved, so it is too late to cancel.
        if matches!(self.dialog, Some(Dialog::Capture)) && self.blocked(cx) {
            return;
        }
        match self.dialog.take() {
            Some(Dialog::Capture) => self.cancel_capture(cx),
            Some(Dialog::Confirm { back: Some(back), .. }) => return self.open(*back, window, cx),
            _ => {}
        }
        self.dialog_error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn fail(&mut self, error: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.toast = None;
        match &self.dialog {
            Some(d) if d.is_form() => self.dialog_error = Some(error.into()),
            _ => self.open(Dialog::Error(error.into()), window, cx),
        }
        cx.notify();
    }

    fn confirm(&mut self, title: &'static str, message: String, accept: &'static str, action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        let back = self.dialog.take().map(Box::new);
        self.open(Dialog::Confirm { title, message: message.into(), accept, back, action: Rc::new(action) }, window, cx);
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Confirm { action, back, .. }) = self.dialog.take() {
            match back {
                Some(back) => self.open(*back, window, cx),
                None => cx.notify(),
            }
            action(self, window, cx);
        }
    }

    fn confirm_overwrite(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>, then: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static) {
        if !name.is_empty() && self.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
            let message = format!("Replace the credentials saved for '{name}'?");
            self.confirm("Replace saved session?", message, "Replace session", move |this, window, cx| then(this, name.clone(), window, cx), window, cx);
        } else {
            then(self, name, window, cx);
        }
    }

    fn accept_or_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog {
            Some(Dialog::Confirm { .. }) => self.accept(window, cx),
            _ => self.close(window, cx),
        }
    }

    /// Enter in a dialog field.
    fn primary_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog {
            Some(Dialog::Add) => self.start_capture(window, cx),
            Some(Dialog::Manage) => self.rename(window, cx),
            Some(Dialog::Transfer) if self.receiving => self.receive(window, cx),
            _ => {}
        }
    }

    fn import(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_overwrite(name, window, cx, |this, name, window, cx| {
            this.run(
                window,
                cx,
                move |paths| runelite::import(paths, &name),
                |this, saved, window, cx| {
                    set(&this.profile_name, "", window, cx);
                    this.dialog = None;
                    let message = format!("Saved '{saved}'. Ready to play.");
                    this.selected = Some(saved);
                    message
                },
            )
        });
    }

    /// Runs the guided capture under the current profile's name. Only a session that can still play is worth asking about.
    fn recapture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.matches(cx);
        let Some(p) = self.current(&matches) else { return };
        let name = p.name.clone();
        if p.status == CredentialStatus::Ready {
            self.confirm_overwrite(name, window, cx, Self::begin_capture);
        } else {
            self.begin_capture(name, window, cx);
        }
    }

    fn jagex_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status("Sign in to Jagex in the window that opened.", cx);
        self.run(
            window,
            cx,
            |paths| {
                let signed = jagex::sign_in(paths)?;
                jagex::save_characters(paths, &signed, true)
            },
            |this, names, _, _| {
                this.dialog = None;
                this.selected = names.first().cloned();
                if names.is_empty() { "Signed in, but this Jagex account has no characters yet.".into() } else { format!("Saved {}. Sessions renew automatically on Play.", names.join(", ")) }
            },
        );
    }

    fn start_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = text(&self.profile_name, cx);
        self.confirm_overwrite(name, window, cx, |this, name, window, cx| this.begin_capture(name, window, cx));
    }

    fn begin_capture(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        // The captured login is saved through run(), which refuses while busy.
        if self.blocked(cx) {
            return;
        }
        if runelite::is_runelite_running() {
            return self.fail("Close RuneLite first. Capture tracks the new client that Jagex Launcher starts.", window, cx);
        }
        if runelite::is_official_client_running() {
            return self.fail("Close the official Old School client first. Capture needs RuneLite.", window, cx);
        }
        let previous = runelite::is_capture_enabled(&self.paths).unwrap_or(false);
        if let Err(e) = runelite::begin_add_account(&self.paths) {
            let _ = runelite::set_capture_enabled(&self.paths, previous);
            return self.fail(e, window, cx);
        }
        self.capture = Some(Capture { name, stage: 0, text: "Opening Jagex Launcher\u{2026}", stable: 0 });
        self.capture_on = true;
        self.capture_generation += 1;
        let generation = self.capture_generation;
        self.open(Dialog::Capture, window, cx);
        self.status("In Jagex Launcher, choose RuneLite and start your character.", cx);
        let paths = self.paths.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let paths = paths.clone();
                let poll = cx.background_executor().spawn(async move { capture_poll(&paths) }).await;
                match this.update_in(cx, |this, window, cx| this.capture_tick(generation, poll, window, cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
        })
        .detach();
    }

    /// Applies one poll; returns whether to keep polling.
    fn capture_tick(&mut self, generation: usize, poll: vault::Result<Option<(usize, &'static str)>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.capture_generation != generation {
            return false;
        }
        let Some(capture) = self.capture.as_mut() else { return false };
        cx.notify();
        match poll {
            Ok(Some((stage, text))) => {
                (capture.stage, capture.text, capture.stable) = (stage, text, 0);
                true
            }
            Ok(None) if capture.stable < 1 => {
                (capture.stage, capture.text, capture.stable) = (3, "Session found. Verifying\u{2026}", 1);
                true
            }
            Ok(None) => {
                // Second stable tick: save it.
                let name = capture.name.clone();
                self.capture_generation += 1;
                self.run(
                    window,
                    cx,
                    move |paths| runelite::complete_add_account(paths, &name).map_err(|e| with_cleanup(paths, e)),
                    |this, saved, window, cx| {
                        this.capture = None;
                        set(&this.profile_name, "", window, cx);
                        this.dialog = None;
                        let message = format!("Saved '{saved}'. Capture is now off.");
                        this.selected = Some(saved);
                        message
                    },
                );
                false
            }
            Err(e) => {
                self.capture = None;
                self.dialog = None;
                let e = with_cleanup(&self.paths, e);
                self.reload(cx);
                self.fail(e, window, cx);
                false
            }
        }
    }

    fn cancel_capture(&mut self, cx: &mut Context<Self>) {
        if self.capture.take().is_some() {
            self.capture_generation += 1;
            let message = match runelite::set_capture_enabled(&self.paths, false) {
                Ok(()) => "Capture cancelled and turned off.".to_string(),
                Err(e) => format!("Capture cancelled, but it could not be turned off: {e}"),
            };
            self.reload(cx);
            self.status(message, cx);
        }
    }

    fn open_manage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.current_name(cx) else { return };
        set(&self.rename_name, &name, window, cx);
        self.rename_name.update(cx, |s, cx| s.select_all(window, cx));
        self.selected = Some(name);
        self.open(Dialog::Manage, window, cx);
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(old), new) = (self.selected.clone(), text(&self.rename_name, cx)) else { return };
        self.run(
            window,
            cx,
            move |paths| vault::rename(paths, &old, &new).map(|()| new),
            |this, new, _, _| {
                this.dialog = None;
                let message = format!("Renamed profile to '{new}'.");
                this.selected = Some(new);
                message
            },
        );
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.current_name(cx) else { return };
        let message = format!("Remove '{name}' and its saved credentials from this PC?");
        self.confirm(
            "Remove profile?",
            message,
            "Remove profile",
            move |this, window, cx| {
                let name = name.clone();
                this.run(
                    window,
                    cx,
                    move |paths| vault::remove(paths, &name).map(|()| name),
                    |this, name, _, _| {
                        this.dialog = None;
                        this.selected = None;
                        format!("Removed '{name}'.")
                    },
                )
            },
            window,
            cx,
        );
    }

    fn forget_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(
            "Forget all profiles?",
            "This deletes every saved profile, its credentials and any Jagex sign-in from this PC. This cannot be undone.".into(),
            "Forget all profiles",
            |this, window, cx| {
                this.share = None;
                let op = |paths: &Paths| {
                    vault::forget_all(paths)?;
                    jagex::sign_out(paths)
                };
                this.run(window, cx, op, |this, (), window, cx| {
                    for input in [&this.profile_name, &this.rename_name, &this.pair_url, &this.pair_code, &this.receive_name] {
                        set(input, "", window, cx);
                    }
                    this.dialog = None;
                    this.selected = None;
                    "All profiles and Jagex sign-ins removed.".into()
                })
            },
            window,
            cx,
        );
    }

    fn open_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.paths.vault_root.clone();
        let opened = std::fs::create_dir_all(&root).map_err(|e| e.to_string()).and_then(|()| runelite::shell_open(&root.to_string_lossy(), None));
        match opened {
            Ok(()) => self.status("Opened vault folder.", cx),
            Err(e) => self.fail(e, window, cx),
        }
    }

    /// Settings tools: a quick RuneLite / capture action whose result is a status line.
    fn tool(&mut self, window: &mut Window, cx: &mut Context<Self>, op: impl FnOnce(&Paths) -> vault::Result<String> + Send + 'static) {
        self.run(window, cx, op, |_, message, _, _| message);
    }

    /// Applies the saved theme, following the system for System and always for high contrast.
    fn apply_theme(&mut self, window: &Window, cx: &mut Context<Self>) {
        let next = palette_for(self.theme, matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark));
        if PALETTE.get() == next {
            return;
        }
        PALETTE.set(next);
        let (p, contrast) = next;
        let brightness = |c: u32| (c >> 16 & 255) + (c >> 8 & 255) + (c & 255);
        let dark = brightness(p[INK]) > brightness(p[CANVAS]);
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        // An always-visible thumb, so a dialog that scrolls says so.
        Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);
        Theme::update(cx, |t| {
            let h = |slot: usize| Hsla::from(rgb(p[slot]));
            (t.colors.scrollbar, t.colors.scrollbar_thumb, t.colors.scrollbar_thumb_hover) = (transparent_black(), h(SELECTION_LINE), h(QUIET));
            t.colors.ring = h(GOLD);
        });
        if contrast {
            // Inputs come from gpui-component's theme; point them at the system colours too.
            Theme::update(cx, |t| {
                let h = |slot: usize| Hsla::from(rgb(p[slot]));
                (t.colors.background, t.colors.foreground, t.colors.border, t.colors.input) = (h(CANVAS), h(INK), h(LINE), h(LINE));
                (t.colors.muted_foreground, t.colors.caret, t.colors.selection) = (h(QUIET), h(INK), h(SELECTION));
            });
        }
        cx.notify();
    }

    fn set_theme(&mut self, theme: usize, window: &mut Window, cx: &mut Context<Self>) {
        let root = &self.paths.vault_root;
        let saved = std::fs::create_dir_all(root).map_err(|e| e.to_string()).and_then(|()| vault::write_atomic(&root.join("ui-theme.txt"), THEMES[theme]));
        match saved {
            Ok(()) => {
                self.theme = theme;
                self.apply_theme(window, cx);
            }
            Err(e) => self.fail(e, window, cx),
        }
        cx.notify();
    }

    fn receive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (url, code, name) = (text(&self.pair_url, cx), text(&self.pair_code, cx), text(&self.receive_name, cx));
        self.dialog_error = None;
        self.status("Contacting the sending PC\u{2026}", cx);
        self.run(
            window,
            cx,
            move |paths| pair::receive(paths, &url, &code, &name),
            |this, received, window, cx| {
                for input in [&this.pair_url, &this.pair_code, &this.receive_name] {
                    set(input, "", window, cx);
                }
                this.dialog = None;
                let message = format!("Received '{received}'. Saved securely on this PC.");
                this.selected = Some(received);
                message
            },
        );
    }

    fn create_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.current_name(cx) else { return };
        self.dialog_error = None;
        self.status("Preparing a secure share. First use downloads Cloudflare Tunnel\u{2026}", cx);
        let closed = self.share_closed.clone();
        *closed.lock().unwrap() = None;
        self.run(
            window,
            cx,
            move |paths| pair::start_share(paths, &name, move |reason| *closed.lock().unwrap() = Some(reason)),
            |this, share, window, cx| {
                this.share = Some(share);
                // The share closes on its own thread; check back each second to tell the user.
                cx.spawn_in(window, async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        let open = this.update(cx, |this, cx| {
                            let reason = this.share_closed.lock().unwrap().take();
                            match (this.share.is_some(), reason) {
                                (true, Some(reason)) => {
                                    this.share = None;
                                    this.status(reason, cx);
                                    false
                                }
                                (open, _) => open,
                            }
                        });
                        if !matches!(open, Ok(true)) {
                            break;
                        }
                    }
                })
                .detach();
                this.copy_pair(cx)
            },
        );
    }

    fn copy_pair(&mut self, cx: &mut Context<Self>) -> String {
        if let Some(share) = &self.share {
            cx.write_to_clipboard(ClipboardItem::new_string(format!("Pair URL: {}\r\nPair code: {}", share.tunnel_url, share.code)));
        }
        "Pair info copied. Keep the app open until the other PC imports it.".into()
    }

    fn stop_share(&mut self, cx: &mut Context<Self>) {
        self.share = None;
        self.status("Pair transfer stopped.", cx);
    }

    fn paste_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clip = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let (url, code) = parse_pair(&clip);
        if url.is_none() && code.is_none() {
            return self.fail("The clipboard has no pair info. Use Copy pair info on the sending PC first.", window, cx);
        }
        self.dialog_error = None;
        if let Some(url) = url {
            set(&self.pair_url, &url, window, cx);
        }
        if let Some(code) = code {
            set(&self.pair_code, &code, window, cx);
        }
        self.status("Pair info pasted.", cx);
    }

    fn segmented(&self, id: &'static str, labels: &[&'static str], active: usize, cx: &mut Context<Self>, select: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + Copy + 'static) -> Div {
        // The grey selection step is lost on the light track.
        let (fill, edge) = if PALETTE.get().0 == LIGHT { (PANEL, QUIET) } else { (SELECTION, SELECTION_LINE) };
        div().flex().gap_1().p(px(4.)).rounded(px(12.)).bg(c(CANVAS)).children(labels.iter().enumerate().map(|(i, label)| {
            div()
                .id((id, i))
                .role(Role::RadioButton)
                .aria_label(*label)
                .aria_toggled(if i == active { Toggled::True } else { Toggled::False })
                .flex_1()
                .h(px(34.))
                .rounded(px(9.))
                .border_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .cursor_pointer()
                .map(|d| if i == active { d.bg(c(fill)).border_color(c(edge)).text_color(c(SELECTED_INK)) } else { d.border_color(transparent_black()).text_color(c(QUIET)).hover(|d| d.bg(c(HOVER))) })
                .map(focusable)
                .child(*label)
                .on_click(cx.listener(move |this, _, window, cx| select(this, i, window, cx)))
        }))
    }

    fn body(&self, dialog: &Dialog, cx: &mut Context<Self>) -> Div {
        let body = div().flex().flex_col().gap(px(14.));
        match dialog {
            Dialog::Add => body
                .child(field("Profile name (optional)", &self.profile_name))
                .child(note("Jagex Launcher opens. Sign in, choose RuneLite and start the character you want to save."))
                .child(primary("capture", 44.).aria_label("Open launcher & capture").text_size(px(14.)).child("Open launcher & capture").on_click(cx.listener(|this, _, window, cx| this.start_capture(window, cx))))
                .child(divider())
                .child(note("Already signed in? This saves the login RuneLite last wrote to this PC."))
                .child(button("import-current", "Import current login").on_click(cx.listener(|this, _, window, cx| {
                    let name = text(&this.profile_name, cx);
                    this.import(name, window, cx)
                })))
                .child(divider())
                .child(note("Experimental: sign in here instead, so sessions renew automatically. Not an official Jagex method."))
                .child(button("jagex-sign-in", "Sign in with Jagex\u{2026}").on_click(cx.listener(|this, _, window, cx| {
                    this.confirm(
                        "Sign in with Jagex?",
                        "The other options only copy a session that Jagex Launcher already created. This one signs in to Jagex directly, the way unofficial launchers do, and keeps an encrypted sign-in token on this PC to renew sessions. Jagex does not officially support this, so it is a grey area. Use it at your own risk.".into(),
                        SIGN_IN,
                        |this, window, cx| this.jagex_sign_in(window, cx),
                        window,
                        cx,
                    )
                }))),
            Dialog::Capture => {
                let stage = self.capture.as_ref().map_or(0, |c| c.stage);
                let steps = ["Sign in to Jagex Launcher", "Choose RuneLite and start your character", "We save the session automatically"];
                body.children(steps.iter().enumerate().map(|(i, step)| {
                    let mark = div().size(px(24.)).flex_none().rounded_full().flex().items_center().justify_center().text_size(px(12.));
                    let mark = if i < stage {
                        mark.bg(c(READY)).text_color(c(PRIMARY_INK)).child("\u{2713}")
                    } else if i == stage {
                        mark.border_2().border_color(c(GOLD)).text_color(c(GOLD)).child((i + 1).to_string())
                    } else {
                        mark.border_1().border_color(c(LINE)).text_color(c(QUIET)).child((i + 1).to_string())
                    };
                    div().flex().items_center().gap_3().child(mark).child(div().text_size(px(14.)).text_color(c(if i <= stage { INK } else { QUIET })).child(*step))
                }))
                .child(div().relative().h(px(4.)).rounded_full().overflow_hidden().bg(c(RAISED)).child(progress("capture-progress", 1400)))
                .child(div().text_size(px(13.)).text_color(c(GOLD)).child(self.capture.as_ref().map_or("", |c| c.text)))
                .child(button("cancel-capture", "Cancel capture").flex_none().on_click(cx.listener(|this, _, window, cx| this.close(window, cx))))
            }
            Dialog::Manage => body
                .child(field("Profile name", &self.rename_name))
                .child(primary("save-name", 44.).aria_label("Save name").text_size(px(14.)).child("Save name").on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))))
                .child(divider())
                .child(note("Capture again opens Jagex Launcher and replaces this profile's saved session."))
                .child(
                    row()
                        .child(button("manage-recapture", "Capture again").on_click(cx.listener(|this, _, window, cx| this.recapture(window, cx))))
                        .child(button("manage-vault", "Open vault folder").on_click(cx.listener(|this, _, window, cx| this.open_vault(window, cx)))),
                )
                .child(divider())
                .child(button("remove", "Remove profile").flex_none().text_color(c(DANGER)).on_click(cx.listener(|this, _, window, cx| this.remove(window, cx)))),
            Dialog::Transfer => {
                let modes = self.segmented("transfer-mode", &["Send", "Receive"], self.receiving as usize, cx, |this, i, window, cx| {
                    this.receiving = i == 1;
                    this.open(Dialog::Transfer, window, cx)
                });
                let body = body.child(modes);
                if self.receiving {
                    body.child(note("Enter the pair URL and code shown on the other PC. The session is encrypted for this Windows user after import."))
                        .child(button("paste-pair", "Paste pair info").flex_none().on_click(cx.listener(|this, _, window, cx| this.paste_pair(window, cx))))
                        .child(field("Pair URL", &self.pair_url))
                        .child(field("Pair code", &self.pair_code))
                        .child(field("Import as (optional)", &self.receive_name))
                        .child(primary("receive-profile", 44.).aria_label("Receive profile").text_size(px(14.)).child("Receive profile").on_click(cx.listener(|this, _, window, cx| this.receive(window, cx))))
                } else if let Some(share) = &self.share {
                    let shown = |label: &'static str, value: String, mono: bool| {
                        div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(c(QUIET)).child(label)).child(
                            div()
                                .px(px(12.))
                                .py(px(9.))
                                .rounded(px(8.))
                                .bg(c(CANVAS))
                                .border_1()
                                .border_color(c(LINE))
                                .text_color(c(INK))
                                .when(mono, |d| d.font_family("Cascadia Mono").text_size(px(20.)))
                                .child(value),
                        )
                    };
                    body.child(note("Share these details with your other PC. One import only; the share expires in 15 minutes. Keep this app open."))
                        .child(shown("Pair URL", share.tunnel_url.clone(), false))
                        .child(shown("Pair code", share.code.clone(), true))
                        .child(primary("copy-pair", 44.).aria_label("Copy pair info").text_size(px(14.)).child("Copy pair info").on_click(cx.listener(|this, _, _, cx| {
                            let message = this.copy_pair(cx);
                            this.status(message, cx)
                        })))
                        .child(button("stop-share", "Stop sharing").flex_none().text_color(c(DANGER)).on_click(cx.listener(|this, _, _, cx| this.stop_share(cx))))
                } else {
                    let selected = self.current_name(cx);
                    body.child(note(match &selected {
                        Some(name) => format!("Send '{name}' to another PC you control. The share closes after one import, five failed code attempts, or 15 minutes."),
                        None => "Select a saved profile first, or choose Receive to import one from another PC.".into(),
                    }))
                    .when(selected.is_some(), |d| d.child(primary("create-pair", 44.).aria_label("Create pair").text_size(px(14.)).child("Create pair").on_click(cx.listener(|this, _, window, cx| this.create_share(window, cx)))))
                }
            }
            Dialog::Settings => {
                let theme = self.segmented("theme", &THEMES, self.theme, cx, |this, i, window, cx| this.set_theme(i, window, cx));
                let body = body
                    .child(div().text_size(px(12.)).text_color(c(QUIET)).child("Appearance"))
                    .child(theme)
                    .child(divider())
                    .child(note("Profiles live in a Windows-encrypted vault on this PC. Nothing leaves it unless you use Transfer."))
                    .child(
                        row()
                            .child(button("settings-vault", "Open vault folder").on_click(cx.listener(|this, _, window, cx| this.open_vault(window, cx))))
                            .child(button("forget-all", "Forget all profiles").text_color(c(DANGER)).on_click(cx.listener(|this, _, window, cx| this.forget_all(window, cx)))),
                    )
                    .child(divider())
                    // The advanced controls take this place, so they open in view.
                    .when(!self.advanced, |d| {
                        d.child(div().text_size(px(12.)).text_color(c(QUIET)).child("Shortcuts"))
                            .child(div().flex().flex_wrap().gap_y(px(10.)).children(
                                [("Enter", "Play"), ("\u{2191} \u{2193}", "Pick profile"), ("Ctrl F", "Search"), ("Ctrl N", "Add account"), ("F2", "Manage"), ("Del", "Remove"), ("F5", "Refresh")]
                                    .map(|(keys, what)| div().w(relative(0.33)).flex().items_center().gap(px(8.)).child(kbd(keys).text_size(px(11.))).child(div().text_size(px(12.)).text_color(c(INK)).child(what))),
                            ))
                            .child(divider())
                    })
                    .child(
                        subtle("advanced").flex_none().aria_label(if self.advanced { "Hide advanced capture controls" } else { "Show advanced capture controls" }).child(if self.advanced { "Hide advanced capture controls" } else { "Show advanced capture controls" }).on_click(cx.listener(|this, _, _, cx| {
                            this.advanced = !this.advanced;
                            cx.notify()
                        })),
                    );
                if !self.advanced {
                    return body.child(div().text_center().text_size(px(11.)).text_color(c(QUIET)).child(concat!("Jagex Switcher ", env!("APP_VERSION"))));
                }
                let (keep, on) = (self.keep_capture, self.capture_on);
                body.child(note("Capture can write live session credentials to disk. Normal Play turns it off. Only keep it enabled while troubleshooting."))
                    .child(
                        div()
                            .id("keep-capture")
                            .role(Role::CheckBox)
                            .aria_label("Keep capture enabled when playing")
                            .aria_toggled(if keep { Toggled::True } else { Toggled::False })
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .p(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(transparent_black())
                            .cursor_pointer()
                            .map(focusable)
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded(px(5.))
                                    .border_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.))
                                    .map(|d| if keep { d.bg(c(GOLD)).border_color(c(GOLD)).text_color(c(PRIMARY_INK)).child("\u{2713}") } else { d.border_color(c(QUIET)) }),
                            )
                            .child(div().text_color(c(INK)).child("Keep capture enabled when playing"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.keep_capture = !this.keep_capture;
                                cx.notify()
                            })),
                    )
                    .child(
                        row()
                            .child(button("toggle-capture", if on { "Turn capture off" } else { "Turn capture on" }).on_click(cx.listener(move |this, _, window, cx| {
                                this.tool(window, cx, move |p| runelite::set_capture_enabled(p, !on).map(|()| format!("Capture is now {}.", if on { "off" } else { "on" })))
                            })))
                            .child(button("clear-login", "Clear RuneLite login").on_click(cx.listener(|this, _, window, cx| this.tool(window, cx, |p| runelite::prepare_login(p).map(str::to_string))))),
                    )
                    .child(button("capture-login", "Open launcher with capture on").flex_none().on_click(cx.listener(|this, _, window, cx| {
                        this.tool(window, cx, |p| {
                            runelite::set_capture_enabled(p, true)?;
                            runelite::start_jagex_launcher(p)?;
                            Ok("Capture is now on; Jagex Launcher opened.".into())
                        })
                    })))
            }
            Dialog::Confirm { accept, .. } => body.child(
                row()
                    .child(button("confirm-cancel", "Cancel").on_click(cx.listener(|this, _, window, cx| this.close(window, cx))))
                    .child(button("confirm-accept", *accept).when(*accept != SIGN_IN, |d| d.bg(c(DANGER_FILL)).border_color(c(DANGER)).text_color(c(DANGER))).on_click(cx.listener(|this, _, window, cx| this.accept(window, cx)))),
            ),
            Dialog::Error(_) => body.child(button("error-ok", "OK").flex_none().on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))),
        }
    }

    fn dialog_layer(&self, dialog: &Dialog, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (title, subtitle): (SharedString, SharedString) = match dialog {
            Dialog::Add => ("Add an account".into(), "Save a character once. Launch it from here every time after.".into()),
            Dialog::Capture => ("Waiting for your character".into(), "Keep this window open while the session is captured.".into()),
            Dialog::Manage => ("Manage profile".into(), self.selected.clone().unwrap_or_default().into()),
            Dialog::Transfer => ("Move between PCs".into(), "A one-time transfer of a saved session.".into()),
            Dialog::Settings => ("Settings".into(), "Appearance, local storage, and capture tools.".into()),
            Dialog::Confirm { title, message, .. } => ((*title).into(), message.clone()),
            Dialog::Error(message) => ("Couldn't finish that".into(), message.clone()),
        };
        let card = div()
            .id("card")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .aria_description(subtitle.clone())
            .w(px(460.))
            .max_h(px(620.).min(window.viewport_size().height - px(80.))) // 80: the scrim's own padding
            .flex()
            .flex_col()
            .gap(px(18.))
            .px(px(26.))
            .py(px(24.))
            .rounded(px(18.))
            .bg(c(PANEL))
            .border_1()
            .border_color(c(LINE))
            .shadow(vec![BoxShadow { color: argb(0x99000000), offset: point(px(0.), px(32.)), blur_radius: px(96.), spread_radius: px(0.), inset: false }])
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().font_family(DISPLAY_FONT).text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(c(INK)).child(title))
                            .child(div().text_size(px(13.)).line_height(px(20.)).text_color(c(QUIET)).child(subtitle)),
                    )
                    .child(
                        div()
                            .id("dialog-close")
                            .role(Role::Button)
                            .aria_label("Close")
                            .size(px(32.))
                            .flex_none()
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(c(QUIET))
                            .cursor_pointer()
                            .border_1()
                            .border_color(transparent_black())
                            .hover(|d| d.bg(c(HOVER)).text_color(c(INK)))
                            .active(|d| d.opacity(0.7))
                            .map(focusable)
                            .child(icon('\u{E8BB}', 11.))
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .when_some(self.dialog_error.clone(), |d, error| {
                d.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .bg(c(DANGER_FILL))
                        .border_1()
                        .border_color(c(DANGER))
                        .text_color(c(DANGER))
                        .child(icon('\u{E783}', 14.).mt(px(2.)))
                        .child(LiveRegion::new("dialog-error", error).assertive().flex_1().min_w_0().text_size(px(13.)).line_height(px(20.))),
                )
            })
            // The gutter keeps the scrollbar clear of the content without narrowing it.
            .child(div().flex_1().min_h_0().mr(px(-16.)).flex().flex_col().child(div().id("dialog-body").overflow_y_scrollbar().pr(px(16.)).child(self.body(dialog, cx))));
        div()
            .id("scrim")
            // Without this a right click reaches the row behind and changes the profile under an open Manage dialog.
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_center()
            .pt(px(56.))
            .pb(px(24.))
            .px(px(24.))
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .child(card.with_animation(("dialog", dialog.key()), Animation::new(Duration::from_millis(220)).with_easing(ease_out_cubic), |d, t| d.opacity(t).mt(px(12. * (1. - t)))))
            // One id for every dialog: moving between them keeps the scrim still.
            .with_animation("scrim-in", Animation::new(Duration::from_millis(180)), |d, t| d.bg(argb(((166. * t) as u32) << 24 | 0x080A0D)))
    }
}

impl Launcher {
    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if let Some(dialog) = &self.dialog {
            match key {
                "escape" => self.close(window, cx),
                // A Tab-focused button (Cancel, say) keeps its own Enter.
                "enter" if self.focus.is_focused(window) && matches!(dialog, Dialog::Confirm { .. } | Dialog::Error(_)) => self.accept_or_close(window, cx),
                _ => return,
            }
            return cx.stop_propagation();
        }
        if self.menu.take().is_some() {
            cx.notify();
            if key == "escape" {
                return cx.stop_propagation();
            }
        }
        if self.busy || self.capture.is_some() {
            return;
        }
        let in_search = self.search.focus_handle(cx).is_focused(window);
        let ctrl = e.keystroke.modifiers == Modifiers::control();
        match key {
            "f5" => {
                self.reload(cx);
                self.status("Profiles refreshed.", cx);
            }
            "f" if ctrl => self.search.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            }),
            "n" if ctrl => self.open(Dialog::Add, window, cx),
            "escape" if in_search && !self.search.read(cx).value().is_empty() => set(&self.search, "", window, cx),
            // Type to filter, arrow to pick, Enter to play, all without leaving the search box.
            "up" | "down" => {
                let matches = self.matches(cx);
                let Some(i) = self.current(&matches).and_then(|c| matches.iter().position(|p| p.name == c.name)) else { return };
                let i = if key == "down" { (i + 1).min(matches.len() - 1) } else { i.saturating_sub(1) };
                self.selected = Some(matches[i].name.clone());
                cx.notify();
            }
            "f2" => self.open_manage(window, cx),
            "delete" if !in_search => self.remove(window, cx),
            "enter" if in_search || self.focus.is_focused(window) => self.play(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn context_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let items: [(char, &'static str, &'static str, &'static Handler); 4] = [
            ('\u{E768}', "Play in RuneLite", "Enter", &Self::play),
            ('\u{E70F}', "Rename / manage", "F2", &Self::open_manage),
            ('\u{E72C}', "Capture again", "", &Self::recapture),
            ('\u{E74D}', "Remove", "Del", &Self::remove),
        ];
        div()
            .id("menu")
            .role(Role::Menu)
            .w(px(224.))
            .p(px(5.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(c(PANEL))
            .border_1()
            .border_color(c(LINE))
            .shadow(vec![BoxShadow { color: argb(0x59000000), offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.), inset: false }])
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(items.into_iter().map(|(glyph, label, keys, action)| {
                let danger = label == "Remove";
                div()
                    .id(label)
                    .role(Role::MenuItem)
                    .aria_label(label)
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .text_color(c(if danger { DANGER } else { INK }))
                    .cursor_pointer()
                    .when(danger, |d| d.mt(px(5.)))
                    .hover(move |d| d.bg(c(if danger { DANGER_FILL } else { HOVER })))
                    .active(|d| d.opacity(0.7))
                    .child(icon(glyph, 13.).w(px(16.)).opacity(0.85))
                    .child(div().flex_1().child(label))
                    .when(!keys.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(c(QUIET)).child(keys)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        action(this, window, cx);
                        cx.notify();
                    }))
            }))
    }
}

/// Asks Windows for a window menu command, so a screen reader's Close goes through the same guard as Alt+F4.
/// GPUI's own zoom can maximize but not restore.
fn system_command(window: &Window, command: u32) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_SYSCOMMAND};
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        let _ = unsafe { PostMessageW(Some(HWND(h.hwnd.get() as _)), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0)) };
    }
}

/// Drag area and window buttons over the artwork. Not gpui-component's TitleBar: its buttons have no names and take
/// the theme's text colour, which is dark on dark artwork in the light theme.
fn title_strip(window: &Window) -> Div {
    use windows::Win32::UI::WindowsAndMessaging::{SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE};
    let hover = argb(0x1AFFFFFF);
    let buttons = [
        ("Minimize", '\u{E921}', WindowControlArea::Min, SC_MINIMIZE, hover),
        if window.is_maximized() { ("Restore", '\u{E923}', WindowControlArea::Max, SC_RESTORE, hover) } else { ("Maximize", '\u{E922}', WindowControlArea::Max, SC_MAXIMIZE, hover) },
        ("Close window", '\u{E8BB}', WindowControlArea::Close, SC_CLOSE, rgb(0xC42B1C).into()),
    ];
    // Windows also passes these presses on as normal clicks; occlude keeps them off a dialog's scrim.
    div().absolute().top_0().left_0().right_0().h(px(34.)).flex().occlude().child(div().flex_1().window_control_area(WindowControlArea::Drag)).children(buttons.map(|(label, glyph, area, command, hover)| {
        div()
            .id(label)
            .role(Role::Button)
            .aria_label(label)
            .window_control_area(area)
            .w(px(46.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(white())
            .hover(move |d| d.bg(hover))
            .active(|d| d.opacity(0.7))
            .child(icon(glyph, 10.))
            // Windows handles the mouse from the control area; a screen reader's press comes here.
            .on_a11y_action(AccessibleAction::Click, move |_, window, _| system_command(window, command))
    }))
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let matches = self.matches(cx);
        let shown = self.current(&matches).and_then(|c| matches.iter().position(|p| p.name == c.name).map(|i| (i, c.name.clone())));
        // Follow the selection when it moves, never while the user scrolls.
        if self.shown != shown {
            if let Some((i, _)) = &shown {
                self.list_scroll.scroll_to_item(*i);
            }
            self.shown = shown;
        }
        let matches = self.matches(cx);
        let current = self.current(&matches);
        TAB.set(self.dialog.is_none());
        let sidebar = self.sidebar(&matches, current, cx);
        let stage = self.stage(window, current, cx);
        TAB.set(true);
        let dialog = self.dialog.clone().map(|d| self.dialog_layer(&d, window, cx));
        div()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.key_down(e, window, cx)))
            .size_full()
            .relative()
            .flex()
            .bg(c(CANVAS))
            .font_family(TEXT_FONT)
            .text_size(px(14.))
            .child(sidebar)
            .child(stage)
            .when_some(self.menu, |d, position| d.child(deferred(anchored().position(position).child(self.context_menu(cx).with_animation("menu-in", Animation::new(Duration::from_millis(120)).with_easing(ease_out_cubic), |d, t| d.opacity(t))))))
            .children(dialog)
            // After the dialog: its actions report here too.
            .when_some(self.toast.clone(), |d, text| {
                d.child(
                    div().absolute().top(px(14.)).left(px(SIDEBAR + 24.)).right(px(160.)).flex().justify_center().child(
                        div()
                            .rounded(px(10.))
                            .bg(rgb(0x1E1E20))
                            .px(px(16.))
                            .py(px(9.))
                            .max_w(px(560.))
                            .min_w_0()
                            .shadow(vec![BoxShadow { color: argb(0x66000000), offset: point(px(0.), px(8.)), blur_radius: px(28.), spread_radius: px(0.), inset: false }])
                            .child(LiveRegion::new("toast", text).text_size(px(12.)).line_height(px(18.)).text_color(white()))
                            .with_animation(("toast", self.toast_generation), Animation::new(Duration::from_millis(240)).with_easing(ease_out_cubic), |d, t| d.opacity(t).mt(px(-8. * (1. - t)))),
                    ),
                )
            })
            .when(self.busy, |d| d.child(div().absolute().top_0().left_0().right_0().h(px(2.)).overflow_hidden().child(progress("busy", 1200))))
            .child(title_strip(window))
    }
}

pub fn run() {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        let bounds = Bounds::centered(None, size(px(1160.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(940.), px(650.))),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Launcher::new(Paths::from_env(), window, cx))).expect("failed to open window");
    });
}

#[cfg(test)]
mod flow_tests {
    use super::*;
    use crate::tests::{CREDS, Sandbox};

    /// Keyboard flows against a sandbox vault in GPUI's headless test app.
    #[::core::prelude::v1::test] // plain #[test] would resolve to gpui's test macro
    fn keyboard_flows() {
        let sb = Sandbox::new("ui-flow");
        sb.login(CREDS);
        vault::import(&sb.paths, "Main").unwrap();
        sb.login(&CREDS.replace("Oak Ember", "Quiet Reed"));
        vault::import(&sb.paths, "Skiller").unwrap();

        let mut app = TestApp::new();
        app.update(gpui_kit::init);
        let paths = sb.paths.clone();
        let mut w = app.open_window(move |window, cx| Launcher::new(paths, window, cx));
        let names = |w: &TestAppWindow<Launcher>| w.read(|l, cx| l.matches(cx).iter().map(|p| p.name.clone()).collect::<Vec<_>>());
        assert_eq!(names(&w), ["Main", "Skiller"]);

        w.simulate_keystrokes("ctrl-n");
        w.read(|l, _| assert!(matches!(l.dialog, Some(Dialog::Add))));
        w.simulate_keystrokes("escape");
        w.read(|l, _| assert!(l.dialog.is_none()));

        w.simulate_keystrokes("ctrl-f");
        w.simulate_input("sk");
        assert_eq!(names(&w), ["Skiller"]);
        w.simulate_keystrokes("escape");
        assert_eq!(names(&w), ["Main", "Skiller"]);

        w.update(|l, _, _| l.selected = Some("Main".into()));
        w.simulate_keystrokes("f2");
        w.read(|l, _| assert!(matches!(l.dialog, Some(Dialog::Manage))));
        w.simulate_keystrokes("escape");

        // Arrows pick a profile without the search box.
        w.update(|l, window, cx| l.focus.focus(window, cx));
        w.simulate_keystrokes("down");
        w.read(|l, cx| assert_eq!(l.current_name(cx).as_deref(), Some("Skiller")));
        w.read(|l, _| assert_eq!(l.shown, Some((1, "Skiller".into())))); // scrolled into view
        w.simulate_keystrokes("up");

        // A right click opens the row's menu, but not through a dialog.
        let row = point(px(150.), px(180.));
        w.simulate_mouse_down(row, MouseButton::Right);
        w.read(|l, _| assert!(l.menu.is_some()));
        w.simulate_keystrokes("escape f2");
        w.simulate_mouse_down(row, MouseButton::Right);
        w.read(|l, _| assert!(l.menu.is_none() && matches!(l.dialog, Some(Dialog::Manage))));
        w.simulate_keystrokes("escape");

        // Esc cannot drop a capture that is being saved.
        w.update(|l, window, cx| {
            l.capture = Some(Capture { name: String::new(), stage: 3, text: "", stable: 1 });
            l.open(Dialog::Capture, window, cx);
            l.busy = true;
        });
        w.simulate_keystrokes("escape");
        w.read(|l, _| assert!(l.capture.is_some() && matches!(l.dialog, Some(Dialog::Capture)) && l.toast.as_deref() == Some("Wait for the current operation to finish.")));
        w.update(|l, _, _| l.busy = false);
        w.simulate_keystrokes("escape");
        w.read(|l, _| assert!(l.capture.is_none() && l.dialog.is_none()));

        // Capturing again asks before it replaces a working session.
        w.update(|l, window, cx| l.recapture(window, cx));
        w.read(|l, _| assert!(matches!(l.dialog, Some(Dialog::Confirm { .. }))));
        w.simulate_keystrokes("escape");

        // Tab stays inside a dialog, and Enter on the focused Close button does not confirm.
        w.simulate_keystrokes("delete");
        w.update(|_, window, cx| window.focus_next(cx)); // what Tab does in the real window
        // The headless window lands on the search box (focus listeners need a real frame); the app steps past it.
        w.update(|_, window, cx| window.focus_next(cx));
        w.update(|l, window, cx| assert!(!l.search.focus_handle(cx).is_focused(window) && !l.focus.is_focused(window)));
        w.simulate_keystrokes("enter");
        w.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() }); // a focused button clicks on key up
        w.read(|l, _| assert!(l.dialog.is_none()));
        assert_eq!(vault::get_profiles(&sb.paths).unwrap().len(), 2);

        // Delete asks first, Enter confirms, and the profile leaves the vault.
        w.update(|l, window, cx| l.focus.focus(window, cx));
        w.simulate_keystrokes("delete");
        w.read(|l, _| assert!(matches!(l.dialog, Some(Dialog::Confirm { .. }))));
        w.simulate_keystrokes("enter");
        assert_eq!(names(&w), ["Skiller"]);
        assert_eq!(vault::get_profiles(&sb.paths).unwrap().len(), 1);

        // With nothing left to replace it goes straight on. The sandbox has no launcher, so it ends in an error.
        std::fs::remove_file(sb.paths.creds_dir().join("Skiller.properties")).unwrap();
        w.simulate_keystrokes("f5");
        w.update(|l, window, cx| l.recapture(window, cx));
        w.read(|l, _| assert!(l.capture.is_none() && matches!(l.dialog, Some(Dialog::Error(_)))));
    }
}
