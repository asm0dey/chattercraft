//! Window, layout and drawing.
use crate::api::{self, Post, Validation};
use crate::config::{Config, ServerEntry, Sessions};
use crate::session::{Bus, Msg, Phase, Session};
use eframe::egui::{self, Color32, CornerRadius, Id, Key, Margin, RichText, Stroke, Vec2};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const APP_NAME: &str = "Chattercraft";
/// The logo (assets/logo.svg rendered at 256 px): window icon and the mark on the sign-in screens.
pub const LOGO_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

use crate::theme::th;
/// The narrowest the chat and the thread pane can be and still show their message box whole.
const CHAT_MIN: f32 = 380.0;
const THREAD_MIN: f32 = 360.0;
const WARN: Color32 = Color32::from_rgb(0xcc, 0x8f, 0x00);

fn faded(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a)
}

#[derive(Default)]
struct ServerForm {
    editing: Option<usize>,
    url: String,
    name: String,
    checking: bool,
    result: Option<Validation>,
    name_error: Option<&'static str>,
    submit_after_check: bool,
    pending: Arc<Mutex<Option<Validation>>>,
}

enum Action {
    /// A search result was clicked; true: the pane covers the chat, so it has to go.
    Found(Box<Post>, bool),
    CloseSearch,
    JoinCall(String),
    LeaveCall,
    ToggleMic,
    Team(String),
    Channel(String),
    Thread(String),
    CloseThread,
    Send(String, String, String),
    Download(String, String),
    Profile(String, egui::Pos2),
    React(String, String),
    Hover(String),
    LoadImage(String),
    Chan(String, ChanOp),
    View(crate::session::Lightbox),
    Remind(String, i64),
    RemindCustom(String),
    Unpin,
    Edit(String),
    Delete(String),
    Pin(String, bool),
    Follow(String, bool),
    MarkUnread(String),
    Save(String, bool),
}

/// Where the app's own update is.
enum Update {
    None,
    Checking,
    UpToDate,
    Available(crate::update::Release),
    Installing(crate::update::Release),
    Ready(String),
    Failed(String),
}

pub struct App {
    cfg: Config,
    update: Update,
    update_ch: (std::sync::mpsc::Sender<Update>, Receiver<Update>),
    /// When this app last looked for an update by itself.
    update_checked: Option<Instant>,
    /// The person asked, so tell them even when there's nothing new.
    update_asked: bool,
    /// key presses a menu item asked for (Undo, Redo, Select All), given to the text box next frame
    pending_keys: Vec<egui::Event>,
    tokens: Sessions,
    sessions: Vec<Session>,
    next_sid: u64,
    bus: Bus,
    rx: Receiver<Msg>,
    form: Option<ServerForm>,
    welcome_form: ServerForm,
    remove_confirm: Option<usize>,
    settings_open: bool,
    settings_tab: usize,
    settings_edit: Option<&'static str>,
    shortcuts_open: bool,
    toasts: Vec<(String, Instant, bool)>,
    title: String,
    badge: crate::badge::Badge,
    shot_path: Option<String>,
    frames: u32,
    shot_done: Arc<AtomicBool>,
    shot_requested: bool,
    /// whether the window had focus last frame, to notice it coming to the front
    was_focused: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, mut cfg: Config, shot_path: Option<String>) -> App {
        cfg.normalize();
        let (tx, rx) = channel();
        let bus = Bus { tx, ctx: cc.egui_ctx.clone() };
        let tokens = Sessions::load();
        let mut app = App {
            cfg,
            update: Update::None,
            update_ch: channel(),
            update_checked: None,
            update_asked: false,
            tokens,
            sessions: vec![],
            next_sid: 1,
            bus,
            rx,
            form: None,
            welcome_form: ServerForm::default(),
            remove_confirm: None,
            settings_open: false,
            settings_tab: 0,
            settings_edit: None,
            shortcuts_open: false,
            toasts: vec![],
            title: String::new(),
            badge: crate::badge::Badge::new(),
            shot_path,
            frames: 0,
            shot_done: Arc::new(AtomicBool::new(false)),
            shot_requested: false,
            pending_keys: vec![],
            was_focused: true,
        };
        let urls: Vec<String> = app.cfg.servers.iter().map(|s| s.url.clone()).collect();
        for u in urls {
            let s = app.make_session(&u);
            app.sessions.push(s);
        }
        crate::markdown::install_fonts(&cc.egui_ctx);
        #[cfg(target_os = "macos")]
        {
            crate::macos::install_url_handler();
            // notifications show under the bundle's name (see build-macos.sh)
            let _ = notify_rust::set_application(crate::badge::MAC_BUNDLE_ID);
        }
        app.apply_theme(&cc.egui_ctx);
        app
    }

    fn make_session(&mut self, url: &str) -> Session {
        let sid = self.next_sid;
        self.next_sid += 1;
        Session::new(sid, url, self.tokens.tokens.get(url).cloned(), self.bus.clone())
    }

    /// egui's look from the current Mattermost theme (`th()`).
    fn apply_theme(&self, ctx: &egui::Context) {
        let t = th();
        let dark = t.is_dark();
        let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let mix = |a: Color32, k: f32| a.lerp_to_gamma(t.center_text, k);
        v.panel_fill = t.center_bg;
        v.window_fill = mix(t.center_bg, 0.04);
        v.faint_bg_color = mix(t.center_bg, 0.06);
        v.extreme_bg_color = mix(t.center_bg, if dark { 0.05 } else { 0.03 });
        v.code.bg_color = mix(t.center_bg, 0.08);
        v.override_text_color = Some(t.center_text);
        v.hyperlink_color = t.link;
        v.selection.bg_fill = t.button_bg.gamma_multiply(0.5);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, mix(t.center_bg, 0.16));
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, mix(t.center_bg, 0.16));
        v.widgets.inactive.weak_bg_fill = mix(t.center_bg, 0.08);
        v.widgets.inactive.bg_fill = mix(t.center_bg, 0.08);
        v.widgets.hovered.weak_bg_fill = mix(t.center_bg, 0.14);
        v.widgets.hovered.bg_fill = mix(t.center_bg, 0.14);
        v.widgets.active.weak_bg_fill = mix(t.center_bg, 0.2);
        v.widgets.open.weak_bg_fill = mix(t.center_bg, 0.14);
        ctx.set_visuals(v);
        ctx.global_style_mut(|s| {
            s.spacing.item_spacing = Vec2::new(8.0, 6.0);
            s.spacing.button_padding = Vec2::new(10.0, 5.0);
            use egui::{FontFamily, FontId, TextStyle};
            s.text_styles = [
                (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
                (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
                (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
                (TextStyle::Heading, FontId::new(20.0, crate::markdown::bold())),
                (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
            ]
            .into();
        });
    }

    fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push((text.into(), Instant::now(), error));
    }

    /// Links to a message on one of the signed-in servers open that message here, as in the
    /// original app, instead of in the browser.
    fn open_permalinks(&mut self, ctx: &egui::Context) {
        let mut found = vec![];
        ctx.output_mut(|o| {
            o.commands.retain(|c| {
                let egui::OutputCommand::OpenUrl(u) = c else { return true };
                let hit = self.sessions.iter().enumerate().filter(|(_, s)| s.phase == Phase::Ready).find_map(|(i, s)| crate::session::permalink_id(&s.url, &u.url).map(|id| (i, id, u.url.clone())));
                let keep = hit.is_none();
                found.extend(hit);
                keep
            })
        });
        for (i, id, link) in found {
            if i != self.active() {
                self.cfg.last_active_server = i;
                self.cfg.save();
            }
            self.sessions[i].open_permalink(&id, &link);
        }
    }

    fn active(&self) -> usize {
        self.cfg.last_active_server.min(self.sessions.len().saturating_sub(1))
    }

    fn process_events(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let active = self.active();
        while let Ok(Msg { sid, ev }) = self.rx.try_recv() {
            let Some(i) = self.sessions.iter().position(|s| s.sid == sid) else { continue };
            let note = match &ev {
                crate::session::Ev::Info(t) if !t.is_empty() => Some((t.clone(), false)),
                crate::session::Ev::Error(e) if self.sessions[i].phase == Phase::Ready => Some((e.clone(), true)),
                crate::session::Ev::CallMic(_, Err(why)) | crate::session::Ev::CommandFailed(.., why) | crate::session::Ev::Call(_, crate::call::Status::Ended(why)) if !why.is_empty() => Some((why.clone(), true)),
                _ => None,
            };
            // a notification was clicked: its server, and the window to the front
            if matches!(ev, crate::session::Ev::NoteClicked(_)) {
                self.cfg.last_active_server = i;
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let expired = matches!(ev, crate::session::Ev::Expired);
            let logged_in = matches!(ev, crate::session::Ev::LoggedIn(..));
            let s = &mut self.sessions[i];
            let notify = s.apply(ev, focused && i == active);
            if logged_in || expired {
                match (expired, s.token()) {
                    (false, Some(t)) => self.tokens.tokens.insert(s.url.clone(), t),
                    _ => self.tokens.tokens.remove(&s.url),
                };
                self.tokens.save();
            }
            if let Some((t, e)) = note {
                self.toast(t, e);
            }
            let sound = notify.as_ref().and_then(|_| self.sessions[i].notification_sound());
            if let Some(name) = sound {
                crate::sound::play(&name);
            }
            if let Some((title, body, about)) = notify {
                // "{serverName}: {title}" as in the original (index.js @1534200)
                let summary = format!("{}: {}", self.cfg.servers.get(i).map(|s| s.name.as_str()).unwrap_or(""), title);
                let bus = self.bus.clone();
                std::thread::spawn(move || show_note(&summary, &body, || bus.send(sid, crate::session::Ev::NoteClicked(Box::new(about)))));
            }
        }
    }

    /// Looks for a newer release in the background.
    fn check_update(&mut self) {
        if matches!(self.update, Update::Checking | Update::Installing(_) | Update::Ready(_)) {
            return;
        }
        self.update = Update::Checking;
        let (tx, ctx) = (self.update_ch.0.clone(), self.bus.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(match crate::update::latest() {
                Ok(Some(r)) => Update::Available(r),
                Ok(None) => Update::UpToDate,
                Err(e) => Update::Failed(e),
            });
            ctx.request_repaint();
        });
    }

    /// Downloads and puts in place the release found, when this copy can replace itself;
    /// otherwise says why and opens the release page.
    fn install_update(&mut self) {
        let Update::Available(rel) = &self.update else { return };
        let rel = rel.clone();
        if let Some(why) = crate::update::blocker() {
            self.bus.ctx.open_url(egui::OpenUrl::new_tab(rel.page));
            return self.toast(format!("Can't update here: {why}."), true);
        }
        self.update = Update::Installing(rel.clone());
        let (tx, ctx) = (self.update_ch.0.clone(), self.bus.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(match crate::update::install(&rel) {
                Ok(()) => Update::Ready(rel.version),
                Err(e) => Update::Failed(e),
            });
            ctx.request_repaint();
        });
    }

    /// Starts the new program and closes this one.
    fn restart_for_update(&mut self, ctx: &egui::Context) {
        match crate::update::restart() {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.toast(format!("Couldn't restart: {e}"), true),
        }
    }

    /// Update answers, and the daily check.
    fn pump_update(&mut self, ctx: &egui::Context) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
        while let Ok(u) = self.update_ch.1.try_recv() {
            let asked = std::mem::take(&mut self.update_asked);
            let was = std::mem::replace(&mut self.update, Update::None);
            let (next, say) = match (u, was) {
                (Update::Available(r), _) => {
                    let say = format!("Chattercraft {} is available: click Update at the top", r.version);
                    (Update::Available(r), Some((say, false)))
                }
                (Update::Ready(v), _) => {
                    let say = format!("Chattercraft {v} is installed: restart to use it");
                    (Update::Ready(v), Some((say, false)))
                }
                (Update::UpToDate, _) => (Update::UpToDate, asked.then(|| ("Chattercraft is up to date".into(), false))),
                // the old program is still whole: offer the same update again
                (Update::Failed(e), Update::Installing(rel)) => (Update::Available(rel), Some((format!("Update failed. {e}"), true))),
                (Update::Failed(e), _) => (Update::Failed(e.clone()), asked.then_some((e, true))),
                (u, _) => (u, None),
            };
            self.update = next;
            if let Some((text, bad)) = say {
                self.toast(text, bad);
            }
        }
        if self.cfg.auto_check_for_updates && self.shot_path.is_none() && self.update_checked.is_none_or(|t| t.elapsed() > EVERY) {
            self.update_checked = Some(Instant::now());
            self.check_update();
            ctx.request_repaint_after(EVERY + std::time::Duration::from_secs(1));
        }
    }

    /// "Update to 0.3.0", then "Restart to update", in the top bar while there is one.
    fn update_button(&mut self, ui: &mut egui::Ui) {
        let (text, tip) = match &self.update {
            Update::Available(r) => (format!("Update to {}", r.version), "Download and install the new release"),
            Update::Installing(r) => (format!("Installing {}…", r.version), "Downloading the new release"),
            Update::Ready(_) => ("Restart to update".to_string(), "Restart Chattercraft now. Text you haven't sent yet is lost."),
            _ => return,
        };
        let b = egui::Button::new(RichText::new(text).size(13.0).color(th().button_text)).fill(th().button_bg);
        if ui.add(b).on_hover_text(tip).clicked() {
            match self.update {
                Update::Available(_) => self.install_update(),
                Update::Ready(_) => self.restart_for_update(&ui.ctx().clone()),
                _ => {}
            }
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        // Linux badge = mentions + 1 when a session expired (index.js @1605503)
        let mentions: i64 = self.sessions.iter().map(|s| s.total_mentions()).sum();
        let expired = self.sessions.iter().any(|s| s.expired) as i64;
        let count = mentions + expired;
        let base = match self.sessions.get(self.active()) {
            Some(s) if s.phase == Phase::Ready => match s.current_channel() {
                Some(c) => format!("{} - {}", s.channel_title(c), self.cfg.servers[self.active()].name),
                None => self.cfg.servers[self.active()].name.clone(),
            },
            _ => APP_NAME.to_string(),
        };
        let t = if self.cfg.show_unread_badge && count > 0 { format!("({count}) {base}") } else { base };
        self.badge.set(if self.cfg.show_unread_badge { count } else { 0 });
        if t != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot_path.clone() else { return };
        ctx.request_repaint();
        self.frames += 1;
        if self.shot_done.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.frames >= 120 && !self.shot_requested {
            self.shot_requested = true;
            let done = self.shot_done.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution();
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
                if let Some(dir) = std::path::Path::new(&path).parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8) {
                    eprintln!("could not save screenshot: {e}");
                }
                done.store(true, Ordering::Relaxed);
                c2.request_repaint();
            });
        }
    }

    // ---------- servers ----------

    fn add_server(&mut self, name: String, url: String) {
        let order = self.cfg.servers.len() as u32;
        self.cfg.servers.push(ServerEntry { name, url: url.clone(), order, is_predefined: false });
        let s = self.make_session(&url);
        self.sessions.push(s);
        self.cfg.last_active_server = self.sessions.len() - 1;
        self.cfg.normalize();
        self.cfg.save();
    }

    fn edit_server(&mut self, i: usize, name: String, url: String) {
        let url_changed = self.cfg.servers[i].url != url;
        self.cfg.servers[i].name = name;
        if url_changed {
            self.tokens.tokens.remove(&self.cfg.servers[i].url);
            self.tokens.save();
            self.cfg.servers[i].url = url.clone();
            self.sessions[i] = self.make_session(&url);
        }
        self.cfg.save();
    }

    fn remove_server(&mut self, i: usize) {
        let entry = self.cfg.servers.remove(i);
        self.sessions.remove(i);
        if self.tokens.tokens.remove(&entry.url).is_some() {
            self.tokens.save();
        }
        if self.cfg.last_active_server >= i && self.cfg.last_active_server > 0 {
            self.cfg.last_active_server -= 1;
        }
        self.cfg.normalize();
        self.cfg.save();
    }

    /// Draws the URL + name fields and runs the check. Returns Some((name, url)) once it may be saved.
    fn server_form_ui(ui: &mut egui::Ui, f: &mut ServerForm, servers: &[ServerEntry], submit_label: &str) -> Option<(String, String)> {
        if let Some(v) = f.pending.lock().unwrap().take() {
            f.checking = false;
            if f.name.trim().is_empty() && !v.suggested_name.is_empty() {
                f.name = v.suggested_name.clone();
            }
            f.result = Some(v);
        }
        ui.label(RichText::new("Server URL").strong().family(crate::markdown::bold()));
        let r = ui.add(egui::TextEdit::singleline(&mut f.url).hint_text("https://chat.example.com").desired_width(f32::INFINITY));
        if r.changed() {
            f.result = None;
        }
        ui.label(RichText::new("The URL of your server. Must start with http:// or https://.").small().weak());
        ui.add_space(6.0);
        ui.label(RichText::new("Server display name").strong().family(crate::markdown::bold()));
        let n = ui.add(egui::TextEdit::singleline(&mut f.name).hint_text("Server name").desired_width(f32::INFINITY));
        if n.changed() {
            f.name_error = None;
        }
        ui.label(RichText::new("The name of the server displayed on the server bar.").small().weak());
        if let Some(e) = f.name_error {
            ui.colored_label(th().error, e);
        }
        if let Some(v) = &f.result {
            let color = if v.is_error() { th().error } else if v.status == api::Status::Ok { th().online } else { WARN };
            ui.colored_label(color, &v.message);
        }
        ui.add_space(8.0);
        let mut out = None;
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        ui.horizontal(|ui| {
            if f.checking {
                ui.spinner();
                ui.label("Checking the server…");
                return;
            }
            let go = ui.add(egui::Button::new(RichText::new(submit_label).color(Color32::WHITE)).fill(th().button_bg)).clicked()
                || (enter && (r.lost_focus() || n.lost_focus()));
            let not_mm = f.result.as_ref().is_some_and(|v| v.status == api::Status::NotMattermost);
            if not_mm && ui.button("Add anyway").clicked() {
                if let Some(u) = api::normalize_url(&f.url) {
                    let name = if f.name.trim().is_empty() { u.host_str().unwrap_or("server").to_string() } else { f.name.trim().to_string() };
                    out = Some((name, u.as_str().trim_end_matches('/').to_string()));
                }
            }
            if go {
                // fresh, saveable result for this exact URL → save it
                if let Some(v) = f.result.as_ref().filter(|v| v.can_save()) {
                    match api::check_name(&f.name, servers, f.editing) {
                        Some(e) => f.name_error = Some(e),
                        None => out = Some((f.name.trim().to_string(), v.url.clone())),
                    }
                    return;
                }
                if !f.name.trim().is_empty() {
                    if let Some(e) = api::check_name(&f.name, servers, f.editing) {
                        f.name_error = Some(e);
                        return;
                    }
                }
                match api::check_local(&f.url, servers, f.editing) {
                    Err(v) => f.result = Some(v),
                    Ok(_) => {
                        f.checking = true;
                        f.submit_after_check = true;
                        let (url, list, editing, slot, ctx) =
                            (f.url.clone(), servers.to_vec(), f.editing, f.pending.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            let v = api::validate(&url, &list, editing);
                            *slot.lock().unwrap() = Some(v);
                            ctx.request_repaint();
                        });
                    }
                }
            }
        });
        // the check the user started passed → save at once
        if out.is_none() && !f.checking && f.submit_after_check {
            f.submit_after_check = false;
            if let Some(v) = f.result.as_ref().filter(|v| v.can_save()) {
                match api::check_name(&f.name, servers, f.editing) {
                    Some(e) => f.name_error = Some(e),
                    None => out = Some((f.name.trim().to_string(), v.url.clone())),
                }
            }
        }
        out
    }

    // ---------- top bar ----------

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let active = self.active();
        let (_, fg) = shell_colors(self.cfg.dark_mode);
        ui.horizontal_centered(|ui| {
            self.app_menu(ui, fg);
            let label = self.cfg.servers.get(active).map(|s| s.name.clone()).unwrap_or_else(|| APP_NAME.into());
            let total_other: i64 =
                self.sessions.iter().enumerate().filter(|(i, _)| *i != active).map(|(_, s)| s.total_mentions()).sum();
            let any_other_unread = self.sessions.iter().enumerate().any(|(i, s)| i != active && s.any_unread());
            ui.style_mut().visuals.widgets.inactive.weak_bg_fill = faded(fg, 0.08);
            ui.style_mut().visuals.widgets.hovered.weak_bg_fill = faded(fg, 0.12);
            ui.style_mut().visuals.widgets.open.weak_bg_fill = faded(fg, 0.12);
            let btn = RichText::new(format!("☰  {label}  ▾")).color(fg).strong().family(crate::markdown::bold());
            ui.menu_button(btn, |ui| {
                ui.set_min_width(260.0);
                ui.label(RichText::new("SERVERS").small().weak());
                let mut pick = None;
                let mut edit = None;
                let mut remove = None;
                for (i, s) in self.cfg.servers.iter().enumerate() {
                    let sess = &self.sessions[i];
                    ui.horizontal(|ui| {
                        let m = sess.total_mentions();
                        let mut text = RichText::new(&s.name);
                        if i == active || sess.any_unread() {
                            text = text.strong().family(crate::markdown::bold());
                        }
                        if ui.selectable_label(i == active, text).clicked() {
                            pick = Some(i);
                        }
                        if m > 0 {
                            pill(ui, m);
                        } else if sess.expired {
                            ui.colored_label(th().error, "!");
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("🗑").on_hover_text("Remove server").clicked() {
                                remove = Some(i);
                            }
                            if ui.small_button("✏").on_hover_text("Edit server").clicked() {
                                edit = Some(i);
                            }
                        });
                    });
                }
                ui.separator();
                if ui.button("+  Add a server").clicked() {
                    self.form = Some(ServerForm::default());
                    ui.close();
                }
                if let Some(s) = self.sessions.get_mut(active) {
                    if s.phase == Phase::Ready && ui.button("Sign out of this server").clicked() {
                        s.sign_out();
                        let url = s.url.clone();
                        self.tokens.tokens.remove(&url);
                        self.tokens.save();
                        ui.close();
                    }
                }
                if let Some(i) = pick {
                    self.cfg.last_active_server = i;
                    self.cfg.save();
                    ui.close();
                }
                if let Some(i) = edit {
                    let s = &self.cfg.servers[i];
                    self.form = Some(ServerForm { editing: Some(i), url: s.url.clone(), name: s.name.clone(), ..Default::default() });
                    ui.close();
                }
                if let Some(i) = remove {
                    self.remove_confirm = Some(i);
                    ui.close();
                }
            });
            // tabs, as the original's: the one showing is white; × closes one (the last one stays)
            let dark = self.cfg.dark_mode;
            if let Some(s) = self.sessions.get_mut(active).filter(|s| s.phase == Phase::Ready) {
                ui.add_space(8.0);
                let (mut pick, mut close) = (None, None);
                let many = s.tabs.len() > 1;
                for (i, cid) in s.tabs.iter().enumerate() {
                    let Some(c) = s.channels.iter().find(|c| &c.id == cid) else { continue };
                    let showing = i == s.tab;
                    let fill = match (showing, dark) {
                        (true, false) => Color32::WHITE,
                        (true, true) => Color32::from_rgb(0x3a, 0x3b, 0x3f),
                        _ => Color32::TRANSPARENT,
                    };
                    let unread = !showing && (s.unread(c) || s.mentions(c) > 0);
                    let frame = egui::Frame::new().fill(fill).corner_radius(6).inner_margin(Margin { left: 14, right: if many { 6 } else { 14 }, top: 5, bottom: 5 });
                    let tab = frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let mut title = RichText::new(s.channel_title(c)).color(fg);
                            if unread {
                                title = title.family(crate::markdown::bold());
                            }
                            let label = ui.add(egui::Label::new(title).sense(egui::Sense::click()));
                            if label.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                pick = Some(i);
                            }
                            if many && ui.add(egui::Button::new(RichText::new("✕").size(12.0).color(faded(fg, 0.7))).frame(false)).on_hover_text("Close Tab").clicked() {
                                close = Some(i);
                            }
                        });
                    });
                    let _ = tab;
                }
                if let Some(i) = close {
                    s.close_tab(i);
                } else if let Some(i) = pick {
                    s.select_tab(i);
                }
            }
            if total_other > 0 {
                pill(ui, total_other).on_hover_text(format!("You have unread mentions ({total_other})"));
            } else if any_other_unread {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, th().button_bg);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                if gear_button(ui, fg).on_hover_text("Settings").clicked() {
                    self.settings_open = true;
                }
                if let Some(s) = self.sessions.get(active) {
                    if s.phase == Phase::Ready {
                        let (txt, col) = if s.ws_up { ("Connected", th().online) } else { ("Reconnecting…", WARN) };
                        ui.label(RichText::new(txt).small().color(faded(fg, 0.7)));
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.0, col);
                    }
                }
                ui.add_space(6.0);
                self.update_button(ui);
                if let Some(s) = self.sessions.get_mut(active).filter(|s| s.phase == Phase::Ready) {
                    let width = ui.available_width() - 12.0;
                    let tip = format!("Search messages ({} for this channel)", ui.ctx().format_shortcut(&shortcut(Cmd::Search).expect("has one")));
                    if search_box(ui, if width < 110.0 { 30.0 } else { width.min(260.0) }, "Search", fg).on_hover_text(tip).clicked() {
                        s.thread = None;
                        s.search.open = true;
                        s.search.focus = true;
                    }
                }
            });
        });
    }

    // ---------- screens ----------

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let mut add = None;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.18).max(20.0));
            logo(ui, 56.0);
            ui.add_space(12.0);
            ui.heading(RichText::new("Let's connect to a server").size(28.0).strong().family(crate::markdown::bold()));
            ui.label(RichText::new("Set up your first server to connect to your team's communication hub.").weak());
            ui.add_space(18.0);
            card(ui, 420.0, |ui| {
                add = Self::server_form_ui(ui, &mut self.welcome_form, &self.cfg.servers, "Connect");
            });
        });
        if let Some((n, u)) = add {
            self.welcome_form = ServerForm::default();
            self.add_server(n, u);
        }
    }

    fn sign_in(ui: &mut egui::Ui, s: &mut Session, name: &str) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.12).max(16.0));
            logo(ui, 44.0);
            ui.add_space(8.0);
            ui.heading(RichText::new(format!("Log in to {name}")).size(24.0).strong().family(crate::markdown::bold()));
            ui.label(RichText::new(&s.url).weak());
            ui.add_space(14.0);
            card(ui, 380.0, |ui| {
                if let Some(e) = &s.error {
                    ui.colored_label(th().error, e);
                    ui.add_space(4.0);
                }
                let busy = s.phase == Phase::SigningIn;
                ui.add_enabled_ui(!busy, |ui| {
                    for (label, path) in s.sso.clone() {
                        if ui.add_sized([ui.available_width(), 34.0], egui::Button::new(RichText::new(format!("Sign in with {label}")).strong().family(crate::markdown::bold()))).on_hover_text("Opens your web browser").clicked() {
                            s.sign_in_sso(&path);
                        }
                    }
                    if !s.sso.is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new("or").weak());
                    }
                    let hint = if s.email_login { "Email or Username" } else { "Username" };
                    ui.add(egui::TextEdit::singleline(&mut s.login_id).hint_text(hint).desired_width(f32::INFINITY));
                    let p = ui.add(egui::TextEdit::singleline(&mut s.password).password(true).hint_text("Password").desired_width(f32::INFINITY));
                    ui.add(egui::TextEdit::singleline(&mut s.mfa).hint_text("MFA token (only if turned on)").desired_width(f32::INFINITY));
                    ui.add_space(4.0);
                    let go = ui.add_sized([ui.available_width(), 34.0], egui::Button::new(RichText::new("Log in").color(Color32::WHITE).strong().family(crate::markdown::bold())).fill(th().button_bg)).clicked()
                        || (p.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                    if go && !s.login_id.trim().is_empty() && !s.password.is_empty() {
                        s.sign_in();
                    }
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new("Use a personal access token").show(ui, |ui| {
                        ui.label(RichText::new("If other sign-in doesn't work: create a token under Profile → Security, then paste it here.").small().weak());
                        ui.add(egui::TextEdit::singleline(&mut s.pat).password(true).hint_text("Access token").desired_width(f32::INFINITY));
                        if ui.button("Log in with token").clicked() && !s.pat.trim().is_empty() {
                            s.sign_in_with_token();
                        }
                    });
                });
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if s.sso_waiting() { "Finish signing in in your browser…" } else { "Signing in…" });
                    });
                    if s.sso_waiting() && ui.button("Cancel").clicked() {
                        s.cancel_sso();
                    }
                }
            });
        });
    }

    fn chat(&mut self, ui: &mut egui::Ui) {
        let active = self.active();
        let download_dir = self.cfg.download_location.clone();
        let s = &mut self.sessions[active];
        let mut actions: Vec<Action> = vec![];

        // team bar, only with more than one team (as in the web app)
        if s.teams.len() > 1 {
        egui::Panel::left("teams")
            .exact_size(64.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(th().team_bar).inner_margin(Margin::symmetric(12, 12)))
            .show(ui, |ui| {
                for t in &s.teams {
                    let selected = s.team.as_deref() == Some(&t.id);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::click());
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(8), if selected { Color32::WHITE } else { faded(Color32::WHITE, 0.16) });
                    if selected {
                        p.rect_stroke(rect.expand(3.0), CornerRadius::same(10), Stroke::new(2.0, faded(Color32::WHITE, 0.6)), egui::StrokeKind::Outside);
                    }
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        initials(&t.display_name),
                        egui::FontId::proportional(16.0),
                        if selected { th().sidebar_bg } else { Color32::WHITE },
                    );
                    let m = s.team_mentions(&t.id);
                    if m > 0 {
                        let c = rect.right_top() + Vec2::new(-2.0, 2.0);
                        p.circle_filled(c, 8.0, th().error);
                        p.text(c, egui::Align2::CENTER_CENTER, m.min(99).to_string(), egui::FontId::proportional(10.0), Color32::WHITE);
                    } else if !selected && s.team_unread(&t.id) {
                        p.circle_filled(rect.left_center() + Vec2::new(-8.0, 0.0), 3.0, Color32::WHITE);
                    }
                    if resp.on_hover_text(&t.display_name).clicked() {
                        actions.push(Action::Team(t.id.clone()));
                    }
                    ui.add_space(6.0);
                }
            });
        }

        // channel sidebar
        egui::Panel::left("channels")
            .default_size(240.0)
            .size_range(180.0..=(ui.available_width() - CHAT_MIN).clamp(180.0, 400.0))
            .frame(egui::Frame::new().fill(th().sidebar_bg))
            .show(ui, |ui| {
                let team_name = s.teams.iter().find(|t| Some(&t.id) == s.team.as_ref()).map(|t| t.display_name.clone()).unwrap_or_default();
                egui::Frame::new().fill(th().sidebar_bg).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("{team_name} ▾")).color(th().sidebar_header_text).family(crate::markdown::bold()).size(18.0))
                        .on_hover_text(format!("Signed in as @{}", s.me.username));
                    ui.add_space(8.0);
                    let resp = search_box(ui, ui.available_width(), "Find channel", th().sidebar_text);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if MAC { "Find channels (Cmd+K)" } else { "Find channels (Ctrl+K)" }).clicked() {
                        s.finder = Some(Default::default());
                    }
                });
                if s.in_call.is_some() {
                    egui::Panel::bottom("call_bar")
                        .frame(egui::Frame::new().fill(th().sidebar_header_bg).inner_margin(Margin::symmetric(12, 10)))
                        .show(ui, |ui| call_bar(ui, s, &mut actions));
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.add_space(8.0);
                    let [favs, chans, dms] = s.sidebar();
                    for (title, list) in [("FAVORITES", favs), ("CHANNELS", chans), ("DIRECT MESSAGES", dms)] {
                        if list.is_empty() && title == "FAVORITES" {
                            continue;
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.label(RichText::new(format!("▾ {title}")).size(12.0).family(crate::markdown::bold()).color(faded(th().sidebar_text, 0.64)));
                        });
                        for c in list {
                            let icon = match c.kind.as_str() {
                                "O" => RowIcon::Public,
                                "P" => RowIcon::Private,
                                "G" => RowIcon::Group(c.display_name.split(',').count()),
                                _ => RowIcon::User(c.name.split("__").find(|id| *id != s.me.id).unwrap_or(&s.me.id).to_string()),
                            };
                            let selected = s.channel.as_deref() == Some(&c.id);
                            let unread = s.unread(c);
                            let m = s.mentions(c);
                            let row = sidebar_row(ui, s, icon, &s.channel_title(c), selected, unread, m, s.is_muted(&c.id), &mut actions);
                            if row.clicked() {
                                actions.push(Action::Channel(c.id.clone()));
                            }
                            // the "⋮" on hover and the same menu on right-click, as in the web app
                            let dots_rect = egui::Rect::from_center_size(
                                egui::pos2(row.rect.right() - if m > 0 { 58.0 } else { 22.0 }, row.rect.center().y),
                                Vec2::new(24.0, 26.0),
                            );
                            let dots = ui.interact(dots_rect, Id::unique(("channel-menu", &c.id)), egui::Sense::click());
                            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&dots));
                            if row.hovered() || dots.hovered() || open {
                                if dots.hovered() || open {
                                    ui.painter().rect_filled(dots_rect, 4, faded(th().sidebar_text, 0.16));
                                }
                                for dy in [-5.0, 0.0, 5.0] {
                                    ui.painter().circle_filled(dots_rect.center() + Vec2::new(0.0, dy), 1.6, th().sidebar_text);
                                }
                            }
                            egui::Popup::menu(&dots).show(|ui| channel_menu(ui, s, c, &mut actions));
                            row.context_menu(|ui| channel_menu(ui, s, c, &mut actions));
                        }
                    }
                    ui.add_space(12.0);
                });
            });

        // thread pane
        if let Some(root) = s.thread.clone() {
            let pane = |ui: &mut egui::Ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    // opened from the search results: they're still there behind it
                    if s.search.open && ui.add(egui::Button::new(RichText::new("←").size(16.0)).frame(false)).on_hover_text("Back to search").clicked() {
                        actions.push(Action::CloseThread);
                    }
                    ui.label(RichText::new("Thread").strong().family(crate::markdown::bold()).size(16.0));
                    if let Some(c) = s.current_channel() {
                        ui.label(RichText::new(s.channel_title(c)).weak());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new("✕").size(16.0)).frame(false)).on_hover_text("Close").clicked() {
                            actions.push(Action::CloseThread);
                            actions.push(Action::CloseSearch);
                        }
                    });
                });
                ui.separator();
                let cid = s.channel.clone().unwrap_or_default();
                let posts: Vec<&Post> = s.posts.get(&cid).map(|v| v.iter().filter(|p| p.id == root || p.root_id == root).collect()).unwrap_or_default();
                let ctrl = ctrl_send(s, &s.thread_draft);
                let typing = s.typing_text(&cid, &root);
                let own = s.last_own_post(&cid, &root);
                let mut typed = false;
                let mut mention = Mention { matches: s.mention_matches("thread_box"), query: None };
                egui::Panel::bottom("thread_composer").show(ui, |ui| {
                    ui.add_space(6.0);
                    if s.thread_draft.is_empty() && ui.memory(|m| m.has_focus(Id::unique("thread_box"))) && pressed(ui.ctx(), egui::Modifiers::NONE, Key::ArrowUp) {
                        actions.extend(own.clone().map(Action::Edit));
                    }
                    let before = s.thread_draft.len();
                    if composer(ui, "thread_box", &mut s.thread_draft, "Reply to this thread...", ctrl, &mut mention) {
                        actions.push(Action::Send(cid.clone(), std::mem::take(&mut s.thread_draft), root.clone()));
                    } else if s.thread_draft.len() != before {
                        typed = true;
                    }
                    typing_line(ui, typing);
                });
                egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    // a linked or found reply: bring it into view until the person scrolls or clicks
                    if let Some(r) = post_list(ui, s, &posts, false, &mut actions).filter(|_| s.pin_bottom_until.is_some_and(|t| std::time::Instant::now() < t)) {
                        if ui.input(|i| i.smooth_scroll_delta.y != 0.0 || i.pointer.any_pressed()) {
                            actions.push(Action::Unpin);
                        } else {
                            ui.scroll_to_rect_animation(r, Some(egui::Align::Center), egui::style::ScrollAnimation::none());
                        }
                    }
                });
                if typed {
                    s.typed(&cid, &root);
                }
                s.set_mention("thread_box", mention.query);
            };
            if side_pane(ui, pane) {
                apply_actions(s, actions, &download_dir);
                post_dialogs(ui.ctx(), s, &download_dir);
                return;
            }
        } else if s.search.open {
            let covers = ui.available_width() < CHAT_MIN + THREAD_MIN;
            if side_pane(ui, |ui| search_pane(ui, s, covers, &mut actions)) {
                apply_actions(s, actions, &download_dir);
                post_dialogs(ui.ctx(), s, &download_dir);
                return;
            }
        }

        let Some(cid) = s.channel.clone() else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Pick a channel on the left.").weak()));
            });
            apply_actions(s, actions, &download_dir);
            post_dialogs(ui.ctx(), s, &download_dir);
            return;
        };
        let (title, header, kind, other) = s
            .current_channel()
            .map(|c| (s.channel_title(c), c.header.clone(), c.kind.clone(), c.name.split("__").find(|id| *id != s.me.id).unwrap_or(&s.me.id).to_string()))
            .unwrap_or_default();

        egui::Panel::top("channel_header").frame(egui::Frame::side_top_panel(ui.style()).inner_margin(Margin::symmetric(16, 10))).show(ui, |ui| {
            // the call button keeps its place at the right; the channel header text gives way
            let mut call_actions = vec![];
            egui::Sides::new().height(28.0).shrink_left().truncate().show(
                ui,
                |ui| {
                    match kind.as_str() {
                        "D" => {
                            avatar(ui, s, &other, 26.0, &mut actions);
                        }
                        "O" | "P" => {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                            paint_channel_icon(ui.painter(), r.center(), kind == "P", faded(th().center_text, 0.64));
                        }
                        _ => {}
                    }
                    ui.label(RichText::new(&title).strong().family(crate::markdown::bold()).size(17.0));
                    if !header.is_empty() {
                        ui.separator();
                        ui.add(egui::Label::new(RichText::new(header.replace('\n', " ")).weak()).truncate());
                    }
                },
                |ui| {
                    if s.calls_on {
                        call_button(ui, s, &cid, &mut call_actions);
                    }
                },
            );
            actions.extend(call_actions);
        });
        egui::Panel::bottom("composer").frame(egui::Frame::side_top_panel(ui.style()).inner_margin(Margin::symmetric(16, 10))).show(ui, |ui| {
            let ctrl = ctrl_send(s, s.drafts.get(&cid).map(String::as_str).unwrap_or(""));
            let mut mention = Mention { matches: s.mention_matches("main_box"), query: None };
            if s.drafts.get(&cid).is_none_or(String::is_empty) && ui.memory(|m| m.has_focus(Id::unique("main_box"))) {
                if pressed(ui.ctx(), egui::Modifiers::NONE, Key::ArrowUp) {
                    actions.extend(s.last_own_post(&cid, "").map(Action::Edit));
                }
                if pressed(ui.ctx(), egui::Modifiers::SHIFT, Key::ArrowUp) {
                    let last = s.posts.get(&cid).and_then(|v| v.iter().rev().find(|p| p.root_id.is_empty() && p.delete_at == 0 && !p.kind.starts_with("system_")));
                    actions.extend(last.map(|p| Action::Thread(p.id.clone())));
                }
            }
            let draft = s.drafts.entry(cid.clone()).or_default();
            let before = draft.len();
            if composer(ui, "main_box", draft, &format!("Write to {title}"), ctrl, &mut mention) {
                actions.push(Action::Send(cid.clone(), std::mem::take(draft), String::new()));
            } else if draft.len() != before {
                s.typed(&cid, "");
            }
            s.set_mention("main_box", mention.query);
            typing_line(ui, s.typing_text(&cid, ""));
        });
        egui::CentralPanel::default().frame(egui::Frame::central_panel(ui.style()).inner_margin(Margin::symmetric(16, 8))).show(ui, |ui| {
            let posts: Vec<&Post> = s.posts.get(&cid).map(|v| v.iter().collect()).unwrap_or_default();
            if !s.posts.contains_key(&cid) {
                ui.centered_and_justified(|ui| ui.spinner());
                return;
            }
            egui::ScrollArea::vertical().id_salt(&cid).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if posts.is_empty() {
                    ui.add_space(20.0);
                    ui.label(RichText::new(format!("Beginning of {title}")).strong().family(crate::markdown::bold()).size(18.0));
                    ui.label(RichText::new("No messages yet. Say hello!").weak());
                }
                let marker = post_list(ui, s, &posts, true, &mut actions);
                // a freshly opened channel stays on its "New Messages" line (or else its newest
                // message) while pictures load, until the person scrolls or clicks
                if s.pin_bottom_until.is_some_and(|t| std::time::Instant::now() < t) {
                    if ui.input(|i| i.smooth_scroll_delta.y != 0.0 || i.pointer.any_pressed()) {
                        actions.push(Action::Unpin);
                    } else {
                        match marker {
                            Some(r) => ui.scroll_to_rect_animation(r.expand2(Vec2::new(0.0, 12.0)), Some(egui::Align::TOP), egui::style::ScrollAnimation::none()),
                            None => ui.scroll_to_cursor_animation(Some(egui::Align::BOTTOM), egui::style::ScrollAnimation::none()),
                        }
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    }
                }
            });
        });
        apply_actions(s, actions, &download_dir);
        post_dialogs(ui.ctx(), s, &download_dir);
    }

    /// Settings as the web app shows them: sections on the left, rows with "Edit" on the right.
    /// "Desktop App" and "Servers" are this app's own (config.json); the rest are the user's
    /// Mattermost preferences, saved to the server and shared with the web and mobile apps.
    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let mut changed = false;
        let mut theme = false;
        let mut check_now = false;
        let active = self.active();
        let signed_in = self.sessions.get(active).is_some_and(|s| s.phase == Phase::Ready);
        let tabs: &[&str] = if signed_in { &["Desktop App", "Servers", "Notifications", "Display", "Sidebar", "Advanced"] } else { &["Desktop App", "Servers"] };
        self.settings_tab = self.settings_tab.min(tabs.len() - 1);
        egui::Modal::new(Id::unique("settings")).show(ctx, |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 40.0).min(860.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").size(22.0).family(crate::markdown::bold()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.add(egui::Button::new(RichText::new("✕").size(18.0)).frame(false)).on_hover_text("Close").clicked();
                });
            });
            ui.separator();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(200.0);
                    for (i, t) in tabs.iter().enumerate() {
                        let sel = self.settings_tab == i;
                        let text = RichText::new(*t).size(15.0).color(if sel { th().button_bg } else { th().center_text });
                        let b = egui::Button::new(text).frame(sel).fill(faded(th().button_bg, 0.12)).min_size(Vec2::new(190.0, 36.0));
                        if ui.add(b).clicked() {
                            self.settings_tab = i;
                            self.settings_edit = None;
                        }
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    ui.set_min_height(480.0);
                    ui.set_width(ui.available_width().min(600.0));
                    let edit = &mut self.settings_edit;
                    match tabs[self.settings_tab] {
                        "Desktop App" => {
                            section(ui, "Desktop App Settings");
                            let cfg = &mut self.cfg;
                            let onoff = |b: bool| if b { "On" } else { "Off" };
                            setting_row(ui, edit, "badge", "Show unread mention count", onoff(cfg.show_unread_badge), |ui| {
                                changed |= ui.checkbox(&mut cfg.show_unread_badge, "In the window title and on the launcher icon").changed();
                            });
                            setting_row(ui, edit, "dark", "Dark mode", onoff(cfg.dark_mode), |ui| {
                                if ui.checkbox(&mut cfg.dark_mode, "Dark top bar, and the dark theme before you sign in").changed() {
                                    changed = true;
                                    theme = true;
                                }
                            });
                            setting_row(ui, edit, "full", "Start in full screen", onoff(cfg.start_in_fullscreen), |ui| {
                                changed |= ui.checkbox(&mut cfg.start_in_fullscreen, "Open the window in full screen").changed();
                            });
                            let loc = cfg.download_location.clone();
                            setting_row(ui, edit, "dl", "Download location", &loc, |ui| {
                                changed |= ui.add(egui::TextEdit::singleline(&mut cfg.download_location).desired_width(f32::INFINITY)).lost_focus();
                            });
                            let state = match &self.update {
                                Update::None if cfg.auto_check_for_updates => "Checked daily".to_string(),
                                Update::None => "Not checked".into(),
                                Update::Checking => "Checking…".into(),
                                Update::UpToDate => format!("Up to date ({})", env!("CARGO_PKG_VERSION")),
                                Update::Available(r) => format!("{} is available", r.version),
                                Update::Installing(r) => format!("Installing {}…", r.version),
                                Update::Ready(v) => format!("{v} is installed: restart to use it"),
                                Update::Failed(e) => e.clone(),
                            };
                            setting_row(ui, edit, "update", "Updates", &state, |ui| {
                                changed |= ui.checkbox(&mut cfg.auto_check_for_updates, "Check GitHub for new releases daily").changed();
                                check_now = ui.button("Check Now").clicked();
                                ui.label(RichText::new(&state).weak());
                            });
                        }
                        "Servers" => {
                            section(ui, "Servers");
                            let mut edit_i = None;
                            let mut remove = None;
                            for (i, sv) in self.cfg.servers.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(&sv.name).family(crate::markdown::bold()));
                                        ui.label(RichText::new(&sv.url).weak());
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.link(RichText::new("Remove").color(th().error)).clicked() {
                                            remove = Some(i);
                                        }
                                        if ui.link("✎ Edit").clicked() {
                                            edit_i = Some(i);
                                        }
                                    });
                                });
                                ui.separator();
                            }
                            if ui.add(egui::Button::new(RichText::new("+  Add Server").color(th().button_text)).fill(th().button_bg)).clicked() {
                                self.form = Some(ServerForm::default());
                            }
                            if let Some(i) = edit_i {
                                let sv = &self.cfg.servers[i];
                                self.form = Some(ServerForm { editing: Some(i), url: sv.url.clone(), name: sv.name.clone(), ..Default::default() });
                            }
                            if let Some(i) = remove {
                                self.remove_confirm = Some(i);
                            }
                        }
                        tab => {
                            let s = &mut self.sessions[active];
                            server_prefs(ui, s, tab, edit);
                        }
                    }
                });
            });
        });
        if close || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.settings_open = false;
            self.settings_edit = None;
        }
        if changed {
            self.cfg.save();
            self.toast("Changes saved", false);
        }
        if check_now {
            self.check_update();
        }
        if theme {
            crate::theme::set(if self.cfg.dark_mode { crate::theme::onyx() } else { crate::theme::DENIM });
            self.apply_theme(ctx);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(mut f) = self.form.take() {
            let title = if f.editing.is_some() { "Edit Server" } else { "Add Server" };
            let mut keep = true;
            let mut save = None;
            egui::Modal::new(Id::unique("server_form")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.heading(title);
                ui.add_space(8.0);
                let label = if f.editing.is_some() { "Save" } else { "Add" };
                save = Self::server_form_ui(ui, &mut f, &self.cfg.servers, label);
                ui.separator();
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
            if let Some((n, u)) = save {
                match f.editing {
                    Some(i) => self.edit_server(i, n, u),
                    None => self.add_server(n, u),
                }
                if let Some(v) = &f.result {
                    if v.status != api::Status::Ok {
                        self.toast(v.message.clone(), false);
                    }
                }
            } else if keep {
                self.form = Some(f);
            }
        }
        if let Some(i) = self.remove_confirm {
            let name = self.cfg.servers.get(i).map(|s| s.name.clone()).unwrap_or_default();
            let mut done = false;
            egui::Modal::new(Id::unique("remove_server")).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.heading("Remove Server");
                ui.label(format!("This will remove the server \"{name}\" from the app. You can add it again any time."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Remove").color(Color32::WHITE)).fill(th().error)).clicked() {
                        self.remove_server(i);
                        done = true;
                    }
                    if ui.button("Cancel").clicked() {
                        done = true;
                    }
                });
            });
            if done {
                self.remove_confirm = None;
            }
        }
    }

    fn toasts_ui(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.1.elapsed() < Duration::from_secs(5));
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        egui::Area::new(Id::unique("toasts")).anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -90.0]).show(ctx, |ui| {
            for (t, _, err) in &self.toasts {
                egui::Frame::new()
                    .fill(if *err { th().error } else { Color32::from_rgb(0x3f, 0x43, 0x50) })
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(360.0);
                        ui.label(RichText::new(t).color(Color32::WHITE));
                    });
                ui.add_space(4.0);
            }
        });
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        for (call, _) in self.sessions.iter_mut().filter_map(|s| s.in_call.take()) {
            call.leave_now();
        }
    }

    // runs before each frame and also while the window is minimized or hidden,
    // so messages, unread counts, the badge and notifications keep coming
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events(ctx);
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.was_focused {
            let active = self.active();
            if let Some(s) = self.sessions.get_mut(active).filter(|s| s.phase == Phase::Ready) {
                s.window_focused();
            }
        }
        self.was_focused = focused;
        self.update_title(ctx);
        self.pump_update(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.pending_keys.is_empty() {
            let keys = std::mem::take(&mut self.pending_keys);
            ctx.input_mut(|i| i.events.extend(keys));
        }
        self.shortcuts(&ctx);
        self.screenshot(&ctx);

        // the user's Mattermost theme once signed in, as with the original's theme syncing
        let want = match self.sessions.get(self.active()) {
            Some(s) if s.phase == Phase::Ready => s.theme().unwrap_or(crate::theme::DENIM),
            _ if self.cfg.dark_mode => crate::theme::onyx(),
            _ => crate::theme::DENIM,
        };
        if want != th() {
            crate::theme::set(want);
            self.apply_theme(&ctx);
        }
        let (shell_bg, _) = shell_colors(self.cfg.dark_mode);
        egui::Panel::top("top_bar").exact_size(40.0).frame(egui::Frame::new().fill(shell_bg).inner_margin(Margin::symmetric(6, 0))).show(ui, |ui| self.top_bar(ui));

        if self.sessions.is_empty() {
            egui::CentralPanel::default().show(ui, |ui| self.welcome(ui));
        } else {
            let active = self.active();
            let name = self.cfg.servers[active].name.clone();
            match self.sessions[active].phase {
                Phase::Ready => self.chat(ui),
                Phase::Loading => {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(ui.available_height() * 0.4);
                            ui.spinner();
                            ui.label(format!("Connecting to {name}…"));
                        });
                    });
                }
                Phase::SignedOut | Phase::SigningIn => {
                    let s = &mut self.sessions[active];
                    egui::CentralPanel::default().show(ui, |ui| Self::sign_in(ui, s, &name));
                }
            }
        }
        if self.settings_open {
            self.settings_window(&ctx);
        }
        let active = self.active();
        match self.sessions.get_mut(active).and_then(|s| s.ask_app.take()) {
            Some("settings") => self.settings_open = true,
            Some("shortcuts") => self.shortcuts_open = true,
            Some("logout") => {
                self.sessions[active].sign_out();
                self.tokens.tokens.remove(&self.sessions[active].url);
                self.tokens.save();
            }
            _ => {}
        }
        if self.shortcuts_open {
            self.shortcuts_open = shortcuts_dialog(&ctx);
        }
        self.dialogs(&ctx);
        self.toasts_ui(&ctx);
        self.open_permalinks(&ctx);
    }
}

// ---------- small drawing helpers ----------

fn apply_actions(s: &mut Session, actions: Vec<Action>, download_dir: &str) {
    for a in actions {
        match a {
            Action::JoinCall(c) => s.join_call(&c),
            Action::LeaveCall => s.leave_call(),
            Action::ToggleMic => s.toggle_mic(),
            Action::Team(t) => s.select_team(&t),
            Action::Channel(c) => s.open_channel(&c),
            Action::Thread(r) => s.open_thread(&r),
            Action::CloseThread => s.thread = None,
            Action::CloseSearch => s.search.open = false,
            Action::Found(p, covers) => {
                s.search.open &= !covers;
                s.go_to_post(*p);
            }
            Action::Send(c, t, r) => s.send(&c, &t, &r),
            Action::Download(id, name) => s.download(&id, &name, download_dir),
            Action::Profile(key, at) => s.show_profile(&key, at),
            Action::React(post, emoji) => s.toggle_reaction(&post, &emoji),
            Action::Hover(id) => s.hovered = Some(id),
            Action::LoadImage(key) => s.load_image(&key),
            Action::Remind(id, at) => s.set_reminder(&id, at),
            Action::View(lb) => s.lightbox = Some(lb),
            Action::RemindCustom(id) => {
                let (d, t) = tomorrow_9();
                s.custom_reminder = Some((id, d.format("%Y-%m-%d").to_string(), t));
            }
            Action::Chan(id, op) => match op {
                ChanOp::NewTab => s.open_in_new_tab(&id),
                ChanOp::MarkUnread => s.mark_channel_unread(&id),
                ChanOp::Favorite(on) => s.set_favorite(&id, on),
                ChanOp::Mute(on) => s.set_muted(&id, on),
                ChanOp::AddMembers => s.adding_member = Some((id, String::new())),
                // private channels ask first, as the web app does; public ones can be rejoined
                ChanOp::Leave if s.channels.iter().any(|c| c.id == id && c.kind == "P") => s.leaving = Some(id),
                ChanOp::Leave => s.leave_channel(&id),
                ChanOp::CloseConversation => s.close_conversation(&id),
            },
            Action::Unpin => s.pin_bottom_until = None,
            Action::Edit(id) => s.editing = s.find_post(&id).map(|p| (id.clone(), p.message.clone())),
            Action::Delete(id) => s.deleting = Some(id),
            Action::Pin(id, pin) => s.set_pinned(&id, pin),
            Action::Follow(id, on) => s.set_following(&id, on),
            Action::MarkUnread(id) => {
                s.mark_unread(&id);
            }
            Action::Save(id, on) => s.set_saved(&id, on),
        }
    }
}

/// Shows a desktop notification and waits (on its own thread) until it's clicked or closed.
fn show_note(summary: &str, body: &str, clicked: impl FnOnce()) {
    // "default" is a click on the notification itself (Linux needs it listed to report it)
    let Ok(shown) = notify_rust::Notification::new().appname(APP_NAME).summary(summary).body(body).action("default", "Open").show() else { return };
    shown.wait_for_action(|action| {
        if action != "__closed" {
            clicked();
        }
    });
}

fn initials(name: &str) -> String {
    let mut it = name.split_whitespace().filter_map(|w| w.chars().next());
    let a: String = it.by_ref().take(2).collect();
    if a.chars().count() >= 2 { a.to_uppercase() } else { name.chars().take(2).collect::<String>().to_uppercase() }
}

fn color_for(id: &str) -> Color32 {
    let h = id.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    let hue = (h % 360) as f32 / 360.0;
    egui::ecolor::Hsva::new(hue, 0.55, 0.75, 1.0).into()
}

fn logo(ui: &mut egui::Ui, size: f32) {
    let id = Id::unique("logo-texture");
    let tex = ui.data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let img = image::load_from_memory(LOGO_PNG).expect("bundled logo").to_rgba8();
        let color = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
        let tex = ui.ctx().load_texture("logo", color, egui::TextureOptions::LINEAR);
        ui.data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    ui.add(egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(size))));
}

fn card(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    let fill = ui.visuals().panel_fill;
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
        .corner_radius(8)
        .inner_margin(Margin::same(24))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), add);
        });
}

fn pill(ui: &mut egui::Ui, n: i64) -> egui::Response {
    let text = if n > 99 { "99+".to_string() } else { n.to_string() };
    egui::Frame::new()
        .fill(th().mention_bg)
        .corner_radius(8)
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| ui.label(RichText::new(text).small().strong().family(crate::markdown::bold()).color(th().mention_fg)))
        .response
}

enum RowIcon {
    Public,
    Private,
    Group(usize),
    User(String),
}

/// Outline globe (public channel) or padlock (private channel), as in the web app's sidebar.
fn paint_channel_icon(p: &egui::Painter, c: egui::Pos2, private: bool, col: Color32) {
    let st = Stroke::new(1.4, col);
    if private {
        let body = egui::Rect::from_center_size(c + Vec2::new(0.0, 2.5), Vec2::new(12.0, 9.0));
        p.rect_filled(body, 2, col);
        let pts: Vec<egui::Pos2> = (0..=12).map(|i| {
            let a = std::f32::consts::PI * i as f32 / 12.0;
            c + Vec2::new(-3.5 * a.cos(), -2.0 - 4.0 * a.sin())
        }).collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.8, col)));
        p.line_segment([c + Vec2::new(-3.5, -2.0), c + Vec2::new(-3.5, -1.0)], Stroke::new(1.8, col));
        p.line_segment([c + Vec2::new(3.5, -2.0), c + Vec2::new(3.5, -1.0)], Stroke::new(1.8, col));
    } else {
        p.circle_stroke(c, 7.0, st);
        p.line_segment([c - Vec2::new(7.0, 0.0), c + Vec2::new(7.0, 0.0)], st);
        let pts: Vec<egui::Pos2> = (0..=16).map(|i| {
            let a = std::f32::consts::TAU * i as f32 / 16.0;
            c + Vec2::new(3.0 * a.cos(), 7.0 * a.sin())
        }).collect();
        p.add(egui::Shape::closed_line(pts, st));
    }
}

#[allow(clippy::too_many_arguments)]
fn sidebar_row(ui: &mut egui::Ui, s: &Session, icon: RowIcon, name: &str, selected: bool, unread: bool, mentions: i64, muted: bool, actions: &mut Vec<Action>) -> egui::Response {
    let t = th();
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 0, faded(t.sidebar_text, 0.16));
        ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height())), 0, t.active_border);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 0, t.sidebar_hover);
    }
    // a muted channel reads as read unless someone mentions you
    let bright = selected || (unread && !muted) || mentions > 0;
    let col = if bright { t.sidebar_text } else { faded(t.sidebar_text, if muted { 0.4 } else { 0.64 }) };
    let ic = rect.left_center() + Vec2::new(26.0, 0.0);
    match icon {
        RowIcon::Public => paint_channel_icon(ui.painter(), ic, false, col),
        RowIcon::Private => paint_channel_icon(ui.painter(), ic, true, col),
        RowIcon::Group(n) => {
            ui.painter().rect_filled(egui::Rect::from_center_size(ic, Vec2::splat(18.0)), 4, faded(t.sidebar_text, 0.24));
            ui.painter().text(ic, egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::new(11.0, crate::markdown::bold()), col);
        }
        RowIcon::User(id) => paint_avatar(ui, s, &id, egui::Rect::from_center_size(ic, Vec2::splat(20.0)), actions),
    }
    let family = if bright { crate::markdown::bold() } else { egui::FontFamily::Proportional };
    let font = egui::FontId::new(14.5, family);
    let max = w - 56.0 - if mentions > 0 { 34.0 } else { 0.0 };
    let mut shown = name.to_string();
    let width = |t: &str| ui.painter().layout_no_wrap(t.to_string(), font.clone(), col).size().x;
    if width(&shown) > max {
        while !shown.is_empty() && width(&format!("{shown}…")) > max {
            shown.pop();
        }
        shown.push('…');
    }
    ui.painter().text(rect.left_center() + Vec2::new(44.0, 0.0), egui::Align2::LEFT_CENTER, &shown, font, col);
    if mentions > 0 {
        let c = egui::pos2(rect.right() - 24.0, rect.center().y);
        let r = egui::Rect::from_center_size(c, Vec2::new(28.0, 18.0));
        ui.painter().rect_filled(r, 9, t.mention_bg);
        ui.painter().text(c, egui::Align2::CENTER_CENTER, mentions.min(99).to_string(), egui::FontId::new(11.0, crate::markdown::bold()), t.mention_fg);
    }
    resp
}

#[derive(Clone, Copy)]
enum ChanOp {
    NewTab,
    MarkUnread,
    Favorite(bool),
    Mute(bool),
    AddMembers,
    Leave,
    CloseConversation,
}

/// A channel's menu (its "⋮" in the sidebar, or right-click), as in the original.
fn channel_menu(ui: &mut egui::Ui, s: &Session, c: &crate::api::Channel, actions: &mut Vec<Action>) {
    ui.set_min_width(220.0);
    let fav = s.is_favorite(&c.id);
    let muted = s.is_muted(&c.id);
    let conversation = c.kind == "D" || c.kind == "G";
    let mut item = |ui: &mut egui::Ui, label: &str, op: ChanOp| {
        if ui.add(egui::Button::new(label).frame(false).min_size(Vec2::new(210.0, 28.0))).clicked() {
            actions.push(Action::Chan(c.id.clone(), op));
            ui.close();
        }
    };
    item(ui, "Open in New Tab", ChanOp::NewTab);
    ui.separator();
    item(ui, "Mark as Unread", ChanOp::MarkUnread);
    item(ui, if fav { "Unfavorite" } else { "Favorite" }, ChanOp::Favorite(!fav));
    let mute_label = match (muted, conversation) {
        (false, false) => "Mute Channel",
        (true, false) => "Unmute Channel",
        (false, true) => "Mute Conversation",
        (true, true) => "Unmute Conversation",
    };
    item(ui, mute_label, ChanOp::Mute(!muted));
    ui.separator();
    if ui.add(egui::Button::new("Copy Link").frame(false).min_size(Vec2::new(210.0, 28.0))).clicked() {
        ui.ctx().copy_text(s.channel_link(c));
        ui.close();
    }
    if !conversation {
        item(ui, "Add Members", ChanOp::AddMembers);
    }
    // Town Square can't be left
    if c.name != "town-square" {
        ui.separator();
        let (label, op) = if conversation { ("Close Conversation", ChanOp::CloseConversation) } else { ("Leave Channel", ChanOp::Leave) };
        if ui.add(egui::Button::new(RichText::new(label).color(th().error)).frame(false).min_size(Vec2::new(210.0, 28.0))).clicked() {
            actions.push(Action::Chan(c.id.clone(), op));
            ui.close();
        }
    }
}

/// Message box like the web app's: the text on top, a formatting toolbar and a send button below.
/// Enter sends and Shift+Enter makes a new line; with `ctrl_send` it's Ctrl+Enter that sends.
/// "alice is typing..." under a message box; the line stays when empty so the box doesn't jump.
fn typing_line(ui: &mut egui::Ui, text: Option<String>) {
    ui.add_space(2.0);
    ui.label(RichText::new(text.unwrap_or_else(|| " ".into())).size(12.0).italics().weak());
}

/// The "@name" being typed at the cursor: where its "@" is (in chars) and what follows it.
fn mention_at(text: &str, cursor: usize) -> Option<(usize, String)> {
    let before: Vec<char> = text.chars().take(cursor).collect();
    let at = before.iter().rposition(|c| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-')))?;
    let starts_word = at == 0 || before[at - 1].is_whitespace() || matches!(before[at - 1], '(' | '[' | '"');
    (before[at] == '@' && starts_word).then(|| (at, before[at + 1..].iter().collect::<String>().to_lowercase()))
}

/// What is being completed at the cursor, with its "@" or "/" and where it starts (in chars): an
/// "@name", or a slash command, which starts the message and may have spaces ("/call st").
fn completing(text: &str, cursor: usize) -> Option<(usize, String)> {
    if let Some((at, name)) = mention_at(text, cursor) {
        return Some((at, format!("@{name}")));
    }
    let before: String = text.chars().take(cursor).collect();
    (before.starts_with('/') && !before.contains('\n')).then_some((0, before))
}

/// Autocomplete for a message box: what to offer (text to put in, about it), and what is typed now.
#[derive(Default)]
struct Mention {
    matches: Vec<(String, String)>,
    query: Option<String>,
}

fn composer(ui: &mut egui::Ui, id: &str, text: &mut String, hint: &str, ctrl_send: bool, mention: &mut Mention) -> bool {
    let id = Id::unique(id);
    let focused = ui.memory(|m| m.has_focus(id));
    // the list for an "@name" or "/command": arrows choose, Enter or Tab puts it in, Escape closes it
    let cursor = egui::TextEdit::load_state(ui.ctx(), id).and_then(|st| st.cursor.char_range()).map(|r| r.primary.index.0);
    let typing = cursor.and_then(|c| completing(text, c)).filter(|_| focused);
    let pick_id = id.with("mention_pick");
    let closed_id = id.with("mention_closed");
    let closed = ui.data(|d| d.get_temp::<Option<(usize, String)>>(closed_id)).flatten();
    let open = typing.is_some() && !mention.matches.is_empty() && closed != typing;
    // the first one again whenever something else is typed
    let typed = typing.as_ref().map(|t| t.1.clone()).unwrap_or_default();
    let last = ui.data(|d| d.get_temp::<(usize, String)>(pick_id)).unwrap_or_default();
    let before = if last.1 == typed { last.0.min(mention.matches.len().saturating_sub(1)) } else { 0 };
    let mut pick = before;
    let mut chosen = None;
    if open {
        // a command typed in full: Enter runs it
        let whole = typed.starts_with('/') && mention.matches[pick].0.eq_ignore_ascii_case(typed.trim_end());
        ui.input_mut(|i| {
            let n = mention.matches.len();
            if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
                pick = (pick + 1) % n;
            }
            if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
                pick = (pick + n - 1) % n;
            }
            if (!whole && i.consume_key(egui::Modifiers::NONE, Key::Enter)) || i.consume_key(egui::Modifiers::NONE, Key::Tab) {
                chosen = Some(pick);
            }
        });
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            ui.data_mut(|d| d.insert_temp(closed_id, typing.clone()));
        }
    }
    let mods = if ctrl_send { egui::Modifiers::COMMAND } else { egui::Modifiers::NONE };
    // exactly Enter (or Ctrl+Enter): egui's consume_key would also take Shift+Enter, which makes a new line
    let send_key = focused
        && ui.input_mut(|i| {
            let at = i.events.iter().position(|e| {
                matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.matches_exact(mods))
            });
            at.map(|at| i.events.remove(at)).is_some()
        });
    if focused {
        for (mods, key, _, before, after) in FORMAT_KEYS {
            if pressed(ui.ctx(), mods, key) {
                wrap_selection(ui.ctx(), id, text, before, after);
            }
        }
    }
    let mut send = false;
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.inactive.bg_stroke)
        .corner_radius(6)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let box_rect = ui.max_rect();
            ui.add(egui::TextEdit::multiline(text).id(id).hint_text(hint).desired_rows(2).desired_width(f32::INFINITY).frame(egui::Frame::NONE).lock_focus(true));
            if open {
                // above the box, as in the web app
                egui::Area::new(id.with("mention_list"))
                    .fade_in(false)
                    .order(egui::Order::Foreground)
                    .fixed_pos(box_rect.left_top() - Vec2::new(12.0, 8.0))
                    .pivot(egui::Align2::LEFT_BOTTOM)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_width(box_rect.width().min(560.0));
                            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                for (i, (put, about)) in mention.matches.iter().enumerate() {
                                    let r = ui.horizontal(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(RichText::new(put).strong().family(crate::markdown::bold()).color(if i == pick { th().link } else { th().center_text }));
                                        if !about.is_empty() {
                                            ui.add(egui::Label::new(RichText::new(about).weak()).truncate().selectable(false));
                                        }
                                    });
                                    let row = ui.interact(r.response.rect, id.with(("mention", i)), egui::Sense::click());
                                    if i == pick {
                                        ui.painter().rect_filled(r.response.rect.expand(2.0), 3, faded(th().link, 0.12));
                                        if pick != before {
                                            row.scroll_to_me(None);
                                        }
                                    }
                                    // only a moving pointer chooses, so a resting one doesn't fight the arrows
                                    if row.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                                        pick = i;
                                    }
                                    if row.clicked() {
                                        chosen = Some(i);
                                    }
                                }
                            });
                        });
                    });
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let tools: [(RichText, &str, &str, &str); 9] = [
                    (RichText::new("B").family(crate::markdown::bold()), "Bold", "**", "**"),
                    (RichText::new("I").italics(), "Italic", "*", "*"),
                    (RichText::new("S").strikethrough(), "Strikethrough", "~~", "~~"),
                    (RichText::new("H"), "Heading", "\n### ", ""),
                    (RichText::new("Link"), "Link", "[", "](https://)"),
                    (RichText::new("</>").monospace(), "Code", "`", "`"),
                    (RichText::new("\u{201C}"), "Quote", "\n> ", ""),
                    (RichText::new("\u{2022}\u{2261}"), "Bulleted list", "\n- ", ""),
                    (RichText::new("1\u{2261}"), "Numbered list", "\n1. ", ""),
                ];
                for (label, tip, before, after) in tools {
                    if ui.add(egui::Button::new(label.color(faded(th().center_text, 0.64))).frame(false).min_size(Vec2::new(28.0, 26.0))).on_hover_text(tip).clicked() {
                        wrap_selection(ui.ctx(), id, text, before, after);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(44.0, 30.0), egui::Sense::click());
                    let ready = !text.trim().is_empty();
                    let fill = if ready { th().button_bg } else { faded(th().center_text, 0.08) };
                    ui.painter().rect_filled(r, 4, fill);
                    let c = r.center();
                    let col = if ready { th().button_text } else { faded(th().center_text, 0.32) };
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![c + Vec2::new(-7.0, -7.0), c + Vec2::new(8.0, 0.0), c + Vec2::new(-7.0, 7.0), c + Vec2::new(-4.0, 0.0)],
                        col,
                        Stroke::NONE,
                    ));
                    if resp.on_hover_text(if ctrl_send { "Send (Ctrl+Enter)" } else { "Send (Enter)" }).clicked() {
                        send = true;
                    }
                });
            });
        });
    if let (Some(i), Some((at, _)), Some(c)) = (chosen, typing.as_ref(), cursor) {
        use egui::text::{CCursor, CCursorRange};
        let byte = |t: &str, c: usize| t.char_indices().nth(c).map(|(i, _)| i).unwrap_or(t.len());
        let name = format!("{} ", mention.matches[i].0);
        let (a, b) = (byte(text, *at), byte(text, c));
        text.replace_range(a..b, &name);
        let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at + name.chars().count()))));
        st.store(ui.ctx(), id);
        ui.memory_mut(|m| m.request_focus(id));
        pick = 0;
    }
    ui.data_mut(|d| d.insert_temp(pick_id, (pick, typed)));
    mention.query = typing.filter(|_| chosen.is_none()).map(|(_, q)| q);
    (send || send_key) && !text.trim().is_empty()
}

/// Formatting shortcuts in a message box: keys, name, and the markdown put around the selection.
const FORMAT_KEYS: [(egui::Modifiers, Key, &str, &str, &str); 3] = [
    (egui::Modifiers::COMMAND, Key::B, "Bold", "**", "**"),
    (egui::Modifiers::COMMAND, Key::I, "Italic", "*", "*"),
    (egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT), Key::K, "Link", "[", "](https://)"),
];

/// Whether exactly these keys were pressed, taking the press. (egui's own `consume_key` also takes
/// presses with Shift or Alt added, so Ctrl+R would swallow Ctrl+Shift+R.)
fn pressed(ctx: &egui::Context, mods: egui::Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| {
        let at = i.events.iter().position(|e| matches!(e, egui::Event::Key { key: k, pressed: true, modifiers, .. } if *k == key && modifiers.matches_exact(mods)));
        at.map(|at| i.events.remove(at)).is_some()
    })
}

/// Puts markdown around the selected text (or at the cursor); a `before` starting with a new line
/// goes at the start of the cursor's line instead.
fn wrap_selection(ctx: &egui::Context, id: Id, text: &mut String, before: &str, after: &str) {
    use egui::text::{CCursor, CCursorRange};
    let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let n = text.chars().count();
    let (mut a, mut b) = st.cursor.char_range().map(|r| {
        let (x, y) = (r.primary.index.0, r.secondary.index.0);
        (x.min(y).min(n), x.max(y).min(n))
    }).unwrap_or((n, n));
    let byte = |t: &String, c: usize| t.char_indices().nth(c).map(|(i, _)| i).unwrap_or(t.len());
    let mut before = before;
    if let Some(prefix) = before.strip_prefix('\n') {
        // line formats go at the start of the line
        let line_start = text[..byte(text, a)].rfind('\n').map(|i| text[..=i].chars().count()).unwrap_or(0);
        a = line_start;
        before = prefix;
        b = b.max(a);
    }
    let bb = byte(text, b);
    text.insert_str(bb, after);
    let ba = byte(text, a);
    text.insert_str(ba, before);
    let shift = before.chars().count();
    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a + shift), CCursor::new(b + shift))));
    st.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

fn is_join_leave(kind: &str) -> bool {
    matches!(
        kind,
        "system_join_channel" | "system_leave_channel" | "system_join_team" | "system_leave_team"
            | "system_add_to_channel" | "system_remove_from_channel" | "system_add_to_team" | "system_remove_from_team"
    )
}

/// (time, day) in the user's clock format ("Clock Display").
fn fmt_time(ms: i64, h24: bool) -> (String, String) {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) => (t.format(if h24 { "%H:%M" } else { "%-I:%M %p" }).to_string(), t.format("%A, %B %-d, %Y").to_string()),
        None => (String::new(), String::new()),
    }
}

/// A line across the message list with a label in the middle: a day, or "New Messages".
fn separator(ui: &mut egui::Ui, label: String, text: Color32, line: egui::Stroke) -> egui::Rect {
    ui.add_space(10.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), egui::Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, line);
    let g = ui.painter().layout_no_wrap(label, egui::FontId::proportional(12.0), text);
    let bg = egui::Rect::from_center_size(r.center(), g.size() + Vec2::new(20.0, 4.0));
    ui.painter().rect_filled(bg, 10, ui.visuals().panel_fill);
    ui.painter().galley(bg.center() - g.size() / 2.0, g, Color32::PLACEHOLDER);
    r
}

/// The messages, oldest first; returns where to open the list: a message a link pointed to, else
/// the "New Messages" line, if drawn.
fn post_list(ui: &mut egui::Ui, s: &Session, posts: &[&Post], center: bool, actions: &mut Vec<Action>) -> Option<egui::Rect> {
    let mut marker = None;
    let mut target = None;
    let mut prev: Option<&Post> = None;
    let mut last_day = String::new();
    let h24 = s.clock_24h();
    let today = fmt_time(chrono::Utc::now().timestamp_millis(), h24).1;
    let hide_join_leave = s.hide_join_leave();
    let click_to_reply = s.pref("display_settings", "click_to_reply") != Some("false");
    let mut new_since = s.new_messages.as_ref().filter(|(c, _)| s.channel.as_ref() == Some(c)).map(|(_, t)| *t);
    for p in posts {
        // replies live in their thread, as with the web app's collapsed reply threads
        if p.delete_at > 0 || (center && !p.root_id.is_empty()) || (hide_join_leave && is_join_leave(&p.kind)) {
            continue;
        }
        let (time, day) = fmt_time(p.create_at, h24);
        if day != last_day {
            let label = if day == today { "Today".to_string() } else { day.clone() };
            separator(ui, label, ui.visuals().strong_text_color(), ui.visuals().widgets.noninteractive.bg_stroke);
            last_day = day;
            prev = None;
        }
        if center && new_since.take_if(|t| p.create_at > *t && p.user_id != s.me.id).is_some() {
            marker = Some(separator(ui, "New Messages".into(), th().separator, egui::Stroke::new(1.0, th().separator)));
            prev = None;
        }
        let system = p.kind.starts_with("system_");
        let same = !system && prev.is_some_and(|q| q.user_id == p.user_id && p.create_at - q.create_at < 5 * 60 * 1000 && !q.kind.starts_with("system_") && q.root_id == p.root_id);
        let key = format!("{}:{}", if center { "channel" } else { "thread" }, p.id);
        let highlight = ui.painter().add(egui::Shape::Noop);
        // "Click to open threads": a click on the message (not on its links or buttons) opens
        // its thread. The click area is last frame's row, added first so everything on it wins.
        let click_id = Id::unique(("row", &key));
        let open_root = if p.root_id.is_empty() { p.id.clone() } else { p.root_id.clone() };
        if center && click_to_reply && !system {
            if let Some(r) = ui.data(|d| d.get_temp::<egui::Rect>(click_id)) {
                if ui.interact(r, click_id, egui::Sense::click()).clicked() {
                    actions.push(Action::Thread(open_root.clone()));
                }
            }
        }
        let row = ui.horizontal_top(|ui| {
            if same {
                ui.add_space(36.0 + ui.spacing().item_spacing.x);
            } else if system {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 18.0, faded(th().center_text, 0.3));
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "M", egui::FontId::new(15.0, crate::markdown::bold()), th().center_bg);
            } else {
                let a = avatar(ui, s, &p.user_id, 36.0, actions);
                if a.clicked() {
                    actions.push(Action::Profile(p.user_id.clone(), a.rect.right_top()));
                }
            }
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                if !same {
                    ui.horizontal(|ui| {
                        let name = ui.add(egui::Label::new(RichText::new(if system { "System".into() } else { s.user_name(&p.user_id) }).strong().family(crate::markdown::bold())).sense(egui::Sense::click()));
                        if !system && name.clone().on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            actions.push(Action::Profile(p.user_id.clone(), name.rect.left_bottom()));
                        }
                        if p.is_pinned {
                            ui.label(RichText::new("📌 Pinned").small().weak());
                        }
                        ui.label(RichText::new(&time).small().weak());
                        if p.kind == "system_ephemeral" {
                            ui.label(RichText::new("(Only visible to you)").small().weak());
                        }
                    });
                }
                if p.kind == "custom_calls" {
                    call_card(ui, s, p, actions);
                } else if system && p.kind != "system_ephemeral" {
                    ui.add(egui::Label::new(RichText::new(&p.message).italics().weak()).wrap().selectable(true));
                } else if !p.message.is_empty() {
                    match crate::markdown::show(ui, &p.message, ui.visuals().hyperlink_color, &s.me.username, &mut |ui, name| draw_emoji(ui, s, name, actions)) {
                        Some(m) if m.is_empty() => {
                            if center && click_to_reply {
                                actions.push(Action::Thread(open_root.clone()));
                            }
                        }
                        Some(m) => {
                            let at = ui.ctx().pointer_latest_pos().unwrap_or_default();
                            actions.push(Action::Profile(m, at));
                        }
                        None => {}
                    }
                    if p.edit_at > 0 {
                        ui.label(RichText::new("✎ Edited").small().italics().weak());
                    }
                }
                for f in &p.metadata.files {
                    let key = format!("file:{}", f.id);
                    let failed = matches!(s.images.get(&key), Some(crate::session::Pic::Failed));
                    if !failed && (f.has_preview_image || (f.mime_type.starts_with("image/") && f.mime_type != "image/svg+xml")) {
                        let r = picture(ui, s, &key, (f.width, f.height), actions);
                        if r.on_hover_text(&f.name).clicked() {
                            actions.push(Action::View(crate::session::Lightbox { key: key.clone(), name: f.name.clone(), file_id: Some(f.id.clone()) }));
                        }
                        continue;
                    }
                    let size = if f.size > 1 << 20 { format!("{:.1} MB", f.size as f64 / 1048576.0) } else { format!("{} KB", (f.size + 1023) / 1024) };
                    if ui.button(format!("📎 {}  ({size})", f.name)).on_hover_text("Save to your download folder").clicked() {
                        actions.push(Action::Download(f.id.clone(), f.name.clone()));
                    }
                }
                if s.pref("display_settings", "link_previews") != Some("false") {
                    for e in &p.metadata.embeds {
                        link_preview(ui, s, p, e, actions);
                    }
                }
                reactions_row(ui, s, p, actions);
                if center && p.root_id.is_empty() {
                    let loaded = posts.iter().filter(|q| q.root_id == p.id && q.delete_at == 0).count();
                    let replies = (p.reply_count as usize).max(loaded);
                    if replies > 0 && ui.link(format!("💬 {replies} {}", if replies == 1 { "reply" } else { "replies" })).clicked() {
                        actions.push(Action::Thread(p.id.clone()));
                    }
                }
            });
        });
        ui.data_mut(|d| d.insert_temp(click_id, row.response.rect));
        let jumped = s.jump.as_ref().is_some_and(|(id, until)| id == &p.id && std::time::Instant::now() < *until);
        if jumped {
            let rect = row.response.rect;
            ui.painter().set(highlight, egui::Shape::rect_filled(rect.expand2(Vec2::new(8.0, 3.0)), 0, faded(th().mention_highlight_bg, 0.35)));
            target = Some(rect);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if !system {
            let rect = row.response.rect;
            if s.hovered.as_deref() == Some(&key) && !jumped {
                ui.painter().set(highlight, egui::Shape::rect_filled(rect.expand2(Vec2::new(8.0, 3.0)), 0, ui.visuals().faint_bg_color));
            }
            if ui.rect_contains_pointer(rect) && !egui::Popup::is_any_open(ui.ctx()) {
                actions.push(Action::Hover(key.clone()));
            }
            if s.hovered.as_deref() == Some(&key) && ui.clip_rect().contains(rect.right_top() + Vec2::new(-4.0, 4.0)) {
                action_bar(ui, s, p, rect, &key, actions);
            }
        }
        ui.add_space(if same { 1.0 } else { 6.0 });
        prev = Some(p);
    }
    target.or(marker)
}

/// Reaction chips under a message: one per emoji with its count; click to add or remove yours.
fn reactions_row(ui: &mut egui::Ui, s: &Session, p: &Post, actions: &mut Vec<Action>) {
    if p.metadata.reactions.is_empty() {
        return;
    }
    let mut groups: Vec<(&str, Vec<&str>)> = vec![];
    for r in &p.metadata.reactions {
        match groups.iter_mut().find(|g| g.0 == r.emoji_name) {
            Some(g) => g.1.push(&r.user_id),
            None => groups.push((&r.emoji_name, vec![&r.user_id])),
        }
    }
    ui.horizontal_wrapped(|ui| {
        for (name, users) in groups {
            let mine = users.contains(&s.me.id.as_str());
            let count = RichText::new(format!(" {}", users.len())).size(13.0);
            let who: Vec<String> = users.iter().map(|u| s.user_name(u)).collect();
            // yours: light blue chip with a blue border, as in the web app
            let mut btn = match emoji_image(s, name, 18.0, actions) {
                Some(img) => egui::Button::new((img, count)),
                None => egui::Button::new(RichText::new(format!("{}{}", crate::emoji::glyph(name).unwrap_or(format!(":{name}:")), count.text())).size(13.0)),
            }
            .corner_radius(10);
            if mine {
                btn = btn.fill(th().button_bg.gamma_multiply(0.16)).stroke(Stroke::new(1.0, th().button_bg));
            }
            if ui.add(btn).on_hover_text(format!("{} reacted with :{name}:", who.join(", "))).clicked() {
                actions.push(Action::React(p.id.clone(), name.to_string()));
            }
        }
        emoji_picker(ui, s, None, &p.id, actions);
    });
}

/// Mattermost's own picture for an emoji: the server's `/static/emoji/<code>.png`, or the
/// server's custom emoji of that name. None until it has loaded (or when there is none).
fn emoji_image(s: &Session, name: &str, size: f32, actions: &mut Vec<Action>) -> Option<egui::Image<'static>> {
    let key = match crate::emoji::code(name) {
        Some(code) => format!("url:{}/static/emoji/{code}.png", s.api.base),
        None => format!("custom:{name}"),
    };
    match s.images.get(&key) {
        Some(crate::session::Pic::Ready(t)) => Some(egui::Image::new(egui::load::SizedTexture::new(t.id(), Vec2::splat(size)))),
        Some(_) => None,
        None => {
            actions.push(Action::LoadImage(key));
            None
        }
    }
}

fn emoji_picker(ui: &mut egui::Ui, s: &Session, label: Option<&str>, post: &str, actions: &mut Vec<Action>) {
    let button = match label {
        Some(l) => ui.button(RichText::new(l).size(13.0)),
        None => icon_button(ui, Glyph::Smiley, false),
    }
    .on_hover_text("Add reaction");
    egui::Popup::menu(&button).show(|ui| {
        let id = Id::unique("emoji_search");
        let mut query: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        ui.add(egui::TextEdit::singleline(&mut query).hint_text("Search emoji").desired_width(250.0));
        ui.data_mut(|d| d.insert_temp(id, query.clone()));
        let names: Vec<&str> = if query.trim().is_empty() { crate::emoji::QUICK.to_vec() } else { crate::emoji::search(&query, 48) };
        egui::Grid::new(("emoji", post)).show(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                let btn = match emoji_image(s, name, 24.0, actions) {
                    Some(img) => egui::Button::new(img).frame(false),
                    None => egui::Button::new(RichText::new(crate::emoji::glyph(name).unwrap_or_default()).size(20.0)).frame(false),
                };
                if ui.add(btn).on_hover_text(format!(":{name}:")).clicked() {
                    actions.push(Action::React(post.to_string(), name.to_string()));
                    ui.data_mut(|d| d.remove::<String>(id));
                    ui.close();
                }
                if i % 8 == 7 {
                    ui.end_row();
                }
            }
        });
        if names.is_empty() {
            ui.label(RichText::new("No emoji found").weak());
        }
    });
}

#[derive(Clone, Copy)]
enum Glyph {
    Smiley,
    Bookmark,
    Reply,
    Dots,
}

/// Small one-colour icons of the message action bar, drawn with shapes.
/// The pane at the right (a thread, search). Without room for it beside the chat (half a screen,
/// say) it covers the chat until closed; returns true then.
fn side_pane(ui: &mut egui::Ui, pane: impl FnOnce(&mut egui::Ui)) -> bool {
    let room = ui.available_width();
    if room < CHAT_MIN + THREAD_MIN {
        egui::CentralPanel::default().show(ui, pane);
        return true;
    }
    egui::Panel::right("thread").default_size(380.0).size_range(THREAD_MIN..=(room - CHAT_MIN).min(600.0)).show(ui, pane);
    false
}

/// What can be typed in a search besides words, as the web app's hints.
const SEARCH_HINTS: [(&str, &str); 7] = [
    ("from:", "Messages from a user"),
    ("in:", "Messages in a channel"),
    ("on:", "Messages on a date (2026-12-31)"),
    ("before:", "Messages before a date"),
    ("after:", "Messages after a date"),
    ("-", "Exclude search terms"),
    ("\"\"", "Messages with phrases"),
];

/// Search: the box, hints until something is searched, then the messages found, newest first.
fn search_pane(ui: &mut egui::Ui, s: &mut Session, covers: bool, actions: &mut Vec<Action>) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(if s.search.mentions { "Recent Mentions" } else { "Search" }).strong().family(crate::markdown::bold()).size(16.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(egui::Button::new(RichText::new("✕").size(16.0)).frame(false)).on_hover_text("Close").clicked() {
                actions.push(Action::CloseSearch);
            }
        });
    });
    ui.add_space(4.0);
    let id = Id::unique("search_box");
    let focused = ui.memory(|m| m.has_focus(id));
    let enter = focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
    if focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        actions.push(Action::CloseSearch);
    }
    ui.add(egui::TextEdit::singleline(&mut s.search.typed).id(id).hint_text("Search messages").margin(Margin::symmetric(10, 8)).desired_width(f32::INFINITY));
    if enter {
        s.run_search();
    }
    if std::mem::take(&mut s.search.focus) {
        cursor_to_end(ui.ctx(), id, &s.search.typed);
    }
    ui.add_space(4.0);
    if s.search.busy {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            ui.spinner();
        });
        return;
    }
    let mut hint = None;
    match &s.search.found {
        None => {
            ui.label(RichText::new("Search options").strong().family(crate::markdown::bold()));
            for (term, about) in SEARCH_HINTS {
                let r = ui.horizontal(|ui| {
                    let r = ui.add(egui::Button::new(RichText::new(term).strong().family(crate::markdown::bold())).small());
                    ui.label(RichText::new(about).weak());
                    r.clicked()
                });
                if r.inner {
                    hint = Some(term);
                }
            }
        }
        Some(Err(why)) => {
            ui.colored_label(th().error, why);
        }
        Some(Ok(found)) if found.is_empty() => {
            ui.label(RichText::new(format!("No results for \u{201C}{}\u{201D}", s.search.asked)).strong().family(crate::markdown::bold()));
            ui.label(RichText::new("Check the spelling or try another search.").weak());
        }
        Some(Ok(found)) => {
            let n = found.len();
            let count = if n >= api::SEARCH_PAGE { format!("The newest {n} messages") } else { format!("{n} message{}", if n == 1 { "" } else { "s" }) };
            ui.label(RichText::new(count).small().weak());
            ui.separator();
            egui::ScrollArea::vertical().id_salt(&s.search.asked).auto_shrink([false, false]).show(ui, |ui| {
                for p in found {
                    found_post(ui, s, p, covers, actions);
                }
            });
        }
    }
    if let Some(term) = hint {
        let t = &mut s.search.typed;
        if !t.is_empty() && !t.ends_with(' ') {
            t.push(' ');
        }
        t.push_str(term);
        cursor_to_end(ui.ctx(), id, &s.search.typed);
    }
}

/// Gives a text box the focus with the cursor after its text (inside closing quotes).
fn cursor_to_end(ctx: &egui::Context, id: Id, text: &str) {
    use egui::text::{CCursor, CCursorRange};
    let at = text.chars().count() - usize::from(text.ends_with("\"\""));
    let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
    st.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

/// One search result: where and when, then the message; a click goes to it.
fn found_post(ui: &mut egui::Ui, s: &Session, p: &Post, covers: bool, actions: &mut Vec<Action>) {
    let (time, day) = fmt_time(p.create_at, s.clock_24h());
    let place = s.channels.iter().find(|c| c.id == p.channel_id).map(|c| s.channel_title(c)).unwrap_or_else(|| "Another channel".into());
    // the whole card takes clicks: last frame's area, added first so links and names on it win
    let card_id = Id::unique(("found", &p.id));
    let mut go = false;
    let mut hovered = false;
    if let Some(r) = ui.data(|d| d.get_temp::<egui::Rect>(card_id)) {
        let resp = ui.interact(r, card_id, egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        go = resp.clicked();
        hovered = resp.contains_pointer();
    }
    let fill = if hovered { ui.visuals().faint_bg_color } else { Color32::TRANSPARENT };
    let card = egui::Frame::new().fill(fill).corner_radius(4).inner_margin(Margin::symmetric(8, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(format!("{place}  ·  {day}")).small().weak()).truncate().selectable(false));
        ui.horizontal_top(|ui| {
            avatar(ui, s, &p.user_id, 32.0, actions);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(s.user_name(&p.user_id)).strong().family(crate::markdown::bold())).selectable(false));
                    ui.label(RichText::new(&time).small().weak());
                    if !p.root_id.is_empty() {
                        ui.label(RichText::new("Reply in a thread").small().weak());
                    }
                });
                match crate::markdown::show(ui, &p.message, ui.visuals().hyperlink_color, &s.me.username, &mut |ui, name| draw_emoji(ui, s, name, actions)) {
                    Some(m) if m.is_empty() => go = true,
                    Some(m) => actions.push(Action::Profile(m, ui.ctx().pointer_latest_pos().unwrap_or_default())),
                    None => {}
                }
                for f in &p.metadata.files {
                    ui.add(egui::Label::new(RichText::new(format!("📎 {}", f.name)).weak()).truncate().selectable(false));
                }
            });
        });
    });
    ui.data_mut(|d| d.insert_temp(card_id, card.response.rect));
    if go {
        actions.push(Action::Found(Box::new(p.clone()), covers));
    }
    ui.separator();
}

/// An emoji inside a message, by name; false when there is no such emoji.
fn draw_emoji(ui: &mut egui::Ui, s: &Session, name: &str, actions: &mut Vec<Action>) -> bool {
    if let Some(img) = emoji_image(s, name, 20.0, actions) {
        ui.add(img).on_hover_text(format!(":{name}:"));
        return true;
    }
    let glyph = crate::emoji::glyph(name);
    if let Some(g) = &glyph {
        ui.label(RichText::new(g.clone()).size(17.0)).on_hover_text(format!(":{name}:"));
    }
    glyph.is_some()
}

/// One evenly sized cell of the message hover bar, highlighted under the pointer.
fn bar_cell(ui: &mut egui::Ui, active: bool) -> (egui::Rect, egui::Response, Color32) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(34.0, 32.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 4, faded(th().button_bg, 0.16));
    }
    let col = if resp.hovered() || active { th().button_bg } else { faded(th().center_text, 0.64) };
    (r, resp.on_hover_cursor(egui::CursorIcon::PointingHand), col)
}

/// A quick-reaction cell: the emoji picture centred at 22 px.
fn emoji_cell(ui: &mut egui::Ui, s: &Session, name: &str, actions: &mut Vec<Action>) -> egui::Response {
    let (r, resp, _) = bar_cell(ui, false);
    let at = egui::Rect::from_center_size(r.center(), Vec2::splat(22.0));
    match emoji_image(s, name, 22.0, actions) {
        Some(img) => img.paint_at(ui, at),
        None => {
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, crate::emoji::glyph(name).unwrap_or_default(), egui::FontId::proportional(18.0), th().center_text);
        }
    }
    resp.on_hover_text(format!(":{name}:"))
}

fn icon_button(ui: &mut egui::Ui, glyph: Glyph, active: bool) -> egui::Response {
    let (r, resp, col) = bar_cell(ui, active);
    let (c, st, p) = (r.center(), Stroke::new(1.5, col), ui.painter());
    match glyph {
        Glyph::Smiley => {
            p.circle_stroke(c + Vec2::new(-1.5, 1.0), 7.0, st);
            p.circle_filled(c + Vec2::new(-4.0, -1.0), 1.1, col);
            p.circle_filled(c + Vec2::new(1.0, -1.0), 1.1, col);
            let arc: Vec<egui::Pos2> = (0..=8).map(|i| {
                let a = std::f32::consts::PI * (0.15 + 0.7 * i as f32 / 8.0);
                c + Vec2::new(-1.5 + 4.0 * a.cos(), 2.5 + 2.5 * a.sin())
            }).collect();
            p.add(egui::Shape::line(arc, st));
            p.line_segment([c + Vec2::new(6.0, -8.0), c + Vec2::new(6.0, -3.0)], st);
            p.line_segment([c + Vec2::new(3.5, -5.5), c + Vec2::new(8.5, -5.5)], st);
        }
        Glyph::Bookmark => {
            let pts = vec![c + Vec2::new(-5.0, -7.0), c + Vec2::new(5.0, -7.0), c + Vec2::new(5.0, 8.0), c + Vec2::new(0.0, 4.0), c + Vec2::new(-5.0, 8.0)];
            if active {
                p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
            } else {
                p.add(egui::Shape::closed_line(pts, st));
            }
        }
        Glyph::Reply => {
            p.add(egui::Shape::line(vec![c + Vec2::new(-2.0, -6.0), c + Vec2::new(-7.0, -1.0), c + Vec2::new(-2.0, 4.0)], st));
            let curve: Vec<egui::Pos2> = (0..=8).map(|i| {
                let t = i as f32 / 8.0;
                c + Vec2::new(-7.0 + 13.0 * t, -1.0 + 7.0 * t * t)
            }).collect();
            p.add(egui::Shape::line(curve, st));
        }
        Glyph::Dots => {
            for dx in [-5.0, 0.0, 5.0] {
                p.circle_filled(c + Vec2::new(dx, 0.0), 1.6, col);
            }
        }
    }
    resp
}

/// Floating actions on the hovered message, as in the web app: recent reactions, add reaction,
/// save, reply and the "…" menu.
fn action_bar(ui: &mut egui::Ui, s: &Session, p: &Post, rect: egui::Rect, key: &str, actions: &mut Vec<Action>) {
    let mine = p.user_id == s.me.id;
    let saved = s.is_saved(&p.id);
    let root = if p.root_id.is_empty() { p.id.clone() } else { p.root_id.clone() };
    egui::Area::new(Id::unique(("actions", key)))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.right_top() + Vec2::new(-8.0, -16.0))
        .pivot(egui::Align2::RIGHT_TOP)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(Margin::same(4)).corner_radius(8).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for name in ["heart", "+1", "fire"] {
                        if emoji_cell(ui, s, name, actions).clicked() {
                            actions.push(Action::React(p.id.clone(), name.into()));
                        }
                    }
                    emoji_picker(ui, s, None, &p.id, actions);
                    if icon_button(ui, Glyph::Bookmark, saved).on_hover_text(if saved { "Remove from saved" } else { "Save message" }).clicked() {
                        actions.push(Action::Save(p.id.clone(), !saved));
                    }
                    if icon_button(ui, Glyph::Reply, false).on_hover_text("Reply").clicked() {
                        actions.push(Action::Thread(root.clone()));
                    }
                    let dots = icon_button(ui, Glyph::Dots, false).on_hover_text("Message actions");
                    egui::Popup::menu(&dots).show(|ui| {
                        ui.set_min_width(280.0);
                        let following = p.is_following.unwrap_or(mine);
                        let mut items: Vec<(&str, &str, Key, Action, bool)> = vec![
                            ("Reply", "R", Key::R, Action::Thread(root.clone()), false),
                            (if following { "Unfollow message" } else { "Follow message" }, "F", Key::F, Action::Follow(root.clone(), !following), false),
                            ("Mark as Unread", "U", Key::U, Action::MarkUnread(p.id.clone()), false),
                            (if saved { "Remove from Saved" } else { "Save Message" }, "S", Key::S, Action::Save(p.id.clone(), !saved), false),
                            (if p.is_pinned { "Unpin from Channel" } else { "Pin to Channel" }, "P", Key::P, Action::Pin(p.id.clone(), !p.is_pinned), true),
                            ("Copy Link", "K", Key::K, Action::Hover(String::new()), true),
                        ];
                        if mine {
                            items.push(("Edit", "E", Key::E, Action::Edit(p.id.clone()), false));
                        }
                        items.push(("Copy Text", "C", Key::C, Action::Hover(String::new()), false));
                        if mine {
                            items.push(("Delete", "Delete", Key::Delete, Action::Delete(p.id.clone()), false));
                        }
                        for (label, short, key, action, sep_after) in items {
                            if label == "Mark as Unread" {
                                // after Mark as Unread comes Remind, as in the original
                                let hit = ui.add(egui::Button::new(label).shortcut_text(short).frame(false).min_size(Vec2::new(270.0, 30.0))).clicked()
                                    || ui.input(|i| i.key_pressed(key) && i.modifiers.is_none());
                                if hit {
                                    actions.push(action);
                                    ui.close();
                                    break;
                                }
                                remind_menu(ui, s, &p.id, actions);
                                continue;
                            }
                            let text = if label == "Delete" { RichText::new(label).color(th().error) } else { RichText::new(label) };
                            let hit = ui.add(egui::Button::new(text).shortcut_text(short).frame(false).min_size(Vec2::new(270.0, 30.0))).clicked()
                                || ui.input(|i| i.key_pressed(key) && i.modifiers.is_none());
                            if hit {
                                match label {
                                    "Copy Link" => ui.ctx().copy_text(s.permalink(&p.id)),
                                    "Copy Text" => ui.ctx().copy_text(p.message.clone()),
                                    _ => actions.push(action),
                                }
                                ui.close();
                                break;
                            }
                            if sep_after {
                                ui.separator();
                            }
                        }
                    });
                });
            });
        });
}

/// Profile card, edit box and delete confirmation for the active server.
fn post_dialogs(ctx: &egui::Context, s: &mut Session, download_dir: &str) {
    lightbox(ctx, s, download_dir);
    finder(ctx, s, download_dir);
    if let Some((key, at)) = s.profile.clone() {
        let user = s.user_by_key(&key).cloned();
        let mut close = false;
        let mut dm = None;
        let mut sink = vec![];
        let area = egui::Area::new(Id::unique("profile")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(Margin::same(18)).show(ui, |ui| {
                ui.set_width(300.0);
                let Some(u) = &user else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("@{key}"));
                    });
                    return;
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    close = ui.add(egui::Button::new(RichText::new("✕").size(16.0)).frame(false)).on_hover_text("Close").clicked();
                });
                ui.vertical_centered(|ui| {
                    // large photo with the status dot, as on the web app's card
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(128.0), egui::Sense::hover());
                    paint_avatar(ui, s, &u.id, r, &mut sink);
                    let status = s.statuses.get(&u.id).cloned();
                    let dot = r.center() + Vec2::angled(std::f32::consts::FRAC_PI_4) * 56.0;
                    let st = status.as_ref().map(|x| x.0.as_str()).unwrap_or("offline");
                    ui.painter().circle_filled(dot, 11.0, ui.visuals().window_fill);
                    match st {
                        "online" => ui.painter().circle_filled(dot, 8.0, th().online),
                        "away" => ui.painter().circle_filled(dot, 8.0, Color32::from_rgb(0xf5, 0xab, 0x00)),
                        "dnd" => ui.painter().circle_filled(dot, 8.0, th().error),
                        _ => ui.painter().circle_stroke(dot, 7.0, Stroke::new(2.0, faded(th().center_text, 0.64))),
                    };
                    ui.add_space(6.0);
                    let seen = match status {
                        Some((st, _)) if st == "online" => "Online".to_string(),
                        Some((_, last)) if last > 0 => last_online(last),
                        _ => String::new(),
                    };
                    if !seen.is_empty() {
                        ui.label(RichText::new(seen).small().weak());
                    }
                    let full = format!("{} {}", u.first_name, u.last_name).trim().to_string();
                    if !full.is_empty() {
                        ui.label(RichText::new(full).family(crate::markdown::bold()).size(21.0));
                    }
                    ui.label(RichText::new(format!("@{}", u.username)).size(15.5));
                    if !u.position.is_empty() {
                        ui.label(RichText::new(&u.position).size(15.5));
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                if !u.email.is_empty() {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(18.0, 14.0), egui::Sense::hover());
                        let col = faded(th().center_text, 0.64);
                        let env = r.shrink2(Vec2::new(1.0, 2.0));
                        ui.painter().rect_stroke(env, 1, Stroke::new(1.3, col), egui::StrokeKind::Inside);
                        ui.painter().add(egui::Shape::line(vec![env.left_top(), env.center_top() + Vec2::new(0.0, 5.0), env.right_top()], Stroke::new(1.3, col)));
                        ui.hyperlink_to(&u.email, format!("mailto:{}", u.email));
                    });
                }
                if let Some(tz) = u.time_zone().and_then(|n| n.parse::<chrono_tz::Tz>().ok()) {
                    use chrono::{Offset, TimeZone};
                    let now = chrono::Utc::now().with_timezone(&tz);
                    let secs = tz.offset_from_utc_datetime(&now.naive_utc()).fix().local_minus_utc();
                    let (h, m) = (secs / 3600, (secs.abs() % 3600) / 60);
                    let gmt = if m == 0 { format!("GMT{h:+}") } else { format!("GMT{h:+}:{m:02}") };
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Local Time ({gmt})")).small().family(crate::markdown::bold()));
                    ui.label(now.format(if s.clock_24h() { "%H:%M" } else { "%-I:%M %p" }).to_string());
                }
                if let Some((emoji, text)) = u.custom_status() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Status").small().family(crate::markdown::bold()));
                    ui.horizontal(|ui| {
                        if let Some(img) = emoji_image(s, &emoji, 18.0, &mut sink) {
                            ui.add(img);
                        } else if let Some(g) = crate::emoji::glyph(&emoji) {
                            ui.label(g);
                        }
                        ui.label(text);
                    });
                }
                ui.add_space(6.0);
                ui.separator();
                ui.horizontal(|ui| {
                    let label = if u.id == s.me.id { "Message yourself" } else { "Message" };
                    if ui.add(egui::Button::new(RichText::new(label).color(th().button_text)).fill(th().button_bg).min_size(Vec2::new(0.0, 34.0))).clicked() {
                        dm = Some(u.id.clone());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.link("Copy @handle").clicked() {
                            ui.ctx().copy_text(format!("@{}", u.username));
                            close = true;
                        }
                    });
                });
            });
        });
        // pictures the card asked for start loading next frame
        for a in sink {
            if let Action::LoadImage(k) = a {
                s.load_image(&k);
            }
        }
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
        let opened_now = ctx.input(|i| i.pointer.interact_pos()) == Some(at);
        if let Some(id) = dm {
            s.open_dm(&id);
        } else if close || ctx.input(|i| i.key_pressed(Key::Escape)) || (outside && !opened_now) {
            s.profile = None;
        }
    }
    if let Some((_, text)) = &mut s.editing {
        let mut save = false;
        let mut cancel = false;
        egui::Modal::new(Id::unique("edit_post")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading("Edit message");
            ui.add(egui::TextEdit::multiline(text).desired_rows(4).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                save = ui.add(egui::Button::new(RichText::new("Save").color(Color32::WHITE)).fill(th().button_bg)).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            s.save_edit();
        } else if cancel {
            s.editing = None;
        }
    }
    if let Some(cid) = s.leaving.clone() {
        let name = s.channels.iter().find(|c| c.id == cid).map(|c| s.channel_title(c)).unwrap_or_default();
        let (mut yes, mut no) = (false, false);
        egui::Modal::new(Id::unique("leave_channel")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(format!("Leave private channel {name}"));
            ui.label("You'll need an invitation from a member to join it again.");
            ui.horizontal(|ui| {
                yes = ui.add(egui::Button::new(RichText::new("Leave").color(Color32::WHITE)).fill(th().error)).clicked();
                no = ui.button("Cancel").clicked();
            });
        });
        if yes {
            s.leave_channel(&cid);
        }
        if yes || no {
            s.leaving = None;
        }
    }
    if let Some((cid, mut name)) = s.adding_member.clone() {
        let title = s.channels.iter().find(|c| c.id == cid).map(|c| s.channel_title(c)).unwrap_or_default();
        let (mut add, mut cancel) = (false, false);
        egui::Modal::new(Id::unique("add_members")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(format!("Add people to {title}"));
            let r = ui.add(egui::TextEdit::singleline(&mut name).hint_text("@username").desired_width(f32::INFINITY));
            r.request_focus();
            ui.horizontal(|ui| {
                add = ui.add(egui::Button::new(RichText::new("Add").color(Color32::WHITE)).fill(th().button_bg)).clicked()
                    || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            });
        });
        if add && !name.trim().is_empty() {
            s.add_member(&cid, &name);
            s.adding_member = None;
        } else if cancel {
            s.adding_member = None;
        } else {
            s.adding_member = Some((cid, name));
        }
    }
    if let Some((post, mut date, mut time)) = s.custom_reminder.clone() {
        let (mut set, mut cancel) = (false, false);
        let at = local_time(&date, &time);
        egui::Modal::new(Id::unique("custom_reminder")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("Set a reminder");
            ui.horizontal(|ui| {
                ui.label("Date");
                ui.add(egui::TextEdit::singleline(&mut date).hint_text("YYYY-MM-DD").desired_width(120.0));
                ui.label("Time");
                ui.add(egui::TextEdit::singleline(&mut time).hint_text("HH:MM").desired_width(70.0));
            });
            let ok = at.is_some_and(|t| t > chrono::Utc::now().timestamp());
            if !ok {
                ui.colored_label(th().error, "Pick a date and time in the future (e.g. 2026-12-01 and 09:30).");
            }
            ui.horizontal(|ui| {
                set = ui.add_enabled(ok, egui::Button::new(RichText::new("Set reminder").color(Color32::WHITE)).fill(th().button_bg)).clicked();
                cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            });
        });
        if set {
            if let Some(at) = at {
                s.set_reminder(&post, at);
            }
            s.custom_reminder = None;
        } else if cancel {
            s.custom_reminder = None;
        } else {
            s.custom_reminder = Some((post, date, time));
        }
    }
    if s.deleting.is_some() {
        let mut yes = false;
        let mut no = false;
        egui::Modal::new(Id::unique("delete_post")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Delete message");
            ui.label("Are you sure you want to delete this message? Replies to it are deleted too.");
            ui.horizontal(|ui| {
                yes = ui.add(egui::Button::new(RichText::new("Delete").color(Color32::WHITE)).fill(th().error)).clicked();
                no = ui.button("Cancel").clicked();
            });
        });
        if yes {
            s.confirm_delete();
        } else if no {
            s.deleting = None;
        }
    }
}

/// A picture in a message, scaled to fit (at most 480×320), loaded in the background.
fn picture(ui: &mut egui::Ui, s: &Session, key: &str, size_hint: (i64, i64), actions: &mut Vec<Action>) -> egui::Response {
    use crate::session::Pic;
    let pic = s.images.get(key);
    if pic.is_none() {
        actions.push(Action::LoadImage(key.to_string()));
    }
    let (w, h) = match pic {
        Some(Pic::Ready(t)) => (t.resolution()[0] as f32, t.resolution()[1] as f32),
        _ if size_hint.0 > 0 && size_hint.1 > 0 => (size_hint.0 as f32, size_hint.1 as f32),
        _ => (240.0, 135.0),
    };
    let scale = (ui.available_width().min(480.0) / w).min(320.0 / h).min(1.0);
    let size = Vec2::new(w * scale, h * scale);
    match pic {
        Some(Pic::Ready(t)) => ui
            .add(egui::Image::from_texture(t).fit_to_exact_size(size).corner_radius(4).sense(egui::Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand),
        // a picture that couldn't be loaded takes no room
        Some(Pic::Failed) => ui.allocate_response(Vec2::ZERO, egui::Sense::hover()),
        _ => {
            let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            ui.painter().rect_filled(r, 4, ui.visuals().faint_bg_color);
            resp
        }
    }
}

/// Link preview card (Open Graph title, description, site and picture), or a linked picture.
fn link_preview(ui: &mut egui::Ui, s: &Session, p: &Post, e: &crate::api::Embed, actions: &mut Vec<Action>) {
    let size_of = |url: &str| p.metadata.images.get(url).map(|i| (i.width, i.height)).unwrap_or((0, 0));
    match e.kind.as_str() {
        "image" => {
            let key = format!("url:{}", e.url);
            let r = picture(ui, s, &key, size_of(&e.url), actions);
            let r = crate::markdown::link_menu(r, &e.url);
            if r.clicked() {
                let name = e.url.rsplit('/').next().unwrap_or("picture").to_string();
                actions.push(Action::View(crate::session::Lightbox { key, name, file_id: None }));
            }
        }
        "opengraph" => {
            let d = &e.data;
            let text = |k: &str| d[k].as_str().unwrap_or("").trim().to_string();
            let (title, desc, site) = (text("title"), text("description"), text("site_name"));
            if title.is_empty() && desc.is_empty() {
                return;
            }
            let img = d["images"].get(0).and_then(|i| {
                let url = i["secure_url"].as_str().filter(|u| !u.is_empty()).or(i["url"].as_str())?.to_string();
                let own = (i["width"].as_i64().unwrap_or(0), i["height"].as_i64().unwrap_or(0));
                let size = if own.0 > 0 && own.1 > 0 { own } else { size_of(&url) };
                Some((url, size))
            });
            ui.horizontal_top(|ui| {
                let (bar, _) = ui.allocate_exact_size(Vec2::new(4.0, 64.0), egui::Sense::hover());
                ui.painter().rect_filled(bar, 2, ui.visuals().widgets.noninteractive.bg_stroke.color);
                ui.vertical(|ui| {
                    // a plain 520 would stretch a narrower pane, and every message after this one
                    ui.set_max_width(ui.available_width().min(520.0));
                    if !site.is_empty() {
                        ui.label(RichText::new(site).small().weak());
                    }
                    if !title.is_empty() {
                        crate::markdown::link_menu(ui.hyperlink_to(RichText::new(title).family(crate::markdown::bold()), &e.url), &e.url);
                    }
                    if !desc.is_empty() {
                        let short: String = desc.chars().take(300).collect();
                        ui.add(egui::Label::new(RichText::new(short).weak()).wrap());
                    }
                    if let Some((u, size)) = img {
                        if picture(ui, s, &format!("url:{u}"), size, actions).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(&e.url));
                        }
                    }
                });
            });
        }
        _ => {}
    }
}

/// The desktop shell's own bar: light grey, or dark with dark mode (independent of the server theme).
fn shell_colors(dark: bool) -> (Color32, Color32) {
    if dark { (Color32::from_rgb(0x20, 0x21, 0x24), Color32::from_rgb(0xe8, 0xe8, 0xea)) } else { (Color32::from_rgb(0xeb, 0xeb, 0xee), Color32::from_rgb(0x3f, 0x43, 0x50)) }
}

/// A one-colour gear drawn with shapes (the emoji font would draw a coloured one).
fn gear_button(ui: &mut egui::Ui, color: Color32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::click());
    let c = r.center();
    let col = if resp.hovered() { color } else { faded(color, 0.8) };
    let p = ui.painter();
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        let d = Vec2::angled(a);
        p.line_segment([c + d * 6.0, c + d * 9.0], Stroke::new(3.0, col));
    }
    p.circle_stroke(c, 5.5, Stroke::new(2.5, col));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A button that looks like a search field: magnifier and label (only the magnifier when narrow).
fn search_box(ui: &mut egui::Ui, width: f32, label: &str, color: Color32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), egui::Sense::click());
    let text = faded(color, 0.72);
    ui.painter().rect_filled(r, 4, faded(color, if resp.hovered() { 0.16 } else { 0.08 }));
    let c = r.left_center() + Vec2::new(15.0, -1.0);
    ui.painter().circle_stroke(c, 4.5, Stroke::new(1.5, text));
    ui.painter().line_segment([c + Vec2::splat(3.4), c + Vec2::splat(7.0)], Stroke::new(1.5, text));
    if width > 80.0 {
        ui.painter().text(r.left_center() + Vec2::new(30.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), text);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A telephone handset, as the web app's call icons.
fn paint_phone(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    use std::f32::consts::PI;
    let pts: Vec<egui::Pos2> = (0..=12).map(|i| {
        let a = PI * (1.05 + 0.9 * i as f32 / 12.0);
        c + Vec2::new(a.cos(), a.sin()) * 6.0 + Vec2::new(0.0, 3.0)
    }).collect();
    p.add(egui::Shape::line(pts.clone(), egui::Stroke::new(2.4, color)));
    for e in [pts[0], pts[12]] {
        p.circle_filled(e + Vec2::new(0.0, 0.5), 2.4, color);
    }
}

/// "Start call", "Join call" with who is in it, or "Leave call", at the right of the channel
/// header. The call runs inside the app.
fn call_button(ui: &mut egui::Ui, s: &Session, channel: &str, actions: &mut Vec<Action>) {
    let people: Vec<&String> = s.calls.get(channel).map(|v| v.iter().filter(|u| !u.is_empty()).collect()).unwrap_or_default();
    let ongoing = s.calls.contains_key(channel);
    let mine = s.in_call.as_ref().is_some_and(|(h, _)| h.channel == channel);
    let (label, color, fill, tip) = if mine {
        ("Leave call", Color32::WHITE, th().error, "Leave the call")
    } else if ongoing {
        ("Join call", th().button_text, th().online, "Join the call, muted")
    } else {
        ("Start call", th().link, Color32::TRANSPARENT, "Start a call here, muted")
    };
    let b = egui::Button::new(RichText::new(format!("     {label}")).color(color).size(14.0)).fill(fill).stroke(egui::Stroke::NONE);
    let r = ui.add(b).on_hover_text(tip);
    paint_phone(ui.painter(), r.rect.left_center() + Vec2::new(14.0, 0.0), color);
    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        actions.push(if mine { Action::LeaveCall } else { Action::JoinCall(channel.to_string()) });
    }
    for u in people.iter().take(3).rev() {
        avatar(ui, s, u, 22.0, actions).on_hover_text(s.user_name(u));
    }
    if people.len() > 3 {
        ui.label(RichText::new(format!("+{}", people.len() - 3)).weak());
    }
}

/// A microphone, crossed out when it's off.
fn paint_mic(p: &egui::Painter, c: egui::Pos2, color: Color32, on: bool) {
    let line = Stroke::new(1.5, color);
    p.rect_filled(egui::Rect::from_center_size(c + Vec2::new(0.0, -2.5), Vec2::new(5.0, 9.0)), 2.5, color);
    let cup = (0..=10).map(|i| c + Vec2::angled(std::f32::consts::PI * i as f32 / 10.0) * 5.0 + Vec2::new(0.0, -1.0)).collect();
    p.add(egui::Shape::line(cup, line));
    p.line_segment([c + Vec2::new(0.0, 4.0), c + Vec2::new(0.0, 7.0)], line);
    if !on {
        p.line_segment([c + Vec2::new(-6.5, -7.0), c + Vec2::new(6.5, 6.5)], line);
    }
}

/// The call this app is in, at the bottom of the sidebar: where, how it's going, who is in it
/// (a green ring around whoever is talking), the microphone and Leave.
fn call_bar(ui: &mut egui::Ui, s: &Session, actions: &mut Vec<Action>) {
    let Some((h, status)) = s.in_call.as_ref() else { return };
    let text = th().sidebar_header_text;
    let place = s.channels.iter().find(|c| c.id == h.channel).map(|c| s.channel_title(c)).unwrap_or_default();
    ui.horizontal(|ui| {
        let (dot, label) = match status {
            crate::call::Status::Connected => (th().online, "In call"),
            _ => (WARN, "Connecting…"),
        };
        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 4.0, dot);
        ui.label(RichText::new(label).color(text).strong().family(crate::markdown::bold()));
        ui.label(RichText::new(&place).color(faded(text, 0.7))).on_hover_text(&place);
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let people: Vec<&String> = s.calls.get(&h.channel).map(|v| v.iter().filter(|u| !u.is_empty()).collect()).unwrap_or_default();
        for u in people.iter().take(6) {
            let talking = s.talking.contains(*u);
            let name = s.user_name(u);
            let r = avatar(ui, s, u, 24.0, actions).on_hover_text(if talking { format!("{name} is talking") } else { name });
            if talking {
                ui.painter().circle_stroke(r.rect.center(), 13.5, Stroke::new(2.0, th().online));
            }
        }
        if people.len() > 6 {
            ui.label(RichText::new(format!("+{}", people.len() - 6)).color(text));
        }
    });
    ui.add_space(4.0);
    if matches!(status, crate::call::Status::Connected) {
        let (label, color, fill) = if s.mic_on { ("     Mute", th().button_text, th().online) } else { ("     Unmute", text, faded(text, 0.12)) };
        let b = egui::Button::new(RichText::new(label).color(color)).fill(fill).min_size(Vec2::new(ui.available_width(), 28.0));
        let keys = ui.ctx().format_shortcut(&shortcut(Cmd::Mute).expect("has one"));
        let tip = if s.mic_on { format!("Everyone hears you ({keys})") } else { format!("Nobody hears you ({keys}). Use headphones, or the others hear themselves.") };
        let r = ui.add(b).on_hover_text(tip);
        paint_mic(ui.painter(), r.rect.left_center() + Vec2::new(16.0, 0.0), color, s.mic_on);
        if r.clicked() {
            actions.push(Action::ToggleMic);
        }
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let b = egui::Button::new(RichText::new("     Leave").color(Color32::WHITE)).fill(th().error);
        let r = ui.add(b);
        paint_phone(ui.painter(), r.rect.left_center() + Vec2::new(14.0, 0.0), Color32::WHITE);
        if r.clicked() {
            actions.push(Action::LeaveCall);
        }
        if let Some(link) = s.call_link(&h.channel) {
            if ui.link(RichText::new("Continue in browser").color(faded(text, 0.8))).on_hover_text("Leave here and rejoin in your browser").clicked() {
                actions.push(Action::LeaveCall);
                ui.ctx().open_url(egui::OpenUrl::new_tab(link));
            }
        }
    });
}

/// A call message: when it started and, once over, how long it lasted; "Join" while it's on.
fn call_card(ui: &mut egui::Ui, s: &Session, p: &Post, actions: &mut Vec<Action>) {
    let (start, end) = (p.props["start_at"].as_i64().unwrap_or(p.create_at), p.props["end_at"].as_i64().unwrap_or(0));
    let on = end == 0 && s.calls.contains_key(&p.channel_id);
    egui::Frame::new().stroke(ui.visuals().widgets.noninteractive.bg_stroke).corner_radius(6).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 16.0, if on { th().online } else { faded(th().center_text, 0.16) });
            paint_phone(ui.painter(), r.center(), if on { Color32::WHITE } else { th().center_text });
            ui.vertical(|ui| {
                let h24 = s.clock_24h();
                if on {
                    ui.label(RichText::new(format!("{} started a call", s.user_name(&p.user_id))).strong().family(crate::markdown::bold()));
                    ui.label(RichText::new(format!("Started at {}", fmt_time(start, h24).0)).small().weak());
                } else {
                    ui.label(RichText::new("Call ended").strong().family(crate::markdown::bold()));
                    let mins = ((end.max(start) - start) / 60_000).max(1);
                    let lasted = if end > 0 { format!("Lasted {mins} minute{}", if mins == 1 { "" } else { "s" }) } else { String::new() };
                    ui.label(RichText::new(format!("Started at {}  {lasted}", fmt_time(start, h24).0)).small().weak());
                }
            });
            let mine = s.in_call.as_ref().is_some_and(|(h, _)| h.channel == p.channel_id);
            if on && !mine {
                ui.add_space(16.0);
                let b = egui::Button::new(RichText::new("Join call").color(th().button_text)).fill(th().online);
                if ui.add(b).on_hover_text("Join the call, muted").clicked() {
                    actions.push(Action::JoinCall(p.channel_id.clone()));
                }
                if let Some(link) = s.call_link(&p.channel_id) {
                    if ui.link("Open in browser").on_hover_text("Join in your browser instead").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(link));
                    }
                }
            }
        });
    });
}

fn avatar(ui: &mut egui::Ui, s: &Session, user_id: &str, size: f32, actions: &mut Vec<Action>) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    paint_avatar(ui, s, user_id, r, actions);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_avatar(ui: &egui::Ui, s: &Session, user_id: &str, r: egui::Rect, actions: &mut Vec<Action>) {
    let key = format!("avatar:{user_id}");
    match s.images.get(&key) {
        Some(crate::session::Pic::Ready(t)) => {
            egui::Image::new(egui::load::SizedTexture::new(t.id(), r.size())).corner_radius((r.width() / 2.0) as u8).paint_at(ui, r);
        }
        other => {
            if other.is_none() {
                actions.push(Action::LoadImage(key));
            }
            ui.painter().circle_filled(r.center(), r.width() / 2.0, color_for(user_id));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, initials(&s.user_name(user_id)), egui::FontId::proportional(r.width() * 0.38), Color32::WHITE);
        }
    }
}

/// "Send Messages on CTRL+ENTER": always, or only for drafts that start a code block.
fn ctrl_send(s: &Session, draft: &str) -> bool {
    match s.pref("advanced_settings", "send_on_ctrl_enter") {
        Some("true") => true,
        _ => s.pref("advanced_settings", "code_block_ctrl_enter") != Some("false") && draft.trim_start().starts_with("```"),
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(19.0).family(crate::markdown::bold()));
    ui.add_space(4.0);
    ui.separator();
}

/// One settings row: title, current value, and an "Edit" that opens its editor in place.
fn setting_row(ui: &mut egui::Ui, open: &mut Option<&'static str>, key: &'static str, title: &str, value: &str, editor: impl FnOnce(&mut egui::Ui)) {
    let editing = *open == Some(key);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).family(crate::markdown::bold()));
            if !editing {
                ui.label(RichText::new(value).weak());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let label = if editing { "Done" } else { "✎ Edit" };
            if ui.link(label).clicked() {
                *open = if editing { None } else { Some(key) };
            }
        });
    });
    if editing {
        ui.indent(key, editor);
    }
    ui.add_space(6.0);
    ui.separator();
}

/// The Mattermost preferences sections (Display, Sidebar, Advanced) for the signed-in server.
fn server_prefs(ui: &mut egui::Ui, s: &mut Session, tab: &str, edit: &mut Option<&'static str>) {
    let mut set: Option<(&str, &str, String)> = None;
    match tab {
        "Notifications" => {
            section(ui, "Notifications");
            let sound = s.notification_sound();
            setting_row(ui, edit, "sound", "Notification sound", sound.as_deref().unwrap_or("Off"), |ui| {
                ui.label(RichText::new("Played with desktop notifications for direct messages and mentions.").weak());
                if ui.radio(sound.is_none(), "Off").clicked() {
                    s.set_notify_props(&[("desktop_sound", "false")]);
                }
                for (name, _) in crate::sound::SOUNDS {
                    if ui.radio(sound.as_deref() == Some(name), name).clicked() {
                        s.set_notify_props(&[("desktop_sound", "true"), ("desktop_notification_sound", name)]);
                        crate::sound::play(name);
                    }
                }
            });
        }
        "Display" => {
            section(ui, "Display Settings");
            let h24 = s.clock_24h();
            setting_row(ui, edit, "clock", "Clock Display", if h24 { "24-hour clock (example: 16:00)" } else { "12-hour clock (example: 4:00 PM)" }, |ui| {
                if ui.radio(!h24, "12-hour clock (example: 4:00 PM)").clicked() {
                    set = Some(("display_settings", "use_military_time", "false".into()));
                }
                if ui.radio(h24, "24-hour clock (example: 16:00)").clicked() {
                    set = Some(("display_settings", "use_military_time", "true".into()));
                }
            });
            let previews = s.pref("display_settings", "link_previews") != Some("false");
            setting_row(ui, edit, "previews", "Website Link Previews", if previews { "On" } else { "Off" }, |ui| {
                for (on, label) in [(true, "On"), (false, "Off")] {
                    if ui.radio(previews == on, label).clicked() {
                        set = Some(("display_settings", "link_previews", on.to_string()));
                    }
                }
            });
        }
        "Sidebar" => {
            section(ui, "Sidebar Settings");
            let n = s.pref("sidebar_settings", "limit_visible_dms_gms").unwrap_or("40").to_string();
            setting_row(ui, edit, "dms", "Number of direct messages to show", &n, |ui| {
                for v in ["10", "15", "20", "40"] {
                    if ui.radio(n == v, v).clicked() {
                        set = Some(("sidebar_settings", "limit_visible_dms_gms", v.into()));
                    }
                }
            });
        }
        _ => {
            section(ui, "Advanced Settings");
            let mode = match (s.pref("advanced_settings", "send_on_ctrl_enter"), s.pref("advanced_settings", "code_block_ctrl_enter")) {
                (Some("true"), _) => 0,
                (_, Some("false")) => 2,
                _ => 1,
            };
            let labels = ["On for all messages", "On only for code blocks starting with ```", "Off"];
            setting_row(ui, edit, "ctrl", "Send Messages on CTRL+ENTER", labels[mode], |ui| {
                for (i, l) in labels.iter().enumerate() {
                    if ui.radio(mode == i, *l).clicked() {
                        let (all, code) = match i { 0 => ("true", "true"), 1 => ("false", "true"), _ => ("false", "false") };
                        set = Some(("advanced_settings", "send_on_ctrl_enter", all.into()));
                        s.set_pref("advanced_settings", "code_block_ctrl_enter", code);
                    }
                }
            });
            let jl = !s.hide_join_leave();
            setting_row(ui, edit, "jl", "Enable Join/Leave Messages", if jl { "On" } else { "Off" }, |ui| {
                for (on, label) in [(true, "On"), (false, "Off")] {
                    if ui.radio(jl == on, label).clicked() {
                        set = Some(("advanced_settings", "join_leave", on.to_string()));
                    }
                }
            });
        }
    }
    if let Some((c, n, v)) = set {
        s.set_pref(c, n, &v);
    }
}

/// "Last online …" as the web app words it.
fn last_online(ms: i64) -> String {
    let mins = (chrono::Utc::now().timestamp_millis() - ms).max(0) / 60_000;
    match mins {
        0 => "Last online just now".into(),
        1..=59 => format!("Last online {mins} min. ago"),
        60..=1439 => format!("Last online {} hr. ago", mins / 60),
        1440..=2879 => "Last online yesterday".into(),
        _ => format!("Last online {} days ago", mins / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_online_wording() {
        let now = chrono::Utc::now().timestamp_millis();
        assert_eq!(last_online(now - 30_000), "Last online just now");
        assert_eq!(last_online(now - 5 * 60_000), "Last online 5 min. ago");
        assert_eq!(last_online(now - 23 * 3_600_000), "Last online 23 hr. ago");
        assert_eq!(last_online(now - 30 * 3_600_000), "Last online yesterday");
        assert_eq!(last_online(now - 5 * 86_400_000), "Last online 5 days ago");
    }

    #[test]
    fn join_leave_messages() {
        assert!(is_join_leave("system_join_channel"));
        assert!(is_join_leave("system_add_to_team"));
        assert!(!is_join_leave("system_header_change"));
        assert!(!is_join_leave(""));
    }

    #[test]
    fn toolbar_wraps_the_selection_or_starts_the_line() {
        use egui::text::{CCursor, CCursorRange};
        let ctx = egui::Context::default();
        let id = Id::unique("toolbar-test");
        let select = |a: usize, b: usize| {
            let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
            st.store(&ctx, id);
        };
        let mut text = String::from("make это bold");
        select(5, 8);
        wrap_selection(&ctx, id, &mut text, "**", "**");
        assert_eq!(text, "make **это** bold");
        let mut text = String::from("one\nsecond line");
        select(6, 6);
        wrap_selection(&ctx, id, &mut text, "\n> ", "");
        assert_eq!(text, "one\n> second line");
    }

    #[test]
    fn initials_of_names() {
        assert_eq!(initials("Design Studio"), "DS");
        assert_eq!(initials("bob"), "BO");
    }
}

// ---------- the app menu (File, Edit, View, History, Window, Help), as the original's ----------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Cmd {
    /// Ctrl+K, from the web app rather than the desktop menu.
    FindChannels,
    /// The rest of the web app's keys: search this channel, mentions, the channel above/below...
    Search,
    Mentions,
    Shortcuts,
    ChannelAbove,
    ChannelBelow,
    UnreadAbove,
    UnreadBelow,
    MessageBox,
    JoinCall,
    Mute,
    Settings,
    SignInToAnotherServer,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Reload,
    ClearCacheAndReload,
    Fullscreen,
    ActualSize,
    ZoomIn,
    ZoomOut,
    ClearDataForServer,
    ClearAllData,
    ToggleDarkMode,
    Back,
    Forward,
    Minimize,
    Zoom,
    ShowServers,
    Server(usize),
    NextTab,
    PreviousTab,
    UserGuide,
    ReportProblem,
    CheckUpdates,
}

const MAC: bool = cfg!(target_os = "macos");

/// The original's accelerators (index.js menu template); CmdOrCtrl is egui's COMMAND.
fn shortcut(cmd: Cmd) -> Option<egui::KeyboardShortcut> {
    use egui::{KeyboardShortcut as K, Modifiers as M};
    let cs = M::COMMAND | M::SHIFT;
    let window_mods = if MAC { M::COMMAND | M::CTRL } else { M::CTRL | M::SHIFT };
    Some(match cmd {
        Cmd::FindChannels => K::new(M::COMMAND, Key::K),
        Cmd::Search => K::new(M::COMMAND, Key::F),
        Cmd::Mentions => K::new(cs, Key::M),
        Cmd::Shortcuts => K::new(M::COMMAND, Key::Slash),
        Cmd::ChannelAbove => K::new(M::ALT, Key::ArrowUp),
        Cmd::ChannelBelow => K::new(M::ALT, Key::ArrowDown),
        Cmd::UnreadAbove => K::new(M::ALT | M::SHIFT, Key::ArrowUp),
        Cmd::UnreadBelow => K::new(M::ALT | M::SHIFT, Key::ArrowDown),
        Cmd::MessageBox => K::new(cs, Key::L),
        Cmd::JoinCall => K::new(M::COMMAND | M::ALT, Key::S),
        Cmd::Mute => K::new(cs, Key::Space),
        Cmd::Settings => K::new(M::COMMAND, Key::Comma),
        Cmd::Exit => K::new(M::COMMAND, Key::Q),
        Cmd::Undo => K::new(M::COMMAND, Key::Z),
        Cmd::Redo => K::new(cs, Key::Z),
        Cmd::Cut => K::new(M::COMMAND, Key::X),
        Cmd::Copy => K::new(M::COMMAND, Key::C),
        Cmd::Paste => K::new(M::COMMAND, Key::V),
        Cmd::SelectAll => K::new(M::COMMAND, Key::A),
        Cmd::Reload => K::new(M::COMMAND, Key::R),
        Cmd::ClearCacheAndReload => K::new(cs, Key::R),
        Cmd::Fullscreen if MAC => K::new(M::COMMAND | M::CTRL, Key::F),
        Cmd::Fullscreen => K::new(M::NONE, Key::F11),
        Cmd::ActualSize => K::new(M::COMMAND, Key::Num0),
        Cmd::ZoomIn => K::new(M::COMMAND, Key::Equals),
        Cmd::ZoomOut => K::new(M::COMMAND, Key::Minus),
        Cmd::Back if MAC => K::new(M::COMMAND, Key::OpenBracket),
        Cmd::Back => K::new(M::ALT, Key::ArrowLeft),
        Cmd::Forward if MAC => K::new(M::COMMAND, Key::CloseBracket),
        Cmd::Forward => K::new(M::ALT, Key::ArrowRight),
        Cmd::ShowServers => K::new(window_mods, Key::S),
        Cmd::Server(i) => K::new(window_mods, [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9].get(i).copied()?),
        Cmd::NextTab => K::new(M::CTRL, Key::Tab),
        Cmd::PreviousTab => K::new(M::CTRL | M::SHIFT, Key::Tab),
        _ => return None,
    })
}

/// Shortcuts the text box already handles itself; the menu only shows them.
fn text_box_handles(cmd: Cmd) -> bool {
    matches!(cmd, Cmd::Undo | Cmd::Redo | Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::SelectAll)
}

enum Item {
    Do(String, Cmd, bool),
    Text(String),
    Sep,
}

impl App {
    fn menu(&self) -> Vec<(&'static str, Vec<Item>)> {
        use Item::*;
        let s = self.sessions.get(self.active());
        let ready = s.is_some_and(|s| s.phase == Phase::Ready);
        let do_ = |l: &str, c: Cmd| Do(l.to_string(), c, true);
        let mut window = vec![do_("Minimize", Cmd::Minimize), do_("Zoom", Cmd::Zoom), Sep, do_("Show Servers", Cmd::ShowServers)];
        for (i, sv) in self.cfg.servers.iter().enumerate().take(9) {
            window.push(Do(sv.name.clone(), Cmd::Server(i), true));
        }
        window.extend([Sep, Do("Select Next Tab".into(), Cmd::NextTab, ready), Do("Select Previous Tab".into(), Cmd::PreviousTab, ready)]);
        let server_version = s.map(|s| s.server_version.clone()).filter(|v| !v.is_empty()).unwrap_or_else(|| "Unavailable".into());
        vec![
            ("File", vec![
                do_(if MAC { "Preferences..." } else { "Settings..." }, Cmd::Settings),
                do_("Sign in to Another Server", Cmd::SignInToAnotherServer),
                Sep,
                do_(if MAC { "Quit" } else { "Exit" }, Cmd::Exit),
            ]),
            ("Edit", vec![
                do_("Undo", Cmd::Undo),
                do_("Redo", Cmd::Redo),
                Sep,
                do_("Cut", Cmd::Cut),
                do_("Copy", Cmd::Copy),
                do_("Paste", Cmd::Paste),
                do_("Select All", Cmd::SelectAll),
            ]),
            ("View", vec![
                Do("Reload".into(), Cmd::Reload, ready),
                Do("Clear Cache and Reload".into(), Cmd::ClearCacheAndReload, ready),
                do_("Toggle Full Screen", Cmd::Fullscreen),
                Sep,
                do_("Actual Size", Cmd::ActualSize),
                do_("Zoom In", Cmd::ZoomIn),
                do_("Zoom Out", Cmd::ZoomOut),
                Sep,
                Do("Clear Data for Current Server".into(), Cmd::ClearDataForServer, s.is_some()),
                Do("Clear All Data".into(), Cmd::ClearAllData, !self.sessions.is_empty()),
                Sep,
                do_("Toggle Dark Mode", Cmd::ToggleDarkMode),
            ]),
            ("History", vec![
                Do("Back".into(), Cmd::Back, s.is_some_and(|s| s.can_go_back())),
                Do("Forward".into(), Cmd::Forward, s.is_some_and(|s| s.can_go_forward())),
            ]),
            ("Window", window),
            ("Help", vec![
                Text(format!("Desktop App Version {}", env!("CARGO_PKG_VERSION"))),
                Text(format!("Server Version {server_version}")),
                Sep,
                do_("User guide", Cmd::UserGuide),
                do_("Keyboard shortcuts", Cmd::Shortcuts),
                do_("Report a problem", Cmd::ReportProblem),
                do_("Check for Updates", Cmd::CheckUpdates),
            ]),
        ]
    }

    /// The "⋮" button at the far left of the bar, as in the original, with the menus inside.
    fn app_menu(&mut self, ui: &mut egui::Ui, fg: Color32) {
        let (r, resp) = ui.allocate_exact_size(Vec2::new(30.0, 30.0), egui::Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, 4, faded(fg, 0.1));
        }
        for dy in [-6.0, 0.0, 6.0] {
            ui.painter().circle_filled(r.center() + Vec2::new(0.0, dy), 1.8, fg);
        }
        let resp = resp.on_hover_text("Menu").on_hover_cursor(egui::CursorIcon::PointingHand);
        let mut chosen = None;
        let menu = self.menu();
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(170.0);
            for (title, items) in &menu {
                ui.menu_button(*title, |ui| {
                    ui.set_min_width(260.0);
                    for item in items {
                        match item {
                            Item::Sep => {
                                ui.separator();
                            }
                            Item::Text(t) => {
                                ui.label(RichText::new(t).weak());
                            }
                            Item::Do(label, cmd, enabled) => {
                                let mut b = egui::Button::new(label.as_str());
                                if let Some(sc) = shortcut(*cmd) {
                                    b = b.shortcut_text(ui.ctx().format_shortcut(&sc));
                                }
                                if ui.add_enabled(*enabled, b).clicked() {
                                    chosen = Some(*cmd);
                                    ui.close();
                                }
                            }
                        }
                    }
                });
            }
        });
        if let Some(cmd) = chosen {
            self.run(ui.ctx(), cmd);
        }
    }

    /// Keyboard shortcuts work without opening the menu.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        let mut cmds = vec![
            Cmd::FindChannels, Cmd::Search, Cmd::Mentions, Cmd::Shortcuts, Cmd::ChannelAbove, Cmd::ChannelBelow, Cmd::UnreadAbove,
            Cmd::UnreadBelow, Cmd::MessageBox, Cmd::JoinCall, Cmd::Mute, Cmd::Settings, Cmd::Exit, Cmd::Reload, Cmd::ClearCacheAndReload, Cmd::Fullscreen, Cmd::ActualSize,
            Cmd::ZoomIn, Cmd::ZoomOut, Cmd::Back, Cmd::Forward, Cmd::ShowServers, Cmd::NextTab, Cmd::PreviousTab,
        ];
        cmds.extend((0..self.cfg.servers.len().min(9)).map(Cmd::Server));
        for cmd in cmds {
            debug_assert!(!text_box_handles(cmd));
            if let Some(sc) = shortcut(cmd) {
                // "+" is Shift+"=" on many keyboards, so zooming isn't picky
                let hit = if matches!(cmd, Cmd::ZoomIn | Cmd::ZoomOut) { ctx.input_mut(|i| i.consume_shortcut(&sc)) } else { pressed(ctx, sc.modifiers, sc.logical_key) };
                if hit {
                    self.run(ctx, cmd);
                }
            }
        }
    }

    fn run(&mut self, ctx: &egui::Context, cmd: Cmd) {
        let active = self.active();
        let key = |k: Key, m: egui::Modifiers| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m };
        match cmd {
            Cmd::FindChannels => {
                if let Some(s) = self.sessions.get_mut(active).filter(|s| s.phase == Phase::Ready) {
                    s.finder = if s.finder.is_some() { None } else { Some(Default::default()) };
                }
            }
            Cmd::Shortcuts => self.shortcuts_open = !self.shortcuts_open,
            // the call may be on another server than the one showing
            Cmd::Mute => self.sessions.iter_mut().for_each(|s| s.toggle_mic()),
            Cmd::Search | Cmd::Mentions | Cmd::ChannelAbove | Cmd::ChannelBelow | Cmd::UnreadAbove | Cmd::UnreadBelow | Cmd::MessageBox | Cmd::JoinCall => {
                let Some(s) = self.sessions.get_mut(active).filter(|s| s.phase == Phase::Ready) else { return };
                match cmd {
                    Cmd::Search => s.search_here(),
                    Cmd::Mentions => s.recent_mentions(),
                    Cmd::MessageBox => {
                        let id = if s.thread.is_some() { "thread_box" } else { "main_box" };
                        ctx.memory_mut(|m| m.request_focus(Id::unique(id)));
                    }
                    Cmd::JoinCall => {
                        if let Some(c) = s.channel.clone().filter(|_| s.calls_on && s.in_call.is_none()) {
                            s.join_call(&c);
                        }
                    }
                    _ => s.step_sidebar(matches!(cmd, Cmd::ChannelBelow | Cmd::UnreadBelow), matches!(cmd, Cmd::UnreadAbove | Cmd::UnreadBelow)),
                }
            }
            Cmd::Settings => self.settings_open = true,
            Cmd::ShowServers => {
                self.settings_open = true;
                self.settings_tab = 1;
            }
            Cmd::SignInToAnotherServer => self.form = Some(ServerForm::default()),
            Cmd::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Undo => self.pending_keys.push(key(Key::Z, egui::Modifiers::COMMAND)),
            Cmd::Redo => self.pending_keys.push(key(Key::Z, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT)),
            Cmd::SelectAll => self.pending_keys.push(key(Key::A, egui::Modifiers::COMMAND)),
            Cmd::Cut => ctx.send_viewport_cmd(egui::ViewportCommand::RequestCut),
            Cmd::Copy => ctx.send_viewport_cmd(egui::ViewportCommand::RequestCopy),
            Cmd::Paste => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            Cmd::Reload | Cmd::ClearCacheAndReload => {
                if let Some(s) = self.sessions.get_mut(active) {
                    s.reload(cmd == Cmd::ClearCacheAndReload);
                }
            }
            Cmd::Fullscreen => {
                let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
            }
            Cmd::ActualSize => ctx.set_zoom_factor(1.0),
            Cmd::ZoomIn => ctx.set_zoom_factor((ctx.zoom_factor() + 0.1).min(3.0)),
            Cmd::ZoomOut => ctx.set_zoom_factor((ctx.zoom_factor() - 0.1).max(0.5)),
            Cmd::ClearDataForServer | Cmd::ClearAllData => {
                let which: Vec<usize> = if cmd == Cmd::ClearAllData { (0..self.sessions.len()).collect() } else { vec![active] };
                for i in which {
                    if let Some(s) = self.sessions.get_mut(i) {
                        s.sign_out();
                        s.images.clear();
                        self.tokens.tokens.remove(&s.url);
                    }
                }
                self.tokens.save();
                self.toast("Signed out and cleared the saved data", false);
            }
            Cmd::ToggleDarkMode => {
                self.cfg.dark_mode = !self.cfg.dark_mode;
                self.cfg.save();
                crate::theme::set(if self.cfg.dark_mode { crate::theme::onyx() } else { crate::theme::DENIM });
                self.apply_theme(ctx);
            }
            Cmd::Back => {
                if let Some(s) = self.sessions.get_mut(active) {
                    s.go_back();
                }
            }
            Cmd::Forward => {
                if let Some(s) = self.sessions.get_mut(active) {
                    s.go_forward();
                }
            }
            Cmd::Minimize => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Cmd::Zoom => {
                let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
            }
            Cmd::Server(i) => {
                if i < self.sessions.len() {
                    self.cfg.last_active_server = i;
                    self.cfg.save();
                }
            }
            Cmd::NextTab | Cmd::PreviousTab => {
                if let Some(s) = self.sessions.get_mut(active).filter(|s| s.phase == Phase::Ready) {
                    s.step_channel(if cmd == Cmd::NextTab { 1 } else { -1 });
                }
            }
            Cmd::UserGuide => ctx.open_url(egui::OpenUrl::new_tab("https://docs.mattermost.com/guides/collaborate.html")),
            Cmd::CheckUpdates => {
                self.update_asked = true;
                self.check_update();
            }
            Cmd::ReportProblem => {
                let link = self.sessions.get(active).map(|s| s.report_link.clone()).filter(|l| !l.is_empty());
                ctx.open_url(egui::OpenUrl::new_tab(link.unwrap_or_else(|| "https://mattermost.com/pl/report-a-bug".into())));
            }
        }
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn menu_shortcuts_match_the_original() {
        assert_eq!(shortcut(Cmd::Reload), Some(egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::R)));
        assert_eq!(shortcut(Cmd::Server(0)).map(|s| s.logical_key), Some(Key::Num1));
        assert_eq!(shortcut(Cmd::Server(9)), None, "only servers 1-9 get a shortcut");
        assert_eq!(shortcut(Cmd::UserGuide), None);
        // the text box's own shortcuts are never taken from it
        assert!(text_box_handles(Cmd::Copy) && !text_box_handles(Cmd::Reload));
    }
}

/// Tomorrow at 09:00, local time: the date and "09:00".
fn tomorrow_9() -> (chrono::NaiveDate, String) {
    let day = chrono::Local::now().date_naive() + chrono::Duration::days(1);
    (day, "09:00".into())
}

/// A local date and time ("2026-12-01", "09:30") as Unix seconds.
fn local_time(date: &str, time: &str) -> Option<i64> {
    use chrono::TimeZone;
    let t = chrono::NaiveDateTime::parse_from_str(&format!("{} {}", date.trim(), time.trim()), "%Y-%m-%d %H:%M").ok()?;
    chrono::Local.from_local_datetime(&t).earliest().map(|t| t.timestamp())
}

/// Remind > 30 mins, 1 hour, 2 hours, Tomorrow (09:00), Custom.
fn remind_menu(ui: &mut egui::Ui, s: &Session, post: &str, actions: &mut Vec<Action>) {
    ui.menu_button(RichText::new("Remind"), |ui| {
        ui.set_min_width(240.0);
        ui.label(RichText::new("Set a reminder for:").family(crate::markdown::bold()));
        let now = chrono::Utc::now().timestamp();
        for (label, mins) in [("30 mins", 30), ("1 hour", 60), ("2 hours", 120)] {
            if ui.add(egui::Button::new(label).frame(false).min_size(Vec2::new(230.0, 30.0))).clicked() {
                actions.push(Action::Remind(post.to_string(), now + mins * 60));
                ui.close();
            }
        }
        let (day, nine) = tomorrow_9();
        let shown = day.format("%a, ").to_string() + if s.clock_24h() { "09:00" } else { "9:00 AM" };
        if ui.add(egui::Button::new("Tomorrow").shortcut_text(shown).frame(false).min_size(Vec2::new(230.0, 30.0))).clicked() {
            if let Some(at) = local_time(&day.format("%Y-%m-%d").to_string(), &nine) {
                actions.push(Action::Remind(post.to_string(), at));
            }
            ui.close();
        }
        if ui.add(egui::Button::new("Custom").frame(false).min_size(Vec2::new(230.0, 30.0))).clicked() {
            actions.push(Action::RemindCustom(post.to_string()));
            ui.close();
        }
    });
}

#[cfg(test)]
mod remind_tests {
    use super::*;

    #[test]
    fn reminder_times() {
        let (day, nine) = tomorrow_9();
        assert_eq!(nine, "09:00");
        assert_eq!(day, chrono::Local::now().date_naive() + chrono::Duration::days(1));
        let at = local_time(&day.format("%Y-%m-%d").to_string(), &nine).unwrap();
        assert!(at > chrono::Utc::now().timestamp());
        assert_eq!(local_time("2026-13-40", "09:00"), None);
        assert_eq!(local_time("2026-12-01", "9am"), None);
    }
}

#[cfg(test)]
mod narrow_tests {
    use super::*;

    /// A link preview stays inside a narrow pane instead of stretching the whole message list.
    #[test]
    fn link_preview_fits_a_narrow_pane() {
        let ctx = egui::Context::default();
        let (tx, _rx) = std::sync::mpsc::channel();
        let s = Session::new(1, "http://127.0.0.1:9", None, Bus { tx, ctx: ctx.clone() });
        let long = "A long description of the page that has to wrap. ".repeat(6);
        let p: Post = serde_json::from_value(serde_json::json!({"id": "p", "channel_id": "c", "user_id": "u", "metadata": {"embeds": [
            {"type": "opengraph", "url": "https://example.com", "data": {"title": "A page with a title that is long enough to wrap", "description": long, "site_name": "Example"}}]}}))
        .unwrap();
        let mut width = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(240.0, 600.0))), |ui| {
                link_preview(ui, &s, &p, &p.metadata.embeds[0], &mut vec![]);
                width = ui.min_rect().width();
            });
        });
        out.textures_delta.clear();
        assert!(width > 100.0 && width <= 241.0, "{width}");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod note_tests {
    /// Run as `dbus-run-session -- cargo test note_click -- --ignored`: a stand-in for the desktop's
    /// notification service, on a private bus, clicks the notification; the app is told.
    #[test]
    #[ignore]
    fn note_click_is_reported() {
        struct Desktop(std::sync::mpsc::Sender<Vec<String>>);
        #[zbus::interface(name = "org.freedesktop.Notifications")]
        impl Desktop {
            #[allow(clippy::too_many_arguments)]
            fn notify(&self, _app: String, _replaces: u32, _icon: String, _summary: String, _body: String, actions: Vec<String>, _hints: std::collections::HashMap<String, zbus::zvariant::OwnedValue>, _timeout: i32) -> u32 {
                let _ = self.0.send(actions);
                7
            }
            #[zbus(signal)]
            async fn action_invoked(e: &zbus::object_server::SignalEmitter<'_>, id: u32, action: &str) -> zbus::Result<()>;
        }
        // never on the desktop's own bus, where a real notification would pop up
        if !std::env::var("DBUS_SESSION_BUS_ADDRESS").is_ok_and(|a| a.contains("guid=")) {
            eprintln!("skipped: run it with dbus-run-session");
            return;
        }
        let (tx, asked) = std::sync::mpsc::channel();
        let desktop = zbus::blocking::connection::Builder::session().unwrap().name("org.freedesktop.Notifications").unwrap().serve_at("/org/freedesktop/Notifications", Desktop(tx)).unwrap().build().unwrap();
        let (done_tx, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || super::show_note("Server: bob", "lunch?", move || done_tx.send(()).unwrap()));
        let actions = asked.recv_timeout(std::time::Duration::from_secs(5)).expect("the notification was shown");
        assert_eq!(actions, ["default", "Open"], "a click on it is asked for");
        std::thread::sleep(std::time::Duration::from_millis(300));
        let iface = desktop.object_server().interface::<_, Desktop>("/org/freedesktop/Notifications").unwrap();
        zbus::block_on(Desktop::action_invoked(iface.signal_emitter(), 7, "default")).unwrap();
        done.recv_timeout(std::time::Duration::from_secs(5)).expect("the click is reported");
    }
}

#[cfg(test)]
mod finder_tests {
    use super::*;

    /// "Find Channels" with these keys pressed in it; returns the session after.
    fn press(keys: &[Key]) -> Session {
        let ctx = egui::Context::default();
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut s = Session::new(1, "http://127.0.0.1:9", None, Bus { tx, ctx: ctx.clone() });
        s.channels = ["alpha", "beta"].iter().map(|n| serde_json::from_value(serde_json::json!({"id": n, "type": "O", "name": n, "display_name": n})).unwrap()).collect();
        s.finder = Some(Default::default());
        let mut frame = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |_| finder(&ctx, &mut s, ""));
            out.textures_delta.clear();
        };
        frame(vec![]);
        frame(vec![]);
        for k in keys {
            frame(vec![egui::Event::Key { key: *k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        }
        s
    }

    #[test]
    fn enter_opens_and_escape_closes() {
        let s = press(&[Key::ArrowDown, Key::Enter]);
        assert!(s.finder.is_none());
        assert_eq!(s.channel.as_deref(), Some("beta"), "the second one");
        let s = press(&[Key::Escape]);
        assert!(s.finder.is_none(), "Esc closes it");
        assert_eq!(s.channel, None);
        assert!(press(&[]).finder.is_some(), "stays open otherwise");
    }
}

#[cfg(test)]
mod composer_tests {
    use super::*;

    /// Runs one frame of the message box with these key presses; returns (sent, text after).
    fn press(text: &str, keys: &[(Key, egui::Modifiers)], ctrl_send: bool) -> (bool, String) {
        let (sent, text, _) = press_with(text, keys, ctrl_send, &[]);
        (sent, text)
    }

    /// The same, offering these people for an "@name"; also returns the "@name" typed after.
    fn press_with(text: &str, keys: &[(Key, egui::Modifiers)], ctrl_send: bool, people: &[&str]) -> (bool, String, Option<String>) {
        let ctx = egui::Context::default();
        let mut text = text.to_string();
        let mut sent = false;
        let id = Id::unique("main_box");
        let mut query = None;
        let mut frame = |ctx: &egui::Context, events: Vec<egui::Event>, text: &mut String, sent: &mut bool| {
            let input = egui::RawInput { events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut m = Mention { matches: people.iter().map(|p| (p.to_string(), String::new())).collect(), query: None };
                    *sent |= composer(ui, "main_box", text, "Write", ctrl_send, &mut m);
                    query = m.query;
                });
            });
            // no renderer here: drop the font texture updates
            out.textures_delta.clear();
        };
        frame(&ctx, vec![], &mut text, &mut sent);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&ctx, vec![], &mut text, &mut sent);
        let events = keys
            .iter()
            .map(|(k, m)| egui::Event::Key { key: *k, physical_key: None, pressed: true, repeat: false, modifiers: *m })
            .collect();
        frame(&ctx, events, &mut text, &mut sent);
        (sent, text, query)
    }

    #[test]
    fn spots_the_name_being_typed() {
        assert_eq!(mention_at("hi @Bo", 6), Some((3, "bo".into())));
        assert_eq!(mention_at("@", 1), Some((0, String::new())));
        assert_eq!(mention_at("hi @bob there", 13), None, "past the name");
        assert_eq!(mention_at("mail a@b.c", 10), None, "not an e-mail address");
        assert_eq!(mention_at("hi", 2), None);
    }

    /// Enter with the list open puts the name in instead of sending.
    #[test]
    fn enter_picks_a_name() {
        // the cursor sits at the end once the box is focused
        let (sent, text, _) = press_with("hi @bo", &[(Key::ArrowDown, egui::Modifiers::NONE), (Key::Enter, egui::Modifiers::NONE)], false, &["@bob", "@boris"]);
        assert!(!sent);
        assert_eq!(text, "hi @boris ");
        let (_, _, query) = press_with("hi @bo", &[], false, &[]);
        assert_eq!(query.as_deref(), Some("@bo"), "asks who matches");
    }

    #[test]
    fn formatting_keys() {
        let (_, text, _) = press_with("hi", &[(Key::B, egui::Modifiers::COMMAND)], false, &[]);
        assert_eq!(text, "hi****", "at the cursor, with nothing selected");
        let (_, text, _) = press_with("hi", &[(Key::B, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT)], false, &[]);
        assert_eq!(text, "hi", "only the exact keys");
    }

    /// Every shortcut belongs to one command only.
    #[test]
    fn shortcuts_do_not_clash() {
        let ctx = egui::Context::default();
        let all = [
            Cmd::FindChannels, Cmd::Search, Cmd::Mentions, Cmd::Shortcuts, Cmd::ChannelAbove, Cmd::ChannelBelow, Cmd::UnreadAbove, Cmd::UnreadBelow, Cmd::MessageBox,
            Cmd::JoinCall, Cmd::Mute, Cmd::Settings, Cmd::Exit, Cmd::Undo, Cmd::Redo, Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::SelectAll, Cmd::Reload, Cmd::ClearCacheAndReload,
            Cmd::Fullscreen, Cmd::ActualSize, Cmd::ZoomIn, Cmd::ZoomOut, Cmd::Back, Cmd::Forward, Cmd::ShowServers, Cmd::NextTab, Cmd::PreviousTab,
        ];
        let mut keys: Vec<String> = all.iter().map(|c| ctx.format_shortcut(&shortcut(*c).unwrap())).collect();
        keys.extend(FORMAT_KEYS.iter().map(|(m, k, ..)| ctx.format_shortcut(&egui::KeyboardShortcut::new(*m, *k))));
        let n = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), n);
    }

    /// Enter completes a half-typed slash command, and runs one typed in full.
    #[test]
    fn slash_commands_complete_then_run() {
        assert_eq!(completing("/call st", 8), Some((0, "/call st".into())));
        assert_eq!(completing("/msg @bo", 8), Some((5, "@bo".into())), "a name inside a command");
        assert_eq!(completing("and/or", 6), None);
        let enter = [(Key::Enter, egui::Modifiers::NONE)];
        let (sent, text, _) = press_with("/aw", &enter, false, &["/away"]);
        assert!(!sent);
        assert_eq!(text, "/away ");
        let (sent, text, _) = press_with("/away", &enter, false, &["/away"]);
        assert!(sent, "typed in full");
        assert_eq!(text, "/away");
    }

    #[test]
    fn enter_sends_and_shift_enter_adds_a_line() {
        let (sent, text) = press("hello", &[(Key::Enter, egui::Modifiers::NONE)], false);
        assert!(sent, "Enter sends");
        assert_eq!(text, "hello", "and adds no new line");
        let (sent, text) = press("hello", &[(Key::Enter, egui::Modifiers::SHIFT)], false);
        assert!(!sent, "Shift+Enter does not send");
        assert!(text.contains('\n'), "Shift+Enter adds a line: {text:?}");
    }

    #[test]
    fn ctrl_enter_mode() {
        let (sent, text) = press("```code", &[(Key::Enter, egui::Modifiers::NONE)], true);
        assert!(!sent && text.contains('\n'), "Enter adds a line in a code block");
        let (sent, _) = press("```code", &[(Key::Enter, egui::Modifiers::COMMAND)], true);
        assert!(sent, "Ctrl+Enter sends");
    }
}

/// "Keyboard Shortcuts" (Ctrl+/): what each key does, from the same table the keys run from.
/// Returns false once closed.
fn shortcuts_dialog(ctx: &egui::Context) -> bool {
    let key = |c: Cmd| {
        let names = [("Comma", ","), ("Equals", "="), ("Minus", "-"), ("Slash", "/"), ("OpenBracket", "["), ("CloseBracket", "]")];
        names.iter().fold(ctx.format_shortcut(&shortcut(c).expect("listed ones have keys")), |t, (name, sign)| t.replace(name, sign))
    };
    let cmds = |list: &[(&str, Cmd)]| list.iter().map(|(l, c)| (l.to_string(), key(*c))).collect::<Vec<_>>();
    let text = |list: &[(&str, &str)]| list.iter().map(|(l, k)| (l.to_string(), k.to_string())).collect::<Vec<_>>();
    let mut messages = text(&[
        ("Edit your last message (empty box)", "Up"),
        ("Reply to the last message (empty box)", "Shift+Up"),
        ("New line", "Shift+Enter"),
        ("Mention someone", "@name, Tab"),
        ("Slash command", "/command, Tab"),
    ]);
    messages.extend(FORMAT_KEYS.iter().map(|(m, k, name, ..)| (name.to_string(), ctx.format_shortcut(&egui::KeyboardShortcut::new(*m, *k)))));
    let left = [
        ("Navigation", cmds(&[
            ("Previous channel", Cmd::ChannelAbove), ("Next channel", Cmd::ChannelBelow), ("Previous unread channel", Cmd::UnreadAbove), ("Next unread channel", Cmd::UnreadBelow),
            ("Find a channel or person", Cmd::FindChannels), ("Recent mentions", Cmd::Mentions), ("Go to the message box", Cmd::MessageBox),
            ("Back in history", Cmd::Back), ("Forward in history", Cmd::Forward), ("Settings", Cmd::Settings), ("Join call in this channel", Cmd::JoinCall), ("Mute or unmute in a call", Cmd::Mute),
        ])),
        ("Search", cmds(&[("Search in this channel", Cmd::Search)])),
    ];
    let right = [
        ("Messages", messages),
        ("App", cmds(&[
            ("Zoom in", Cmd::ZoomIn), ("Zoom out", Cmd::ZoomOut), ("Actual size", Cmd::ActualSize), ("Full screen", Cmd::Fullscreen),
            ("Reload", Cmd::Reload), ("Show servers", Cmd::ShowServers), ("Keyboard shortcuts", Cmd::Shortcuts),
        ])),
    ];
    let mut close = false;
    let modal = egui::Modal::new(Id::unique("shortcuts")).show(ctx, |ui| {
        let screen = ctx.content_rect();
        let width = (screen.width() - 60.0).min(820.0);
        ui.set_width(width);
        // a dialog is at most 400 high unless told otherwise
        ui.set_max_height(screen.height() - 80.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Keyboard Shortcuts").size(20.0).family(crate::markdown::bold()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.add(egui::Button::new(RichText::new("✕").size(16.0)).frame(false)).on_hover_text("Close").clicked();
            });
        });
        ui.separator();
        let column = |ui: &mut egui::Ui, groups: &[(&str, Vec<(String, String)>)]| {
            for (title, rows) in groups {
                ui.add_space(6.0);
                ui.label(RichText::new(*title).strong().family(crate::markdown::bold()).size(15.0));
                for (label, keys) in rows {
                    egui::Sides::new().height(24.0).shrink_left().truncate().show(ui, |ui| ui.label(label), |ui| {
                        egui::Frame::new().fill(faded(th().center_text, 0.08)).corner_radius(4).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| ui.label(RichText::new(keys).size(13.0)));
                    });
                }
            }
        };
        egui::ScrollArea::vertical().max_height(screen.height() - 140.0).show(ui, |ui| {
            if width < 640.0 {
                column(ui, &left);
                column(ui, &right);
            } else {
                ui.columns(2, |c| {
                    column(&mut c[0], &left);
                    column(&mut c[1], &right);
                });
            }
        });
    });
    !close && !modal.should_close()
}

/// "Find Channels" (Ctrl+K): type part of a channel's or person's name; arrows choose, Enter
/// opens, Escape closes.
fn finder(ctx: &egui::Context, s: &mut Session, download_dir: &str) {
    let Some((mut typed, mut pick)) = s.finder.clone() else { return };
    let found = s.find(&typed);
    let n = found.len().max(1);
    pick = pick.min(n - 1);
    let mut open = ctx.input_mut(|i| {
        if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
            pick = (pick + 1) % n;
        }
        if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
            pick = (pick + n - 1) % n;
        }
        i.consume_key(egui::Modifiers::NONE, Key::Enter).then_some(pick)
    });
    let mut actions = vec![];
    let mut changed = false;
    let modal = egui::Modal::new(Id::unique("find_channels")).show(ctx, |ui| {
        ui.set_width((ctx.content_rect().width() - 60.0).min(560.0));
        ui.label(RichText::new("Find Channels").size(20.0).family(crate::markdown::bold()));
        ui.label(RichText::new("Type to find a channel or person. Use the arrows to browse, Enter to select, Esc to dismiss.").weak());
        ui.add_space(6.0);
        let r = ui.add(egui::TextEdit::singleline(&mut typed).hint_text("Find channel").margin(Margin::symmetric(10, 8)).desired_width(f32::INFINITY));
        r.request_focus();
        changed = r.changed();
        ui.add_space(6.0);
        if found.is_empty() {
            ui.label(RichText::new("Nothing found.").weak());
        }
        for (i, f) in found.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), egui::Sense::click());
            if resp.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                pick = i;
            }
            if i == pick {
                ui.painter().rect_filled(r, 4, faded(th().button_bg, 0.16));
            }
            let icon = egui::Rect::from_center_size(r.left_center() + Vec2::new(20.0, 0.0), Vec2::splat(24.0));
            match &f.person {
                Some(u) => paint_avatar(ui, s, u, icon, &mut actions),
                None => paint_channel_icon(ui.painter(), icon.center(), f.private, faded(th().center_text, 0.64)),
            }
            let mut line = ui.new_child(egui::UiBuilder::new().max_rect(r.with_min_x(r.min.x + 42.0).with_max_x(r.max.x - 8.0)).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let title = RichText::new(&f.title).color(th().center_text);
            line.add(egui::Label::new(if f.unread { title.strong().family(crate::markdown::bold()) } else { title }).truncate().selectable(false));
            if !f.about.is_empty() {
                line.add(egui::Label::new(RichText::new(&f.about).weak()).truncate().selectable(false));
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                open = Some(i);
            }
        }
    });
    if changed {
        pick = 0;
        if !typed.trim().is_empty() {
            s.ask_people(typed.trim().trim_start_matches(['@', '~']));
        }
    }
    let target = open.and_then(|i| found.get(i));
    s.finder = (target.is_none() && !modal.should_close()).then_some((typed, pick));
    if let Some(f) = target {
        match (&f.channel, &f.person) {
            (Some(c), _) => s.go_to_channel(c),
            (None, Some(u)) => s.open_dm(u),
            _ => {}
        }
        // ready to write there
        ctx.memory_mut(|m| m.request_focus(Id::unique("main_box")));
    }
    apply_actions(s, actions, download_dir);
}

/// The picture viewer: the picture large over a dark backdrop, its name, Download / Open in
/// Browser and Close. Esc or a click beside the picture closes it.
fn lightbox(ctx: &egui::Context, s: &mut Session, download_dir: &str) {
    use crate::session::Pic;
    let Some(lb) = s.lightbox.clone() else { return };
    let full = format!("full:{}", lb.key);
    if !s.images.contains_key(&full) {
        s.load_image(&full);
    }
    // the sharp copy once it is there, the message-size one meanwhile
    let tex = match (s.images.get(&full), s.images.get(&lb.key)) {
        (Some(Pic::Ready(t)), _) | (_, Some(Pic::Ready(t))) => Some(t.clone()),
        _ => None,
    };
    let loading = matches!(s.images.get(&full), Some(Pic::Loading));
    let screen = ctx.content_rect();
    let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
    egui::Area::new(Id::unique("lightbox")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let backdrop = ui.allocate_rect(screen, egui::Sense::click());
        ui.painter().rect_filled(screen, 0, Color32::from_black_alpha(220));
        let bar = egui::Rect::from_min_size(screen.min, Vec2::new(screen.width(), 56.0));
        let area = egui::Rect::from_min_max(egui::pos2(screen.min.x + 40.0, bar.max.y), screen.max - Vec2::new(40.0, 40.0));
        let mut on_picture = false;
        match &tex {
            Some(t) => {
                let size = t.resolution_vec2();
                let scale = (area.width() / size.x).min(area.height() / size.y).min(2.0);
                let rect = egui::Rect::from_center_size(area.center(), size * scale);
                egui::Image::new(egui::load::SizedTexture::new(t.id(), rect.size())).paint_at(ui, rect);
                on_picture = ui.ctx().pointer_latest_pos().is_some_and(|p| rect.contains(p));
            }
            None => {
                let failed = matches!(s.images.get(&full), Some(Pic::Failed));
                let note = if failed { "Couldn't load this picture." } else { "Loading…" };
                ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, note, egui::FontId::proportional(18.0), Color32::WHITE);
            }
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(20.0, 10.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new(&lb.name).color(Color32::WHITE).family(crate::markdown::bold()).size(16.0));
                if loading {
                    ui.spinner();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let white = |t: &str| RichText::new(t).color(Color32::WHITE);
                    if ui.add(egui::Button::new(white("✕").size(18.0)).frame(false)).on_hover_text("Close (Esc)").clicked() {
                        close = true;
                    }
                    match &lb.file_id {
                        Some(id) => {
                            if ui.add(egui::Button::new(white("Download")).fill(Color32::from_white_alpha(30))).clicked() {
                                s.download(id, &lb.name, download_dir);
                            }
                        }
                        None => {
                            let url = lb.key.trim_start_matches("url:").to_string();
                            if ui.add(egui::Button::new(white("Open in Browser")).fill(Color32::from_white_alpha(30))).clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(&url));
                            }
                            if ui.add(egui::Button::new(white("Copy Link")).fill(Color32::from_white_alpha(30))).clicked() {
                                ui.ctx().copy_text(url);
                            }
                        }
                    }
                });
            });
        });
        let on_bar = ui.ctx().pointer_latest_pos().is_some_and(|p| bar.contains(p));
        if backdrop.clicked() && !on_picture && !on_bar {
            close = true;
        }
    });
    if close {
        s.lightbox = None;
    }
}
