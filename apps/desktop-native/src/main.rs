#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod comparison_csv_ui;
mod connection_diagnostics_ui;
mod display_preference_ui;
mod dry_run_plan_ui;
#[cfg(all(test, not(feature = "tray"), target_os = "linux"))]
mod gallery_capture;
mod guided_capture_ui;
mod helper_ui;
mod latency_journal_ui;
mod local_setup_ui;
mod observation_chart_ui;
mod ping_ui;
mod relay_ui;
mod support_snapshot_ui;
mod tunnel_ui;
use eframe::egui::{self, Color32, RichText, ViewportCommand};
use routerune_desktop_native::{helper_review::HelperReview, Action, Plan};
use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

#[cfg(test)]
use std::path::PathBuf;

const MINT: Color32 = Color32::from_rgb(84, 246, 195);
const NAVY: Color32 = Color32::from_rgb(12, 20, 32);
const CARD: Color32 = Color32::from_rgb(20, 31, 46);
const PAPER: Color32 = Color32::from_rgb(235, 243, 251);
const ACCENT_LOW: Color32 = Color32::from_rgb(9, 43, 33);
const WARN: Color32 = Color32::from_rgb(250, 198, 113);
const MUTED: Color32 = Color32::from_rgb(158, 176, 197);
const SVG: &str = include_str!("../assets/logo.svg");
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tab {
    Connect,
    Updates,
    Contact,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
enum ConnectWorkspace {
    #[default]
    Connection,
    Compare,
    RelayPlan,
}
#[cfg_attr(not(feature = "tray"), allow(dead_code))]
enum Event {
    Plan {
        generation: u64,
        result: Result<Plan, String>,
    },
    Release {
        generation: u64,
        result: Result<(), String>,
    },
    Open,
    Quit,
    TrayReady(bool),
}

fn logo_rgba() -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_str(SVG, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(128, 128)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    // tiny-skia stores premultiplied RGBA; egui and tray expect straight RGBA.
    let mut bytes = pixmap.take();
    for p in bytes.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some(bytes)
}
const MAX_DRY_RUN_AGE: Duration = Duration::from_secs(300);

#[derive(Clone)]
struct PreviewRequest {
    generation: u64,
    action: Action,
    id: String,
    config: String,
    helper: HelperReview,
    invalidated: bool,
}
struct CompletedPreview {
    request: PreviewRequest,
    plan: Plan,
    observed_at: Instant,
}
struct PendingRelease {
    generation: u64,
    email: String,
}
struct App {
    tab: Tab,
    workspace: ConnectWorkspace,
    relay_id: String,
    relay_ui: relay_ui::RelayUi,
    tunnel_ui: tunnel_ui::TunnelUi,
    ping_ui: ping_ui::PingUi,
    support_ui: support_snapshot_ui::SupportUi,
    display_preference: display_preference_ui::DisplayPreferenceUi,
    confirm_discard_on_quit: bool,
    config: String,
    helper_ui: helper_ui::HelperUi,
    release_origin: Option<String>,
    email: String,
    consent: bool,
    result: Option<CompletedPreview>,
    pending_preview: Option<PreviewRequest>,
    preview_generation: u64,
    notice: String,
    release_notice: String,
    pending_release: Option<PendingRelease>,
    release_generation: u64,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    tray_ready: bool,
    tray_verified: bool,
    logo: Option<egui::TextureHandle>,
    #[cfg(all(feature = "tray", target_os = "windows"))]
    _tray: Option<tray_icon::TrayIcon>,
}
fn notify(ctx: &egui::Context, tx: &Sender<Event>, event: Event) {
    let _ = tx.send(event);
    ctx.request_repaint();
}
impl App {
    fn new(ctx: &egui::Context) -> Self {
        #[cfg(test)]
        let store = None;
        #[cfg(not(test))]
        let store = routerune_desktop_native::display_preference::DisplayStore::local().ok();
        Self::new_with_display_preference(
            ctx,
            display_preference_ui::DisplayPreferenceUi::new(store),
        )
    }
    fn new_with_display_preference(
        ctx: &egui::Context,
        display_preference: display_preference_ui::DisplayPreferenceUi,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = NAVY;
        visuals.window_fill = NAVY;
        visuals.selection.bg_fill = Color32::from_rgb(29, 83, 78);
        visuals.hyperlink_color = MINT;
        visuals.override_text_color = Some(PAPER);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(25, 39, 55);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(34, 52, 70);
        visuals.widgets.active.bg_fill = Color32::from_rgb(36, 78, 70);
        visuals.widgets.noninteractive.bg_fill = CARD;
        ctx.set_visuals(visuals);
        // Bound keyboard zoom to the same session-only readable presets.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        ctx.set_zoom_factor(display_preference.initial_scale());
        ctx.style_mut(|style| {
            style.animation_time = 0.0;
            style.spacing.item_spacing = egui::vec2(8.0, 9.0);
            style.spacing.button_padding = egui::vec2(10.0, 6.0);
            style.spacing.interact_size.y = 28.0;
        });
        let logo = logo_rgba().map(|rgba| {
            ctx.load_texture(
                "routerune-logo",
                egui::ColorImage::from_rgba_unmultiplied([128, 128], &rgba),
                egui::TextureOptions::LINEAR,
            )
        });
        #[cfg(all(feature = "tray", target_os = "linux"))]
        {
            let sender = tx.clone();
            let egui = ctx.clone();
            thread::spawn(move || {
                if gtk::init().is_err() {
                    notify(&egui, &sender, Event::TrayReady(false));
                    return;
                }
                match make_tray(egui.clone(), sender.clone()) {
                    Ok(_tray) => {
                        notify(&egui, &sender, Event::TrayReady(true));
                        gtk::main();
                    }
                    Err(_) => notify(&egui, &sender, Event::TrayReady(false)),
                }
            });
        }
        #[cfg(all(feature = "tray", target_os = "windows"))]
        let tray = make_tray(ctx.clone(), tx.clone()).ok();
        #[cfg(all(feature = "tray", target_os = "windows"))]
        let tray_ready = tray.is_some();
        #[cfg(not(all(feature = "tray", target_os = "windows")))]
        let tray_ready = false;
        Self {
            tab: Tab::Connect,
            workspace: ConnectWorkspace::Connection,
            relay_id: String::new(),
            relay_ui: relay_ui::RelayUi::default(),
            tunnel_ui: tunnel_ui::TunnelUi::default(),
            ping_ui: ping_ui::PingUi::default(),
            support_ui: support_snapshot_ui::SupportUi::default(),
            display_preference,
            confirm_discard_on_quit: false,
            config: String::new(),
            helper_ui: helper_ui::HelperUi::new(std::env::var_os("ROUTERUNE_HELPER")),
            release_origin: std::env::var("ROUTERUNE_RELEASE_URL").ok(),
            email: String::new(),
            consent: false,
            result: None,
            pending_preview: None,
            preview_generation: 0,
            notice: String::new(),
            release_notice: String::new(),
            pending_release: None,
            release_generation: 0,
            tx,
            rx,
            tray_ready,
            tray_verified: false,
            logo,
            #[cfg(all(feature = "tray", target_os = "windows"))]
            _tray: tray,
        }
    }
    fn preview_busy(&self) -> bool {
        self.pending_preview.is_some()
    }
    fn preview_allowed(&self, action: Action) -> bool {
        cfg!(target_os = "linux")
            && self.helper_ui.reviewed().is_some()
            && self
                .relay_ui
                .plan_readiness(&self.relay_id, &self.config)
                .allows_preview(action)
    }
    fn preview_selection_matches(&self, request: &PreviewRequest) -> bool {
        !request.invalidated
            && self.relay_id == request.id
            && self.config == request.config
            && self.helper_ui.reviewed() == Some(&request.helper)
            && self.preview_allowed(request.action)
    }
    fn invalidate_preview(&mut self) {
        self.result = None;
        if let Some(request) = &mut self.pending_preview {
            // Keep the actual worker marked busy until its identified callback
            // completes; invalidation never starts another helper.
            request.invalidated = true;
            self.notice = "Waiting for invalidated dry-run request to finish.".into();
        } else {
            self.notice.clear();
        }
    }
    fn begin_preview(&mut self, action: Action) -> Option<PreviewRequest> {
        if self.preview_busy() || !self.preview_allowed(action) {
            return None;
        }
        let helper = self.helper_ui.reviewed()?.clone();
        if helper.recheck().is_err() {
            self.helper_ui.invalidate_changed();
            self.invalidate_preview();
            self.notice = "Reviewed helper changed. Review again before previewing.".into();
            return None;
        }
        let generation = self.preview_generation.checked_add(1)?;
        self.preview_generation = generation;
        let request = PreviewRequest {
            generation,
            action,
            id: self.relay_id.clone(),
            config: self.config.clone(),
            helper,
            invalidated: false,
        };
        self.pending_preview = Some(request.clone());
        self.notice = "Checking dry-run plan…".into();
        self.result = None;
        Some(request)
    }
    fn run_preview(&mut self, ctx: &egui::Context, action: Action) {
        let Some(request) = self.begin_preview(action) else {
            return;
        };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            // The user explicitly requested this dry-run. Recheck the exact
            // reviewed executable immediately before invoking the resolved path.
            let result = request
                .helper
                .recheck()
                .map_err(|error| error.message().to_owned())
                .and_then(|_| {
                    routerune_desktop_native::preview(
                        request.helper.resolved_path(),
                        request.action,
                        &request.id,
                        Some(std::path::Path::new(&request.config)),
                    )
                });
            notify(
                &ctx,
                &tx,
                Event::Plan {
                    generation: request.generation,
                    result,
                },
            );
        });
    }
    fn finish_preview(&mut self, generation: u64, result: Result<Plan, String>, now: Instant) {
        if self
            .pending_preview
            .as_ref()
            .is_none_or(|r| r.generation != generation)
        {
            // Never release or overwrite a different in-flight request.
            return;
        }
        let request = self
            .pending_preview
            .take()
            .expect("matched pending request");
        self.result = None;
        if !self.preview_selection_matches(&request) {
            self.notice =
                "Previous dry-run result discarded because its selection changed. Preview again."
                    .into();
            return;
        }
        if request.helper.recheck().is_err() {
            self.helper_ui.invalidate_changed();
            self.notice =
                "Previous dry-run result discarded because the helper changed. Review again."
                    .into();
            return;
        }
        match result {
            Ok(plan) if plan.matches_selection(request.action, &request.id) => {
                self.notice = "Dry-run only. No changes applied.".into();
                self.result = Some(CompletedPreview {
                    request,
                    plan,
                    observed_at: now,
                });
            }
            Ok(_) => {
                self.notice =
                    "Helper result did not match the requested action and identity. Preview again."
                        .into()
            }
            Err(error) => self.notice = error,
        }
    }
    fn refresh_preview_lifetime(&mut self, now: Instant) {
        let Some(completed) = &self.result else {
            return;
        };
        if !self.preview_selection_matches(&completed.request) {
            self.result = None;
            self.notice =
                "Previous dry-run preview discarded because its selection changed. Preview again."
                    .into();
        } else if now
            .checked_duration_since(completed.observed_at)
            .is_none_or(|age| age > MAX_DRY_RUN_AGE)
        {
            self.result = None;
            self.notice =
                "Dry-run preview expired. Preview again if needed; no changes applied.".into();
        }
    }
    fn copy_preview_at(&mut self, ctx: &egui::Context, now: Instant) {
        // The copy action must not inherit a frame's now-stale result.
        self.refresh_preview_lifetime(now);
        if self
            .result
            .as_ref()
            .is_some_and(|p| p.request.helper.recheck().is_err())
        {
            self.helper_ui.invalidate_changed();
            self.invalidate_preview();
            self.notice =
                "Historical dry-run discarded because the helper changed. Review again.".into();
            return;
        }
        if let Some(p) = &self.result {
            if let Ok(json) = p.plan.redacted_json() {
                ctx.copy_text(json);
            }
        }
    }
    fn return_to_connection(&mut self) {
        self.tab = Tab::Connect;
        self.workspace = ConnectWorkspace::Connection;
        self.tunnel_ui.request_recovery_jump();
    }
    fn connect(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        match self.workspace {
            ConnectWorkspace::Connection => self.tunnel_ui.render(ui, ctx),
            ConnectWorkspace::Compare => self.ping_ui.render(ui),
            ConnectWorkspace::RelayPlan => self.preview_route(ui, ctx),
        }
    }
    fn workspace_navigation(&mut self, ui: &mut egui::Ui) {
        let shortcut = ui.ctx().input_mut(|input| {
            if input.consume_key(egui::Modifiers::ALT, egui::Key::Num1) {
                Some(ConnectWorkspace::Connection)
            } else if input.consume_key(egui::Modifiers::ALT, egui::Key::Num2) {
                Some(ConnectWorkspace::Compare)
            } else if input.consume_key(egui::Modifiers::ALT, egui::Key::Num3) {
                Some(ConnectWorkspace::RelayPlan)
            } else {
                None
            }
        });
        if let Some(workspace) = shortcut {
            if workspace == ConnectWorkspace::Connection {
                self.return_to_connection();
            } else {
                self.workspace = workspace;
            }
        }
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(8)
            .inner_margin(4)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (workspace, label, hint) in [
                        (
                            ConnectWorkspace::Connection,
                            "Connection",
                            "Personal profile and recovery · Alt+1",
                        ),
                        (
                            ConnectWorkspace::Compare,
                            "Compare",
                            "Manual latency comparison and local journal · Alt+2",
                        ),
                        (
                            ConnectWorkspace::RelayPlan,
                            "Relay plan",
                            "Optional offline route planning only · Alt+3",
                        ),
                    ] {
                        let response = ui
                            .selectable_value(&mut self.workspace, workspace, label)
                            .on_hover_text(hint);
                        if response.clicked() && workspace == ConnectWorkspace::Connection {
                            self.return_to_connection();
                        }
                    }
                    if self.workspace == ConnectWorkspace::Compare {
                        self.ping_ui.navigation_menu(ui);
                    }
                });
            });
    }
    fn preview_route(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.group(|ui| {
            ui.label(
                RichText::new("GAME ROUTE PREVIEW")
                    .color(MINT)
                    .strong()
                    .size(14.0),
            );
            ui.label("Game-specific route application is not enabled.");
            ui.label(
                RichText::new("This planning section cannot change routes.")
                    .small()
                    .color(MUTED),
            );
        });
        let preview_busy = self.preview_busy();
        if cfg!(target_os = "linux") && self.helper_ui.render(ui, preview_busy) {
            self.invalidate_preview();
        }
        if self.relay_ui.render(
            ui,
            &mut self.relay_id,
            &mut self.config,
            preview_busy,
            self.tunnel_ui.authorization_changes_locked(),
        ) {
            self.invalidate_preview();
        }
        let now = Instant::now();
        self.refresh_preview_lifetime(now);
        if !cfg!(target_os = "linux") {
            ui.label(RichText::new("Game-specific route planning is unavailable on Windows. Personal WireGuard connection is separate.").color(MUTED));
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.preview_allowed(Action::Connect) && !self.preview_busy(),
                    egui::Button::new("Preview connect"),
                )
                .clicked()
            {
                self.run_preview(ctx, Action::Connect)
            }
            if ui
                .add_enabled(
                    self.preview_allowed(Action::Disconnect) && !self.preview_busy(),
                    egui::Button::new("Preview disconnect"),
                )
                .clicked()
            {
                self.run_preview(ctx, Action::Disconnect)
            }
        });
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).small().color(MUTED));
        }
        if let Some(p) = &self.result {
            let age = now.saturating_duration_since(p.observed_at).as_secs();
            ui.label(
                RichText::new(format!(
                    "Historical dry-run preview · {age}s ago · expires after 5 min"
                ))
                .small()
                .color(MUTED),
            );
            ui.label(RichText::new("File changes outside RouteRune are not monitored. Preview again after any configuration change.").small().color(MUTED));
            let copy = dry_run_plan_ui::render(ui, &p.plan);
            if copy {
                self.copy_preview_at(ctx, Instant::now());
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
    fn begin_release(&mut self) -> Option<(u64, String, String)> {
        if self.pending_release.is_some()
            || !self.consent
            || !routerune_desktop_native::valid_email(&self.email)
        {
            return None;
        }
        let origin = self.release_origin.clone()?;
        routerune_desktop_native::subscription_url(&origin).ok()?;
        let generation = self.release_generation.checked_add(1)?;
        self.release_generation = generation;
        let email = self.email.clone();
        self.pending_release = Some(PendingRelease {
            generation,
            email: email.clone(),
        });
        self.release_notice = "Sending the reviewed opt-in request…".into();
        Some((generation, origin, email))
    }

    fn finish_release(&mut self, generation: u64, result: Result<(), String>) {
        if !self
            .pending_release
            .as_ref()
            .is_some_and(|pending| pending.generation == generation)
        {
            return;
        }
        let pending = self
            .pending_release
            .take()
            .expect("matching pending generation");
        match result {
            Ok(()) => {
                // A response may only consume the exact submitted review.
                // Never clear a different draft or imply confirmed enrollment.
                if self.email == pending.email && self.consent {
                    self.email.clear();
                    self.consent = false;
                    self.release_notice =
                        "Request accepted. Check your email; not subscribed until confirmed."
                            .into();
                } else {
                    self.release_notice =
                        "Previous request accepted; current draft unchanged. Not subscribed until confirmed.".into();
                }
            }
            Err(_) => {
                self.release_notice =
                    "No request acceptance or enrollment confirmed. Review and retry if desired."
                        .into();
            }
        }
    }

    fn updates(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(
            RichText::new("Optional release updates")
                .strong()
                .size(17.0),
        );
        ui.label("RouteRune is free to connect. No email or account is required.");
        ui.label("Receive release notices by email. You must confirm the link sent to you; unsubscribe anytime.");
        ui.label("Email");
        let pending = self.pending_release.is_some();
        let edit = ui.add_enabled(
            !pending,
            egui::TextEdit::singleline(&mut self.email).hint_text("you@example.org"),
        );
        let consent = ui.add_enabled(
            !pending,
            egui::Checkbox::new(&mut self.consent, "I consent to optional release emails."),
        );
        if !pending && (edit.changed() || consent.changed()) {
            self.release_notice.clear();
        }
        let configured = self
            .release_origin
            .as_deref()
            .is_some_and(|origin| routerune_desktop_native::subscription_url(origin).is_ok());
        if configured {
            ui.label(
                RichText::new(
                    "Release service configured. Sending requires your explicit consent.",
                )
                .small()
                .color(MUTED),
            );
        } else {
            ui.label(
                RichText::new("Release service is not configured. No request will be sent.")
                    .small()
                    .color(MUTED),
            );
        }
        let enabled = configured
            && self.consent
            && routerune_desktop_native::valid_email(&self.email)
            && !pending;
        if ui
            .add_enabled(enabled, egui::Button::new("Request confirmation"))
            .clicked()
        {
            if let Some((generation, origin, email)) = self.begin_release() {
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                thread::spawn(move || {
                    let result = routerune_desktop_native::subscribe(&origin, &email, true);
                    notify(&ctx, &tx, Event::Release { generation, result });
                });
            }
        }
        if pending {
            ui.label(
                RichText::new("Email and consent stay locked until this request finishes.")
                    .small()
                    .color(MUTED),
            );
        }
        if !self.release_notice.is_empty() {
            ui.label(RichText::new(&self.release_notice).small().color(MUTED));
        }
    }
    fn contact(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Contact RouteRune").strong().size(17.0));
        ui.label("Open-source software • Apache-2.0");
        let identity = routerune_desktop_native::build_identity::BuildIdentity::current();
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(8)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.label(RichText::new("BUILD DETAILS").small().strong().color(MINT));
                ui.label(
                    RichText::new(format!(
                        "Version {} · {} build",
                        identity.version, identity.build_mode
                    ))
                    .strong(),
                );
                ui.label(format!("{} · {}", identity.platform, identity.architecture));
                ui.label(
                    RichText::new(identity.revision_label())
                        .small()
                        .color(MUTED),
                );
                if ui.button("Copy build details").clicked() {
                    if let Ok(report) = identity.json() {
                        ui.ctx().copy_text(report);
                    }
                }
                ui.label(
                    RichText::new(
                        "Compile-time identity only; not a signature or connection verification.",
                    )
                    .small()
                    .color(MUTED),
                );
            });
        self.support_ui.render(ui, &self.tunnel_ui, &self.relay_ui);
        ui.label(RichText::new("About the maintainer").strong());
        ui.label("Sid-Ali Kharef — Founder, Project Lead & Core Maintainer");
        ui.hyperlink_to("Portfolio", "https://sidalikharef.cc");
        ui.hyperlink_to("GitHub profile", "https://github.com/sidalikharef");
        ui.hyperlink_to(
            "LinkedIn",
            "https://www.linkedin.com/in/sid-ali-kharef-b5195419b/",
        );
        ui.hyperlink_to("Email maintainer", "mailto:sidalikharef@gmail.com");
        ui.separator();
        ui.label(RichText::new("Community").strong());
        ui.hyperlink_to("RouteRune Discord", "https://discord.gg/av6QbXYv9");
        ui.label(
            RichText::new("Invite expired? Request a refreshed link on GitHub.")
                .small()
                .color(MUTED),
        );
        ui.hyperlink_to(
            "Project and community",
            "https://github.com/sidalikharef/routerune",
        );
        ui.hyperlink_to(
            "Report a bug or request a feature",
            "https://github.com/sidalikharef/routerune/issues",
        );
        ui.hyperlink_to(
            "Security reporting information",
            "https://github.com/sidalikharef/routerune/security",
        );
        ui.label(RichText::new("Never include WireGuard private keys, relay credentials or personal network details in public issues.").small().color(MUTED));
    }
}
impl App {
    // One decision point for titlebar, footer and tray. Live/uncertain
    // profile recovery takes precedence over all temporary benchmark work.
    fn close_needs_action(&mut self, ctx: &egui::Context) -> bool {
        if self.tunnel_ui.blocks_quit() {
            self.confirm_discard_on_quit = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.return_to_connection();
            self.tunnel_ui.quit_notice();
            true
        } else if self.ping_ui.has_unsaved_work() {
            self.confirm_discard_on_quit = true;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            true
        } else {
            self.confirm_discard_on_quit = false;
            false
        }
    }
    fn handle_blocked_close(&mut self, ctx: &egui::Context, close_requested: bool) {
        if close_requested && self.close_needs_action(ctx) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
    }
    fn request_quit(&mut self, ctx: &egui::Context) {
        if !self.close_needs_action(ctx) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
    fn render_quit_confirmation(&mut self, ctx: &egui::Context) {
        if !self.confirm_discard_on_quit {
            return;
        }
        // A pending profile operation can complete while the modal is open.
        // Never let the dialog obscure recovery or grant a reusable close bypass.
        if self.tunnel_ui.blocks_quit() {
            self.close_needs_action(ctx);
            ctx.request_repaint();
            return;
        }
        let response = egui::Modal::new(egui::Id::new("discard-temporary-work-on-quit"))
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 40.0).clamp(120.0, 280.0));
                ui.label(RichText::new("Unsaved comparison work").strong().size(17.0).color(WARN));
                ui.label("Temporary readings or pasted drafts will be lost when you quit. Saved journal comparisons are not deleted.");
                ui.label(RichText::new("Keep working to review or save your summary. Raw readings are memory-only.").small().color(MUTED));
                let keep = ui.button("Keep working").clicked();
                let discard = ui.button("Discard drafts and quit").clicked();
                (keep, discard)
            });
        if response.inner.0 || response.should_close() {
            self.confirm_discard_on_quit = false;
        } else if response.inner.1 {
            if self.tunnel_ui.blocks_quit() {
                self.close_needs_action(ctx);
            } else {
                self.ping_ui.discard_session_work();
                self.confirm_discard_on_quit = false;
                self.request_quit(ctx);
            }
        }
    }
    fn root_tab_shortcut(&mut self, ctx: &egui::Context) -> Option<Tab> {
        if self.confirm_discard_on_quit {
            return None;
        }
        // Require exact Ctrl + digit. egui's consume_key deliberately accepts
        // extra modifiers; AltGr/Ctrl+Shift must not navigate during entry.
        let chosen = ctx.input_mut(|input| {
            let index = input.events.iter().position(|event| {
                matches!(event, egui::Event::Key {
                    key: egui::Key::Num1 | egui::Key::Num2 | egui::Key::Num3,
                    pressed: true, repeat: false, modifiers, ..
                } if modifiers.ctrl && !modifiers.alt && !modifiers.shift && !modifiers.mac_cmd)
            })?;
            match input.events.remove(index) {
                egui::Event::Key {
                    key: egui::Key::Num1,
                    ..
                } => Some(Tab::Connect),
                egui::Event::Key {
                    key: egui::Key::Num2,
                    ..
                } => Some(Tab::Updates),
                egui::Event::Key {
                    key: egui::Key::Num3,
                    ..
                } => Some(Tab::Contact),
                _ => None,
            }
        });
        if let Some(tab) = chosen {
            if tab == Tab::Connect {
                self.return_to_connection();
            } else {
                self.tab = tab;
            }
            ctx.memory_mut(|memory| {
                if let Some(focused) = memory.focused() {
                    memory.surrender_focus(focused);
                }
            });
        }
        chosen
    }
    fn display_shortcuts(ctx: &egui::Context) {
        let current = ctx.zoom_factor();
        let next = ctx.input_mut(|input| {
            if input.consume_key(egui::Modifiers::CTRL, egui::Key::Num0) {
                Some(1.0)
            } else if input.consume_key(egui::Modifiers::CTRL, egui::Key::Plus)
                || input.consume_key(egui::Modifiers::CTRL, egui::Key::Equals)
            {
                Some(if current < 1.14 { 1.15 } else { 1.30 })
            } else if input.consume_key(egui::Modifiers::CTRL, egui::Key::Minus) {
                Some(if current > 1.16 { 1.15 } else { 1.0 })
            } else {
                None
            }
        });
        if let Some(scale) = next {
            ctx.set_zoom_factor(scale);
        }
    }

    fn display_menu(&mut self, ui: &mut egui::Ui, root_shortcut: bool) {
        let current = ui.ctx().zoom_factor();
        ui.menu_button(format!("Aa {:.0}%", current * 100.0), |ui| {
            let screen = ui.ctx().screen_rect();
            ui.set_min_width((screen.width() - 30.0).clamp(120.0, 230.0));
            let help_id = egui::Id::new("display-keyboard-help-page");
            let help = ui
                .ctx()
                .data_mut(|data| data.get_temp::<bool>(help_id).unwrap_or(false));
            let mut next_help = help;
            egui::ScrollArea::vertical()
                .id_salt(("display-menu-scroll", help))
                .max_height((screen.height() - 110.0).clamp(100.0, 310.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if help {
                        ui.label(RichText::new("Keyboard shortcuts").strong());
                        if ui.button("Back to display size").clicked() {
                            next_help = false;
                        }
                        for label in [
                            "Ctrl+1 · Connect controls",
                            "Ctrl+2 · Subscribe",
                            "Ctrl+3 · Contact us",
                            "Alt+1/2/3 · Connection / Compare / Relay plan",
                            "Alt+4/5/6/7 · Compare entry / review / history / top",
                            "Ctrl + / - / 0 · Size / reset",
                            "Tab / Shift+Tab · Move focus",
                            "Escape · Close menu",
                        ] {
                            ui.label(RichText::new(label).small());
                        }
                    } else {
                        ui.label(RichText::new("Display size · this session").strong());
                        for (scale, label) in [
                            (1.0, "100% · Standard"),
                            (1.15, "115% · Larger"),
                            (1.30, "130% · Largest"),
                        ] {
                            if ui
                                .selectable_label((current - scale).abs() < 0.01, label)
                                .clicked()
                            {
                                ui.ctx().set_zoom_factor(scale);
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui.button("Reset display size · Ctrl+0").clicked() {
                            ui.ctx().set_zoom_factor(1.0);
                            ui.close_menu();
                        }
                        self.display_preference.render(ui);
                        if ui.button("Keyboard help").clicked() {
                            next_help = true;
                        }
                    }
                    if ui.button("Close menu").clicked() {
                        next_help = false;
                        ui.close_menu();
                    }
                });
            if root_shortcut {
                next_help = false;
                ui.close_menu();
            }
            ui.ctx()
                .data_mut(|data| data.insert_temp(help_id, next_help));
        })
        .response
        .on_hover_text("Display size and keyboard shortcuts");
    }

    fn render_footer(&mut self, ctx: &egui::Context) {
        // Reserve actual wrapped footer height, rather than estimating it.
        egui::TopBottomPanel::bottom("app-footer")
            .frame(egui::Frame::new().fill(NAVY).inner_margin(egui::Margin::symmetric(12, 6)))
            .show(ctx, |ui| {
                ui.separator();
                if self.tray_ready {
                    ui.checkbox(&mut self.tray_verified, "The tray icon is visible");
                }
                ui.horizontal_wrapped(|ui| {
                    if self.tray_ready && ui.add_enabled(self.tray_verified, egui::Button::new("Hide to tray"))
                        .on_hover_text("Only use when the tray is visible. GNOME may require an indicator extension.")
                        .clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                    }
                    if ui.button("Quit").clicked() {
                        self.request_quit(ctx);
                    }
                    ui.label(RichText::new(if ui.available_width() < 145.0 { "FREE · PREVIEW" } else { "FREE · DEVELOPMENT PREVIEW" }).small().color(MUTED));
                });
            });
    }
    // Shared real render path; tests render without running OS discovery.
    fn render_main(&mut self, ctx: &egui::Context) {
        Self::display_shortcuts(ctx);
        let root_shortcut = self.root_tab_shortcut(ctx);
        self.render_footer(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(NAVY).inner_margin(14))
            .show(ctx, |ui| {
                let header_wide = ui.available_width() >= 300.0;
                ui.horizontal_wrapped(|ui| {
                    if header_wide {
                        if let Some(logo) = &self.logo {
                            ui.add(egui::Image::new((logo.id(), egui::vec2(40.0, 40.0))));
                        }
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new("RouteRune").size(22.0).color(PAPER).strong());
                        ui.label(
                            RichText::new("LOCAL-FIRST NETWORK TOOLS")
                                .size(10.0)
                                .color(MINT)
                                .strong(),
                        );
                    });
                    self.display_menu(ui, root_shortcut.is_some());
                });
                ui.scope(|ui| {
                    if !header_wide {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                        ui.spacing_mut().button_padding = egui::vec2(5.0, 3.0);
                        ui.spacing_mut().interact_size.y = 24.0;
                    } else {
                        ui.add_space(4.0);
                    }
                    ui.horizontal_wrapped(|ui| {
                        let connect = ui
                            .selectable_value(&mut self.tab, Tab::Connect, "Connect")
                            .on_hover_text("Connection controls · Ctrl+1");
                        if connect.clicked() {
                            self.return_to_connection();
                        }
                        let updates = ui
                            .selectable_value(&mut self.tab, Tab::Updates, "Subscribe")
                            .on_hover_text("Optional release updates · Ctrl+2");
                        let contact = ui
                            .selectable_value(&mut self.tab, Tab::Contact, "Contact us")
                            .on_hover_text("Contact and build details · Ctrl+3");
                        if let Some(tab) = root_shortcut {
                            match tab {
                                Tab::Connect => connect.request_focus(),
                                Tab::Updates => updates.request_focus(),
                                Tab::Contact => contact.request_focus(),
                            }
                        }
                    });
                    if self.tab == Tab::Connect {
                        self.workspace_navigation(ui);
                    }
                    if self.tunnel_ui.blocks_quit()
                        && (self.tab != Tab::Connect
                            || self.workspace != ConnectWorkspace::Connection)
                    {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(if header_wide {
                                    "Managed profile · recovery in Connection"
                                } else {
                                    "Managed profile"
                                })
                                .small()
                                .strong()
                                .color(WARN),
                            );
                            if ui.button("Connection controls").clicked() {
                                self.return_to_connection();
                            }
                        });
                    }
                });
                ui.separator();
                let height = ui.available_height().max(1.0);
                let mut content = egui::ScrollArea::vertical()
                    .id_salt((self.tab, self.workspace))
                    .auto_shrink([false, false])
                    .max_height(height);
                if self.tab == Tab::Connect && self.workspace == ConnectWorkspace::Connection {
                    if let Some(offset) = self.tunnel_ui.recovery_scroll_offset() {
                        // First layout the actual control from offset zero,
                        // then apply its measured focus position exactly once.
                        content = content.vertical_scroll_offset(offset);
                    }
                }
                content.show(ui, |ui| match self.tab {
                    Tab::Connect => self.connect(ui, ctx),
                    Tab::Updates => self.updates(ui, ctx),
                    Tab::Contact => self.contact(ui),
                });
            });
        self.render_quit_confirmation(ctx);
    }
    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Plan { generation, result } => {
                    self.finish_preview(generation, result, Instant::now());
                }
                Event::Release { generation, result } => self.finish_release(generation, result),
                Event::Open => {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Event::Quit => self.request_quit(ctx),
                Event::TrayReady(ok) => {
                    self.tray_ready = ok;
                    if !ok {
                        self.tray_verified = false;
                    }
                }
            }
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        self.tunnel_ui.tick(ctx);
        self.handle_blocked_close(ctx, ctx.input(|i| i.viewport().close_requested()));
        self.render_main(ctx);
    }
}
#[cfg(all(feature = "tray", any(target_os = "windows", target_os = "linux")))]
fn make_tray(
    ctx: egui::Context,
    tx: Sender<Event>,
) -> Result<tray_icon::TrayIcon, Box<dyn std::error::Error>> {
    use tray_icon::{
        menu::{Menu, MenuEvent, MenuItem},
        Icon, TrayIconBuilder,
    };
    let rgba = logo_rgba().ok_or("Logo could not be rendered")?;
    let icon = Icon::from_rgba(rgba, 128, 128)?;
    let menu = Menu::new();
    let status = MenuItem::with_id("status", "Open window for live status", false, None);
    let open = MenuItem::with_id("open", "Open RouteRune", true, None);
    let quit = MenuItem::with_id("quit", "Quit", true, None);
    menu.append_items(&[&status, &open, &quit])?;
    let open_id = open.id().clone();
    let quit_id = quit.id().clone();
    let evctx = ctx.clone();
    let evtx = tx.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == open_id {
            notify(&evctx, &evtx, Event::Open)
        } else if e.id == quit_id {
            notify(&evctx, &evtx, Event::Quit)
        }
    }));
    #[cfg(target_os = "windows")]
    tray_icon::TrayIconEvent::set_event_handler(Some(move |event: tray_icon::TrayIconEvent| {
        if matches!(event, tray_icon::TrayIconEvent::DoubleClick { .. }) {
            notify(&ctx, &tx, Event::Open)
        }
    }));
    Ok(TrayIconBuilder::new()
        .with_tooltip("RouteRune • Open for live status")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .build()?)
}
struct ControllerNotice {
    reason: routerune_desktop_native::instance_guard::InstanceFailure,
}

impl ControllerNotice {
    fn render(&self, ctx: &egui::Context) {
        use routerune_desktop_native::instance_guard::InstanceFailure;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(NAVY).inner_margin(18))
            .show(ctx, |ui| {
                ui.label(RichText::new("RouteRune").size(24.0).strong().color(PAPER));
                ui.label(RichText::new("LOCAL-FIRST NETWORK TOOLS").small().strong().color(MINT));
                ui.add_space(12.0);
                egui::Frame::new().fill(CARD).inner_margin(12).corner_radius(10)
                    .show(ui, |ui| {
                        match self.reason {
                            InstanceFailure::AlreadyRunning => {
                                ui.label(RichText::new("RouteRune is already open").strong().size(18.0).color(WARN));
                                ui.label(RichText::new("Use the existing RouteRune window or its visible tray icon.").color(PAPER));
                            }
                            InstanceFailure::Unavailable => {
                                ui.label(RichText::new("Controller unavailable").strong().size(18.0).color(WARN));
                                ui.label(RichText::new("Could not verify exclusive access for this local account. Close existing RouteRune windows, check local marker access and retry. Do not remove a marker while a controller may be running.").color(PAPER));
                            }
                        }
                        ui.label(RichText::new("This window cannot discover, activate or disconnect a profile. No connection controls were started.").small().color(MUTED));
                        if ui.button("Close this window").clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                    });
            });
    }
}
impl eframe::App for ControllerNotice {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render(ctx);
    }
}

fn main() -> eframe::Result<()> {
    // Exit before loading graphics, creating tray or doing local/network checks.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--build-info")) {
        use std::io::Write;
        match routerune_desktop_native::build_identity::BuildIdentity::current().json() {
            Ok(report) => {
                if writeln!(std::io::stdout().lock(), "{report}").is_err() {
                    std::process::exit(1);
                }
            }
            Err(_) => std::process::exit(1),
        }
        return Ok(());
    }
    // Exclusively acquire the local controller before constructing App,
    // tray, preference loading or any discovery/activation state.
    let controller = routerune_desktop_native::instance_guard::InstanceGuard::local();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([390.0, 560.0])
        .with_min_inner_size([340.0, 430.0])
        .with_max_inner_size([540.0, 720.0]);
    // Match the installed user-local desktop entry on Wayland.
    if cfg!(target_os = "linux") {
        viewport = viewport.with_app_id("cc.sidalikharef.RouteRune");
    }
    if let Some(rgba) = logo_rgba() {
        viewport = viewport.with_icon(egui::IconData {
            rgba,
            width: 128,
            height: 128,
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    match controller {
        Ok(guard) => {
            let result = eframe::run_native(
                "RouteRune",
                options,
                Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
            );
            // Hold until the normal controller event loop ends. No process
            // termination, takeover or marker deletion.
            drop(guard);
            result
        }
        Err(reason) => eframe::run_native(
            "RouteRune · Controller unavailable",
            options,
            Box::new(move |cc| {
                cc.egui_ctx.set_visuals(egui::Visuals::dark());
                Ok(Box::new(ControllerNotice { reason }))
            }),
        ),
    }
}

#[cfg(all(test, not(feature = "tray")))]
mod workspace_tests {
    use super::*;

    fn draw(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| app.render_main(ctx),
        )
    }
    fn text_pos(frame: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == wanted => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(items) => items.iter().find_map(|s| find(s, wanted)),
                _ => None,
            }
        }
        frame
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape, wanted))
    }
    fn click(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        frame: &egui::FullOutput,
        label: &str,
    ) -> egui::FullOutput {
        let pos = text_pos(frame, label).unwrap_or_else(|| panic!("Missing {label}"));
        assert!(
            pos.x > 0.0 && pos.x < size.x && pos.y > 0.0 && pos.y < size.y,
            "{label} outside {size:?}: {pos:?}"
        );
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = draw(
            ctx,
            app,
            size,
            vec![egui::Event::PointerMoved(pos), event(true)],
        );
        let _ = draw(ctx, app, size, vec![event(false)]);
        draw(ctx, app, size, vec![])
    }
    fn keyboard(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        key: egui::Key,
    ) -> egui::FullOutput {
        let _ = draw(
            ctx,
            app,
            size,
            vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::ALT,
            }],
        );
        draw(
            ctx,
            app,
            size,
            vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::ALT,
            }],
        )
    }
    #[test]
    fn native_ui_labels_use_supported_default_font_glyphs() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let font = egui::FontId::proportional(14.0);
            ctx.fonts(|fonts| {
                for label in [
                    "• ·",
                    "Direct, then tunnel, then direct.",
                    "Finish direct before > tunnel",
                    "Lower direct median - tunnel median:",
                    "Ctrl + / - / 0",
                ] {
                    assert!(
                        fonts.has_glyphs(&font, label),
                        "Unsupported native label: {label}"
                    );
                }
            });
        });
    }

    #[test]
    fn compact_workspaces_are_visible_and_keyboard_pointer_preserve_drafts() {
        for size in [egui::vec2(340.0, 430.0), egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            app.ping_ui.fixture_draft("local synthetic draft");
            app.tunnel_ui.fixture_ready_session();
            assert_eq!(app.tunnel_ui.fixture_readiness(), (true, true, true));
            app.relay_id = "fixture".into();
            app.config = "fictional-local.conf".into();
            let _ = draw(&ctx, &mut app, size, vec![]);
            let f = draw(&ctx, &mut app, size, vec![]);
            assert_eq!(app.workspace, ConnectWorkspace::Connection);
            for label in [
                "Connect",
                "Subscribe",
                "Contact us",
                "Connection",
                "Compare",
                "Relay plan",
                "Quit",
            ] {
                let pos =
                    text_pos(&f, label).unwrap_or_else(|| panic!("missing {label} at {size:?}"));
                assert!(
                    pos.x > 0.0 && pos.x < size.x && pos.y > 0.0 && pos.y < size.y,
                    "{label}: {pos:?}"
                );
            }
            let f = click(&ctx, &mut app, size, &f, "Compare");
            assert_eq!(app.workspace, ConnectWorkspace::Compare);
            assert!(text_pos(&f, "Compare actual in-game samples").is_some());
            let f = keyboard(&ctx, &mut app, size, egui::Key::Num3);
            assert_eq!(app.workspace, ConnectWorkspace::RelayPlan);
            assert!(text_pos(&f, "GAME ROUTE PREVIEW").is_some());
            let f = keyboard(&ctx, &mut app, size, egui::Key::Num1);
            assert_eq!(app.workspace, ConnectWorkspace::Connection);
            let f = click(&ctx, &mut app, size, &f, "Compare");
            let f = click(&ctx, &mut app, size, &f, "Subscribe");
            assert_eq!(app.tab, Tab::Updates);
            let _ = click(&ctx, &mut app, size, &f, "Connect");
            assert_eq!(app.tab, Tab::Connect);
            assert_eq!(app.workspace, ConnectWorkspace::Connection);
            assert_eq!(
                app.ping_ui.fixture_draft_values(),
                ("local synthetic draft", "71 72 73")
            );
            assert_eq!(app.relay_id, "fixture");
            assert_eq!(app.config, "fictional-local.conf");
            assert!(!app.tunnel_ui.blocks_quit());
            assert_eq!(app.tunnel_ui.fixture_readiness(), (true, true, true));
            // Simulate visible tray controls without creating a real tray.
            app.tray_ready = true;
            let _ = draw(&ctx, &mut app, size, vec![]);
            let f = draw(&ctx, &mut app, size, vec![]);
            for label in ["Hide to tray", "Quit"] {
                let pos = text_pos(&f, label).expect("tray footer control");
                assert!(pos.x > 0.0 && pos.x < size.x && pos.y > 0.0 && pos.y < size.y);
            }
        }
    }
    #[test]
    fn uncertain_connection_recovery_is_never_hidden_by_secondary_workspaces() {
        let ctx = egui::Context::default();
        let size = egui::vec2(340.0, 430.0);
        let mut app = App::new(&ctx);
        app.tunnel_ui.fixture_uncertain_session();
        let _ = draw(&ctx, &mut app, size, vec![]);
        let f = draw(&ctx, &mut app, size, vec![]);
        let f = click(&ctx, &mut app, size, &f, "Compare");
        let f = click(&ctx, &mut app, size, &f, "Contact us");
        assert_eq!(app.tab, Tab::Contact);
        let f = click(&ctx, &mut app, size, &f, "Connection controls");
        assert_eq!(app.workspace, ConnectWorkspace::Connection);
        assert_eq!(app.tab, Tab::Connect);
        assert!(app.tunnel_ui.blocks_quit());
        // Return now reveals the actual action rather than merely the
        // status heading, which can be above the compact scroll viewport.
        assert!(visible_text_pos(&f, "Disconnect", size).is_some());
        assert!(app.tunnel_ui.fixture_recovery_idle());
        let _ = click(&ctx, &mut app, size, &f, "Relay plan");
        assert_eq!(app.workspace, ConnectWorkspace::RelayPlan);
        app.handle_blocked_close(&ctx, true);
        assert_eq!(app.workspace, ConnectWorkspace::Connection);
        assert!(app.tunnel_ui.blocks_quit());
    }
    #[test]
    fn recovery_jump_returns_to_actual_disconnect_once_at_compact_zoom() {
        for scale in [1.0, 1.30] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            ctx.set_zoom_factor(scale);
            let size = egui::vec2(340.0, 430.0) / scale;
            app.ping_ui.fixture_draft("keep this manual draft");
            // Start managed without performing any OS action.
            app.tunnel_ui.fixture_uncertain_session();
            let _ = draw(&ctx, &mut app, size, vec![]);
            let settle = |app: &mut App, stage: &str| {
                let mut frame = draw(&ctx, app, size, vec![]);
                for _ in 0..8 {
                    if visible_text_pos(&frame, "Disconnect", size).is_some()
                        && app.tunnel_ui.fixture_recovery_idle()
                    {
                        break;
                    }
                    frame = draw(&ctx, app, size, vec![]);
                }
                assert!(
                    visible_text_pos(&frame, "Disconnect", size).is_some(),
                    "{stage} scale={scale} disconnect pos={:?} focus={:?}",
                    text_pos(&frame, "Disconnect"),
                    ctx.memory(|m| m.focused())
                );
                assert!(app.tunnel_ui.fixture_recovery_idle());
                assert!(app.tunnel_ui.fixture_recovery_focus(&ctx));
                assert_eq!(
                    app.ping_ui.fixture_draft_values(),
                    ("keep this manual draft", "71 72 73")
                );
                frame
            };
            let _ = settle(&mut app, "initial");
            scroll_to_control(&ctx, &mut app, size, "Connection diagnostics");
            let frame = draw(&ctx, &mut app, size, vec![]);
            let _ = click(&ctx, &mut app, size, &frame, "Connection diagnostics");
            let scroll_away = |app: &mut App| {
                let pos = egui::pos2(size.x / 2.0, size.y / 2.0 + 20.0);
                for _ in 0..12 {
                    let _ = draw(
                        &ctx,
                        app,
                        size,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, -130.0),
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                }
                let mut frame = draw(&ctx, app, size, vec![]);
                for _ in 0..12 {
                    frame = draw(&ctx, app, size, vec![]);
                }
                assert!(
                    visible_text_pos(&frame, "Disconnect", size).is_none(),
                    "one-shot jump must not trap ordinary scrolling at {scale}"
                );
                assert!(app.tunnel_ui.fixture_recovery_idle());
                frame
            };
            let frame = scroll_away(&mut app);
            let frame = click(&ctx, &mut app, size, &frame, "Compare");
            let _ = click(&ctx, &mut app, size, &frame, "Connection controls");
            let _ = settle(&mut app, "pointer");
            let frame = scroll_away(&mut app);
            let _ = click(&ctx, &mut app, size, &frame, "Contact us");
            let _ = draw(
                &ctx,
                &mut app,
                size,
                vec![egui::Event::Key {
                    key: egui::Key::Num1,
                    physical_key: Some(egui::Key::Num1),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL,
                }],
            );
            let _ = settle(&mut app, "keyboard");
            let _ = scroll_away(&mut app);
            let frame = close_frame(&ctx, &mut app, size, true);
            assert!(viewport_has(&frame, ViewportCommand::CancelClose));
            let _ = settle(&mut app, "quit");
        }
    }

    fn visible_text_pos(
        frame: &egui::FullOutput,
        wanted: &str,
        size: egui::Vec2,
    ) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == wanted => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(items) => items.iter().find_map(|s| find(s, wanted)),
                _ => None,
            }
        }
        frame.shapes.iter().find_map(|s| {
            find(&s.shape, wanted).filter(|pos| {
                (wanted != "Connect" || s.clip_rect.min.y > 40.0)
                    && s.clip_rect.contains(*pos)
                    && pos.x > 0.0
                    && pos.x < size.x
                    && pos.y > 0.0
                    && pos.y < size.y
            })
        })
    }
    fn scroll_to_control(ctx: &egui::Context, app: &mut App, size: egui::Vec2, label: &str) {
        let mut f = draw(ctx, app, size, vec![]);
        // Scroll through the actual central content, never the control itself.
        let pos = egui::pos2(size.x / 2.0, size.y / 2.0 + 8.0);
        for delta in [
            -95.0, -95.0, -95.0, -95.0, -95.0, -95.0, -95.0, -95.0, 70.0, 70.0, 70.0, 70.0, 70.0,
            70.0,
        ] {
            if visible_text_pos(&f, label, size).is_some() {
                return;
            }
            let _ = draw(
                ctx,
                app,
                size,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, delta),
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            for _ in 0..12 {
                f = draw(ctx, app, size, vec![]);
            }
        }
        assert!(
            visible_text_pos(&f, label, size).is_some(),
            "{label} unreachable at {size:?}"
        );
    }
    #[test]
    fn display_presets_and_reset_preserve_recovery_at_scaled_compact_viewports() {
        for physical in [egui::vec2(340.0, 430.0), egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            app.tray_ready = true;
            app.tunnel_ui.fixture_uncertain_session();
            app.ping_ui.fixture_draft("accessible retained draft");
            app.workspace = ConnectWorkspace::Compare;
            let _ = draw(&ctx, &mut app, physical, vec![]);
            let f = draw(&ctx, &mut app, physical, vec![]);
            let f = click(&ctx, &mut app, physical, &f, "Aa 100%");
            let _ = click(&ctx, &mut app, physical, &f, "130% · Largest");
            let logical = physical / 1.3;
            let _ = draw(&ctx, &mut app, logical, vec![]);
            let f = draw(&ctx, &mut app, logical, vec![]);
            assert!((ctx.zoom_factor() - 1.3).abs() < 0.001);
            for label in [
                "Aa 130%",
                "Connection",
                "Compare",
                "Relay plan",
                "Connection controls",
                "Quit",
                "Hide to tray",
            ] {
                assert!(
                    visible_text_pos(&f, label, logical).is_some(),
                    "{label} hidden at {logical:?}; position {:?}; tab {:?}; workspace {:?}",
                    text_pos(&f, label),
                    app.tab,
                    app.workspace
                );
            }
            let _ = click(&ctx, &mut app, logical, &f, "Connection controls");
            assert_eq!(app.workspace, ConnectWorkspace::Connection);
            assert!(app.tunnel_ui.blocks_quit());
            scroll_to_control(&ctx, &mut app, logical, "Disconnect");
            assert!(app.tunnel_ui.blocks_quit(), "scrolling must not disconnect");
            let _ = draw(
                &ctx,
                &mut app,
                logical,
                vec![egui::Event::Key {
                    key: egui::Key::Num0,
                    physical_key: Some(egui::Key::Num0),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL,
                }],
            );
            let _ = draw(&ctx, &mut app, physical, vec![]);
            let f = draw(&ctx, &mut app, physical, vec![]);
            assert!((ctx.zoom_factor() - 1.0).abs() < 0.001);
            assert!(visible_text_pos(&f, "Aa 100%", physical).is_some());
            assert_eq!(
                app.ping_ui.fixture_draft_values(),
                ("accessible retained draft", "71 72 73")
            );
            assert!(app.tunnel_ui.blocks_quit());
        }
    }
    #[test]
    fn larger_preset_keeps_connect_reachable_without_changing_consent() {
        let ctx = egui::Context::default();
        let physical = egui::vec2(340.0, 430.0);
        let mut app = App::new(&ctx);
        app.tunnel_ui.fixture_ready_session();
        let _ = draw(&ctx, &mut app, physical, vec![]);
        let f = draw(&ctx, &mut app, physical, vec![]);
        let f = click(&ctx, &mut app, physical, &f, "Aa 100%");
        let _ = click(&ctx, &mut app, physical, &f, "115% · Larger");
        let logical = physical / 1.15;
        let _ = draw(&ctx, &mut app, logical, vec![]);
        let f = draw(&ctx, &mut app, logical, vec![]);
        assert!((ctx.zoom_factor() - 1.15).abs() < 0.001);
        assert!(visible_text_pos(&f, "Aa 115%", logical).is_some());
        // Distinct from the top Connect tab: the local authorization checkbox
        // remains reachable in the connection card at the scaled viewport.
        scroll_to_control(
            &ctx,
            &mut app,
            logical,
            "I authorize this profile and accept system-wide routing changes.",
        );
        scroll_to_control(&ctx, &mut app, logical, "Connect");
        assert_eq!(app.tunnel_ui.fixture_readiness(), (true, true, true));
        let f = draw(&ctx, &mut app, logical, vec![]);
        let f = click(&ctx, &mut app, logical, &f, "Aa 115%");
        let _ = click(&ctx, &mut app, logical, &f, "Reset display size · Ctrl+0");
        let _ = draw(&ctx, &mut app, physical, vec![]);
        assert!((ctx.zoom_factor() - 1.0).abs() < 0.001);
        let key = |key| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        };
        let _ = draw(&ctx, &mut app, physical, vec![key(egui::Key::Equals)]);
        let _ = draw(&ctx, &mut app, logical, vec![]);
        assert!((ctx.zoom_factor() - 1.15).abs() < 0.001);
        let _ = draw(&ctx, &mut app, logical, vec![key(egui::Key::Minus)]);
        let _ = draw(&ctx, &mut app, physical, vec![]);
        assert!((ctx.zoom_factor() - 1.0).abs() < 0.001);
        assert_eq!(app.tunnel_ui.fixture_readiness(), (true, true, true));
    }
    #[test]
    fn compact_contact_build_identity_is_visible_and_copies_allowlisted_json() {
        let ctx = egui::Context::default();
        let physical = egui::vec2(340.0, 430.0);
        let mut app = App::new(&ctx);
        app.tab = Tab::Contact;
        let _ = draw(&ctx, &mut app, physical, vec![]);
        let f = draw(&ctx, &mut app, physical, vec![]);
        let identity = routerune_desktop_native::build_identity::BuildIdentity::current();
        assert!(text_pos(&f, "BUILD DETAILS").is_some());
        assert!(text_pos(
            &f,
            &format!(
                "Version {} · {} build",
                identity.version, identity.build_mode
            )
        )
        .is_some());
        let pos = visible_text_pos(&f, "Copy build details", physical)
            .expect("copy within compact viewport");
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = draw(
            &ctx,
            &mut app,
            physical,
            vec![egui::Event::PointerMoved(pos), event(true)],
        );
        let copied = draw(&ctx, &mut app, physical, vec![event(false)]);
        let expected = identity.json().unwrap();
        assert!(copied.platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == &expected)
        ));
        let json: serde_json::Value = serde_json::from_str(&expected).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 6);
        assert!(json.get("hostname").is_none() && json.get("path").is_none());
        ctx.set_zoom_factor(1.30);
        let logical = physical / 1.3;
        let _ = draw(&ctx, &mut app, logical, vec![]);
        scroll_to_control(&ctx, &mut app, logical, "Copy build details");
        assert_eq!(app.tab, Tab::Contact);
    }
    #[test]
    fn compact_contact_support_snapshot_is_reachable_and_keeps_drafts() {
        for size in [egui::vec2(340.0, 430.0), egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            app.tab = Tab::Contact;
            app.ping_ui.fixture_draft("private benchmark draft");
            app.tunnel_ui.fixture_uncertain_session();
            app.config = "private-owner.conf".into();
            let _ = draw(&ctx, &mut app, size, vec![]);
            scroll_to_control(&ctx, &mut app, size, "Local support snapshot");
            let f = draw(&ctx, &mut app, size, vec![]);
            let _ = click(&ctx, &mut app, size, &f, "Local support snapshot");
            scroll_to_control(&ctx, &mut app, size, "Copy support snapshot");
            let f = draw(&ctx, &mut app, size, vec![]);
            let pos = visible_text_pos(&f, "Copy support snapshot", size).unwrap();
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = draw(
                &ctx,
                &mut app,
                size,
                vec![egui::Event::PointerMoved(pos), event(true)],
            );
            let copied = draw(&ctx, &mut app, size, vec![event(false)]);
            let raw = copied
                .platform_output
                .commands
                .iter()
                .find_map(|cmd| match cmd {
                    egui::OutputCommand::CopyText(text) => Some(text),
                    _ => None,
                })
                .unwrap();
            assert!(
                !raw.contains("private benchmark draft")
                    && !raw.contains("private-owner.conf")
                    && !raw.contains("synthetic-fixture")
            );
            assert!(app.tunnel_ui.blocks_quit());
            assert_eq!(
                app.ping_ui.fixture_draft_values(),
                ("private benchmark draft", "71 72 73")
            );
            assert_eq!(app.config, "private-owner.conf");
        }
    }
    fn viewport_has(frame: &egui::FullOutput, wanted: ViewportCommand) -> bool {
        frame
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| v.commands.contains(&wanted))
    }
    fn close_frame(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        window_close: bool,
    ) -> egui::FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        if window_close {
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
        }
        ctx.run(input, |ctx| {
            app.drain_events(ctx);
            app.handle_blocked_close(ctx, ctx.input(|i| i.viewport().close_requested()));
            app.render_main(ctx);
        })
    }
    #[test]
    fn actual_window_close_footer_quit_and_tray_event_preserve_until_explicit_discard() {
        for (physical, scale) in [
            (egui::vec2(340.0, 430.0), 1.0),
            (egui::vec2(390.0, 560.0), 1.0),
            (egui::vec2(340.0, 430.0), 1.30),
        ] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            ctx.set_zoom_factor(scale);
            let size = physical / scale;
            app.ping_ui.fixture_draft("unsaved actual readings");
            let _ = draw(&ctx, &mut app, size, vec![]);
            let frame = close_frame(&ctx, &mut app, size, true);
            assert!(viewport_has(&frame, ViewportCommand::CancelClose));
            assert!(!viewport_has(&frame, ViewportCommand::Close));
            assert!(app.confirm_discard_on_quit);
            let f = draw(&ctx, &mut app, size, vec![]);
            assert!(visible_text_pos(&f, "Keep working", size).is_some());
            let f = click(&ctx, &mut app, size, &f, "Keep working");
            assert!(!app.confirm_discard_on_quit);
            assert_eq!(
                app.ping_ui.fixture_draft_values(),
                ("unsaved actual readings", "71 72 73")
            );
            let f = click(&ctx, &mut app, size, &f, "Quit");
            assert!(app.confirm_discard_on_quit);
            assert!(visible_text_pos(&f, "Discard drafts and quit", size).is_some());
            let _ = draw(
                &ctx,
                &mut app,
                size,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: Some(egui::Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(!app.confirm_discard_on_quit && app.ping_ui.has_unsaved_work());
            // The tray menu sends this exact event. Drain the real queue
            // without starting OS discovery in the fixture.
            app.tx.send(Event::Quit).unwrap();
            let f = close_frame(&ctx, &mut app, size, false);
            assert!(app.confirm_discard_on_quit);
            assert!(!viewport_has(&f, ViewportCommand::Close));
            let f = draw(&ctx, &mut app, size, vec![]);
            let pos = visible_text_pos(&f, "Discard drafts and quit", size).unwrap();
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = draw(
                &ctx,
                &mut app,
                size,
                vec![egui::Event::PointerMoved(pos), pointer(true)],
            );
            let released = draw(&ctx, &mut app, size, vec![pointer(false)]);
            assert!(viewport_has(&released, ViewportCommand::Close));
            assert!(!app.confirm_discard_on_quit && !app.ping_ui.has_unsaved_work());
            let f = close_frame(&ctx, &mut app, size, true);
            assert!(!viewport_has(&f, ViewportCommand::CancelClose));
        }
    }
    #[test]
    fn live_or_uncertain_recovery_preempts_pending_draft_modal_and_clean_quit_is_direct() {
        let ctx = egui::Context::default();
        let physical = egui::vec2(340.0, 430.0);
        let mut app = App::new(&ctx);
        let _ = draw(&ctx, &mut app, physical, vec![]);
        app.tx.send(Event::Quit).unwrap();
        let f = close_frame(&ctx, &mut app, physical, false);
        assert!(viewport_has(&f, ViewportCommand::Close));
        assert!(!app.confirm_discard_on_quit);
        app.ping_ui.fixture_draft("keep during recovery");
        app.tx.send(Event::Quit).unwrap();
        let _ = close_frame(&ctx, &mut app, physical, false);
        assert!(app.confirm_discard_on_quit);
        app.tunnel_ui.fixture_uncertain_session();
        app.tab = Tab::Contact;
        let f = close_frame(&ctx, &mut app, physical, true);
        assert!(viewport_has(&f, ViewportCommand::CancelClose));
        assert!(!viewport_has(&f, ViewportCommand::Close));
        assert!(!app.confirm_discard_on_quit);
        assert_eq!(app.tab, Tab::Connect);
        assert_eq!(app.workspace, ConnectWorkspace::Connection);
        assert!(app.tunnel_ui.blocks_quit());
        assert!(app.ping_ui.has_unsaved_work());
        assert!(text_pos(&f, "Discard drafts and quit").is_none());
        ctx.set_zoom_factor(1.30);
        let logical = physical / 1.30;
        let f = close_frame(&ctx, &mut app, logical, true);
        assert!(viewport_has(&f, ViewportCommand::CancelClose));
        assert!(!app.confirm_discard_on_quit);
        scroll_to_control(&ctx, &mut app, logical, "Disconnect");
    }
    #[test]
    fn blocked_controller_window_is_close_only_at_compact_size() {
        use routerune_desktop_native::instance_guard::InstanceFailure;
        for (reason, heading) in [
            (InstanceFailure::AlreadyRunning, "RouteRune is already open"),
            (InstanceFailure::Unavailable, "Controller unavailable"),
        ] {
            let ctx = egui::Context::default();
            let size = egui::vec2(340.0, 430.0);
            let notice = ControllerNotice { reason };
            let draw = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |ctx| notice.render(ctx),
                )
            };
            let _ = draw(vec![]);
            let f = draw(vec![]);
            assert!(visible_text_pos(&f, heading, size).is_some());
            assert!(text_pos(&f,"This window cannot discover, activate or disconnect a profile. No connection controls were started.").is_some());
            for label in [
                "Connect",
                "Disconnect",
                "Refresh",
                "Subscribe",
                "Relay plan",
                "Hide to tray",
                "Connection controls",
            ] {
                assert!(
                    text_pos(&f, label).is_none(),
                    "blocked window exposed {label}"
                );
            }
            let pos = visible_text_pos(&f, "Close this window", size).unwrap();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = draw(vec![egui::Event::PointerMoved(pos), button(true)]);
            let closed = draw(vec![button(false)]);
            assert!(viewport_has(&closed, ViewportCommand::Close));
        }
    }

    #[cfg(target_os = "linux")]
    struct ReviewedHelperFixture(PathBuf);
    #[cfg(target_os = "linux")]
    impl ReviewedHelperFixture {
        fn new(app: &mut App) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let root = std::env::temp_dir().join(format!(
                "routerune-reviewed-helper-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&root).unwrap();
            let path = root.join("routerune");
            std::fs::write(&path, b"synthetic helper metadata, never executed").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            app.helper_ui.fixture_review(&path);
            Self(root)
        }
    }
    #[cfg(target_os = "linux")]
    impl Drop for ReviewedHelperFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    fn preview_fixture(action: Action, id: &str) -> Plan {
        let steps: &[&str] = match action {
            Action::Connect => &[
                "ReserveOwnedIdentity",
                "CreateNamespace",
                "CreateWireGuardLink",
                "MoveLinkIntoNamespace",
                "ConfigureWireGuard",
                "BringLoopbackUp",
                "ConfigureAddresses",
                "BringLinkUp",
                "InstallNamespaceRoutes",
                "VerifyNamespaceIsolation",
                "MarkReady",
            ],
            Action::Disconnect => &[
                "AssertOwnedIdentity",
                "StopOwnedProcesses",
                "DeleteOwnedLink",
                "DeleteOwnedNamespace",
                "ReleaseOwnership",
            ],
        };
        let raw = serde_json::json!({"version":1,"action":action.name(),"status":"planned","connected":false,"changes_applied":false,"namespace":format!("rr-{id}"),"interface":format!("rrwg{id}"),"steps":steps});
        routerune_desktop_native::parse_plan(raw.to_string().as_bytes(), action).unwrap()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn actual_preview_callbacks_are_request_bound_and_never_replace_newer_or_invalidated_plan() {
        let ctx = egui::Context::default();
        let size = egui::vec2(390.0, 560.0);
        let mut app = App::new(&ctx);
        app.workspace = ConnectWorkspace::RelayPlan;
        app.relay_ui.fixture_manual_preview_choice();
        let _helper = ReviewedHelperFixture::new(&mut app);
        app.relay_id = "fixture".into();
        app.config = "synthetic-nonexistent.conf".into();
        let first = app.begin_preview(Action::Connect).unwrap();
        assert!(app.preview_busy() && app.begin_preview(Action::Connect).is_none());
        app.tx
            .send(Event::Plan {
                generation: first.generation + 1,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(app.preview_busy() && app.result.is_none());
        app.invalidate_preview();
        assert!(app.preview_busy() && app.begin_preview(Action::Disconnect).is_none());
        app.tx
            .send(Event::Plan {
                generation: first.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(!app.preview_busy() && app.result.is_none());
        let second = app.begin_preview(Action::Connect).unwrap();
        assert!(second.generation > first.generation);
        app.tx
            .send(Event::Plan {
                generation: first.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(app.preview_busy() && app.result.is_none());
        // Even a valid plan from the wrong requested action is rejected.
        app.tx
            .send(Event::Plan {
                generation: second.generation,
                result: Ok(preview_fixture(Action::Disconnect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(!app.preview_busy() && app.result.is_none());
        let third = app.begin_preview(Action::Connect).unwrap();
        app.config = "different-synthetic.conf".into();
        app.tx
            .send(Event::Plan {
                generation: third.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(!app.preview_busy() && app.result.is_none());
        let fourth = app.begin_preview(Action::Connect).unwrap();
        app.tx
            .send(Event::Plan {
                generation: fourth.generation,
                result: Err("Synthetic helper rejection.".into()),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(!app.preview_busy() && app.result.is_none() && app.notice.contains("rejection"));
        let fifth = app.begin_preview(Action::Connect).unwrap();
        app.tx
            .send(Event::Plan {
                generation: fifth.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(!app.preview_busy() && app.result.is_some());
        let at = app.result.as_ref().unwrap().observed_at;
        app.refresh_preview_lifetime(at + MAX_DRY_RUN_AGE);
        assert!(app.result.is_some());
        let valid_copy = ctx.run(egui::RawInput::default(), |ctx| {
            app.copy_preview_at(ctx, at + MAX_DRY_RUN_AGE)
        });
        assert!(valid_copy.platform_output.commands.iter().any(
            |cmd| matches!(cmd,egui::OutputCommand::CopyText(text) if !text.contains("fixture"))
        ));
        let stale_copy = ctx.run(egui::RawInput::default(), |ctx| {
            app.copy_preview_at(ctx, at + MAX_DRY_RUN_AGE + Duration::from_millis(1))
        });
        assert!(!stale_copy
            .platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(_))));
        assert!(app.result.is_none() && app.notice.contains("expired"));
        assert!(!app.preview_busy(), "expiry never runs helper");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn helper_review_is_required_and_replacement_discards_pending_and_historical_results() {
        use std::os::unix::fs::PermissionsExt;
        let ctx = egui::Context::default();
        let size = egui::vec2(390.0, 560.0);
        let mut app = App::new(&ctx);
        app.workspace = ConnectWorkspace::RelayPlan;
        app.relay_ui.fixture_manual_preview_choice();
        app.relay_id = "fixture".into();
        app.config = "synthetic-nonexistent.conf".into();
        assert!(!app.preview_allowed(Action::Connect));
        assert!(!app.preview_allowed(Action::Disconnect));
        assert!(app.begin_preview(Action::Connect).is_none());
        let helper = ReviewedHelperFixture::new(&mut app);
        let path = helper.0.join("routerune");
        let first = app.begin_preview(Action::Connect).unwrap();
        std::fs::write(&path, b"changed during pending fake request").unwrap();
        app.tx
            .send(Event::Plan {
                generation: first.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(app.result.is_none() && !app.preview_busy() && app.helper_ui.reviewed().is_none());
        assert!(app.notice.contains("helper changed"));
        app.helper_ui.fixture_review(&path);
        let second = app.begin_preview(Action::Connect).unwrap();
        app.tx
            .send(Event::Plan {
                generation: second.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(app.result.is_some());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let at = app.result.as_ref().unwrap().observed_at;
        let f = ctx.run(egui::RawInput::default(), |ctx| {
            app.copy_preview_at(ctx, at)
        });
        assert!(!f
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(_))));
        assert!(app.result.is_none() && app.helper_ui.reviewed().is_none());
        assert!(!app.preview_allowed(Action::Connect));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        app.helper_ui.fixture_review(&path);
        // Even before starting a worker, replacement fails closed.
        let replacement = helper.0.join("replacement");
        std::fs::write(&replacement, b"another synthetic fixture").unwrap();
        std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::rename(replacement, &path).unwrap();
        assert!(app.begin_preview(Action::Connect).is_none());
        assert!(app.helper_ui.reviewed().is_none());
        app.helper_ui.fixture_review(&path);
        let third = app.begin_preview(Action::Connect).unwrap();
        let alternate = helper.0.join("other-helper");
        std::fs::write(&alternate, b"distinct synthetic helper").unwrap();
        std::fs::set_permissions(&alternate, std::fs::Permissions::from_mode(0o700)).unwrap();
        app.helper_ui.fixture_review(&alternate);
        app.tx
            .send(Event::Plan {
                generation: third.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(app.result.is_none() && !app.preview_busy());
        assert_eq!(
            app.helper_ui.reviewed().unwrap().resolved_path(),
            std::fs::canonicalize(alternate).unwrap()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn actual_config_reconfirmation_clears_previous_preview_and_rejects_missing_file() {
        let ctx = egui::Context::default();
        let size = egui::vec2(390.0, 560.0);
        let mut app = App::new(&ctx);
        app.workspace = ConnectWorkspace::RelayPlan;
        app.relay_ui.fixture_manual_preview_choice();
        let _helper = ReviewedHelperFixture::new(&mut app);
        app.relay_id = "fixture".into();
        let nonexistent = std::env::temp_dir().join(format!(
            "routerune-missing-preview-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        app.config = nonexistent.to_string_lossy().into_owned();
        assert!(!nonexistent.exists());
        let request = app.begin_preview(Action::Connect).unwrap();
        app.tx
            .send(Event::Plan {
                generation: request.generation,
                result: Ok(preview_fixture(Action::Connect, "fixture")),
            })
            .unwrap();
        let _ = close_frame(&ctx, &mut app, size, false);
        assert!(app.result.is_some());
        scroll_to_control(&ctx, &mut app, size, "Copy redacted dry-run plan");
        let f = draw(&ctx, &mut app, size, vec![]);
        assert!(visible_text_pos(&f, "Copy redacted dry-run plan", size).is_some());
        // Switch workspace and back to reset the scroll direction, then reach
        // the actual config re-confirmation control.
        app.workspace = ConnectWorkspace::Compare;
        let _ = draw(&ctx, &mut app, size, vec![]);
        app.workspace = ConnectWorkspace::RelayPlan;
        let f = draw(&ctx, &mut app, size, vec![]);
        if visible_text_pos(&f, "Use this matching local configuration", size).is_none() {
            for _ in 0..15 {
                let _ = draw(
                    &ctx,
                    &mut app,
                    size,
                    vec![
                        egui::Event::PointerMoved(egui::pos2(size.x / 2.0, size.y / 2.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, 120.0),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        }
        let f = draw(&ctx, &mut app, size, vec![]);
        let f = if visible_text_pos(&f, "Use this matching local configuration", size).is_none() {
            scroll_to_control(
                &ctx,
                &mut app,
                size,
                "Use this matching local configuration",
            );
            draw(&ctx, &mut app, size, vec![])
        } else {
            f
        };
        let _ = click(
            &ctx,
            &mut app,
            size,
            &f,
            "Use this matching local configuration",
        );
        assert!(app.result.is_none() && !app.preview_allowed(Action::Connect));
        assert!(
            !app.preview_busy(),
            "manual confirmation did not run helper"
        );
    }
    #[test]
    fn sticky_compare_jump_pointer_keyboard_scroll_preserves_draft_and_recovery() {
        for (physical, scale, flagged) in [
            (egui::vec2(390.0, 560.0), 1.0, false),
            (egui::vec2(340.0, 430.0), 1.0, true),
            (egui::vec2(340.0, 430.0), 1.30, true),
        ] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            app.workspace = ConnectWorkspace::Compare;
            app.tunnel_ui.fixture_uncertain_session();
            app.ping_ui.fixture_navigation_draft(flagged);
            ctx.set_zoom_factor(scale);
            let size = physical / scale;
            let expected = app.ping_ui.fixture_navigation_state();
            let _ = draw(&ctx, &mut app, size, vec![]);
            let f = draw(&ctx, &mut app, size, vec![]);
            assert!(visible_text_pos(&f, "Jump", size).is_some());
            assert!(visible_text_pos(&f, "Connection controls", size).is_some());
            let f = click(&ctx, &mut app, size, &f, "Jump");
            let mut f = click(&ctx, &mut app, size, &f, "Saved comparisons · Alt+6");
            for _ in 0..8 {
                if visible_text_pos(&f, "Saved local comparisons", size).is_some() {
                    break;
                }
                f = draw(&ctx, &mut app, size, vec![]);
            }
            assert!(
                visible_text_pos(&f, "Saved local comparisons", size).is_some(),
                "history not reached at {size:?}, position {:?}, focus {:?}",
                text_pos(&f, "Saved local comparisons"),
                ctx.memory(|m| m.focused())
            );
            assert!(visible_text_pos(&f, "Jump", size).is_some());
            assert!(visible_text_pos(&f, "Connection controls", size).is_some());
            assert!(
                text_pos(&f, "Load saved history").is_none(),
                "jump never opens or loads journal"
            );
            let history_focus = ctx
                .memory(|m| m.focused())
                .expect("history heading focused");
            let mut f = keyboard(&ctx, &mut app, size, egui::Key::Num5);
            for _ in 0..8 {
                if visible_text_pos(&f, "REVIEW COMPARISON", size).is_some() {
                    break;
                }
                f = draw(&ctx, &mut app, size, vec![]);
            }
            assert!(
                visible_text_pos(&f, "REVIEW COMPARISON", size).is_some(),
                "review not reached at {size:?}"
            );
            assert!(ctx
                .memory(|m| m.focused())
                .is_some_and(|id| id != history_focus));
            let mut f = keyboard(&ctx, &mut app, size, egui::Key::Num4);
            for _ in 0..8 {
                if visible_text_pos(&f, "GAME & REGION", size).is_some() {
                    break;
                }
                f = draw(&ctx, &mut app, size, vec![]);
            }
            assert!(
                visible_text_pos(&f, "GAME & REGION", size).is_some(),
                "entry not reached at {size:?}"
            );
            let mut f = keyboard(&ctx, &mut app, size, egui::Key::Num7);
            for _ in 0..8 {
                if visible_text_pos(&f, "Compare actual in-game samples", size).is_some() {
                    break;
                }
                f = draw(&ctx, &mut app, size, vec![]);
            }
            assert!(
                visible_text_pos(&f, "Compare actual in-game samples", size).is_some(),
                "top not reached at {size:?}"
            );
            assert_eq!(app.ping_ui.fixture_navigation_state(), expected);
            assert_eq!(
                app.ping_ui.fixture_draft_values(),
                (
                    "Synthetic navigation comparison",
                    "80 80 80 80 80 80 80 80 80 80"
                )
            );
            assert!(app.tunnel_ui.blocks_quit());
            let _ = click(&ctx, &mut app, size, &f, "Connection controls");
            assert_eq!(app.workspace, ConnectWorkspace::Connection);
            assert!(app.tunnel_ui.blocks_quit());
            scroll_to_control(&ctx, &mut app, size, "Disconnect");
        }
    }
    #[test]
    fn compact_first_run_guide_returns_to_real_controls_without_scan_or_consent() {
        for (physical, scale) in [
            (egui::vec2(390.0, 560.0), 1.0),
            (egui::vec2(340.0, 430.0), 1.30),
        ] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            ctx.set_zoom_factor(scale);
            let size = physical / scale;
            let _ = draw(&ctx, &mut app, size, vec![]);
            let before = app.tunnel_ui.fixture_readiness();
            assert_eq!(before, (false, false, false));
            scroll_to_control(&ctx, &mut app, size, "Next");
            let f = draw(&ctx, &mut app, size, vec![]);
            let _ = click(&ctx, &mut app, size, &f, "Next");
            scroll_to_control(&ctx, &mut app, size, "Next");
            let f = draw(&ctx, &mut app, size, vec![]);
            let _ = click(&ctx, &mut app, size, &f, "Next");
            scroll_to_control(&ctx, &mut app, size, "Return to profile controls");
            let f = draw(&ctx, &mut app, size, vec![]);
            let mut f = click(&ctx, &mut app, size, &f, "Return to profile controls");
            for _ in 0..8 {
                if visible_text_pos(&f, "LOCAL PROFILE", size).is_some() {
                    break;
                }
                f = draw(&ctx, &mut app, size, vec![]);
            }
            assert!(visible_text_pos(&f, "LOCAL PROFILE", size).is_some());
            assert!(visible_text_pos(&f, "Refresh", size).is_some());
            assert_eq!(app.tunnel_ui.fixture_readiness(), before);
            assert!(!app.tunnel_ui.blocks_quit());
            // Recovery supersedes even a guide left at the review step.
            app.tunnel_ui.fixture_uncertain_session();
            let f = draw(&ctx, &mut app, size, vec![]);
            assert!(text_pos(&f, "Return to profile controls").is_none());
            scroll_to_control(&ctx, &mut app, size, "Disconnect");
            assert!(app.tunnel_ui.blocks_quit());
        }
    }
    fn menu_scroll_to_control(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        label: &str,
    ) -> egui::FullOutput {
        let mut frame = draw(ctx, app, size, vec![]);
        for _ in 0..8 {
            if visible_text_pos(&frame, label, size).is_some() {
                return frame;
            }
            let pos = visible_text_pos(&frame, "Remember size on device", size)
                .or_else(|| visible_text_pos(&frame, "Display size · this session", size))
                .or_else(|| visible_text_pos(&frame, "Keyboard shortcuts", size))
                .unwrap_or(egui::pos2(size.x * 0.5, size.y * 0.55));
            let _ = draw(
                ctx,
                app,
                size,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -65.0),
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            for _ in 0..12 {
                frame = draw(ctx, app, size, vec![]);
            }
        }
        assert!(
            visible_text_pos(&frame, label, size).is_some(),
            "menu item {label} unreachable at {size:?}"
        );
        frame
    }

    fn root_keyboard(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        for pressed in [true, false] {
            let _ = draw(
                ctx,
                app,
                size,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers,
                }],
            );
        }
        draw(ctx, app, size, vec![])
    }

    #[test]
    fn root_shortcuts_help_and_recovery_at_actual_compact_scale() {
        for physical in [egui::vec2(340.0, 430.0), egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx);
            app.tunnel_ui.fixture_uncertain_session();
            app.ping_ui.fixture_draft("retained keyboard draft");
            app.workspace = ConnectWorkspace::Compare;
            let _ = draw(&ctx, &mut app, physical, vec![]);
            let f = draw(&ctx, &mut app, physical, vec![]);
            let f = click(&ctx, &mut app, physical, &f, "Aa 100%");
            let _ = click(&ctx, &mut app, physical, &f, "130% · Largest");
            let size = physical / 1.3;
            let _ = draw(&ctx, &mut app, size, vec![]);
            let f = draw(&ctx, &mut app, size, vec![]);
            let _ = click(&ctx, &mut app, size, &f, "Aa 130%");
            let f = menu_scroll_to_control(&ctx, &mut app, size, "Keyboard help");
            let f = click(&ctx, &mut app, size, &f, "Keyboard help");
            assert!(visible_text_pos(&f, "Ctrl+1 · Connect controls", size).is_some());
            assert!(visible_text_pos(&f, "Ctrl+3 · Contact us", size).is_some());
            let f = root_keyboard(&ctx, &mut app, size, egui::Key::Num3, egui::Modifiers::CTRL);
            assert_eq!(app.tab, Tab::Contact);
            assert!(
                visible_text_pos(&f, "Keyboard shortcuts", size).is_none(),
                "menu closes on root shortcut"
            );
            assert!(visible_text_pos(&f, "Connection controls", size).is_some());
            assert!(
                ctx.memory(|memory| memory.focused().is_some()),
                "root tab gets focus"
            );
            let f = root_keyboard(&ctx, &mut app, size, egui::Key::Num1, egui::Modifiers::CTRL);
            assert_eq!(app.tab, Tab::Connect);
            assert_eq!(app.workspace, ConnectWorkspace::Connection);
            let mut f = f;
            for _ in 0..8 {
                if app.tunnel_ui.fixture_recovery_idle()
                    && visible_text_pos(&f, "Disconnect", size).is_some()
                {
                    break;
                }
                f = draw(&ctx, &mut app, size, vec![]);
            }
            assert!(visible_text_pos(&f, "Disconnect", size).is_some());
            assert!(app.tunnel_ui.fixture_recovery_idle());
            assert!(app.tunnel_ui.blocks_quit());
            assert_eq!(
                app.ping_ui.fixture_draft_values(),
                ("retained keyboard draft", "71 72 73")
            );
            assert!(!viewport_has(&f, ViewportCommand::Close));
        }
    }

    #[test]
    fn root_shortcuts_preserve_actual_text_entry_and_ignore_extra_modifiers_or_quit_modal() {
        let ctx = egui::Context::default();
        let size = egui::vec2(390.0, 560.0);
        let mut app = App::new(&ctx);
        app.ping_ui.fixture_draft("pending draft");
        app.tunnel_ui.fixture_ready_session();
        let _ = draw(&ctx, &mut app, size, vec![]);
        let f = root_keyboard(&ctx, &mut app, size, egui::Key::Num2, egui::Modifiers::CTRL);
        assert_eq!(app.tab, Tab::Updates);
        let _ = click(&ctx, &mut app, size, &f, "you@example.org");
        let f = draw(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Text("local-test123@example.invalid".into())],
        );
        assert_eq!(app.email, "local-test123@example.invalid");
        let _ = click(
            &ctx,
            &mut app,
            size,
            &f,
            "I consent to optional release emails.",
        );
        assert!(app.consent);
        for modifiers in [
            egui::Modifiers::NONE,
            egui::Modifiers {
                ctrl: true,
                shift: true,
                ..Default::default()
            },
            egui::Modifiers {
                ctrl: true,
                alt: true,
                ..Default::default()
            },
        ] {
            let _ = root_keyboard(&ctx, &mut app, size, egui::Key::Num3, modifiers);
            assert_eq!(app.tab, Tab::Updates);
        }
        let _ = root_keyboard(&ctx, &mut app, size, egui::Key::Num3, egui::Modifiers::CTRL);
        assert_eq!(app.tab, Tab::Contact);
        let _ = root_keyboard(&ctx, &mut app, size, egui::Key::Num2, egui::Modifiers::CTRL);
        assert_eq!(app.email, "local-test123@example.invalid");
        assert!(app.consent);
        assert!(app.pending_release.is_none());
        assert_eq!(app.tunnel_ui.fixture_readiness(), (true, true, true));
        app.request_quit(&ctx);
        assert!(app.confirm_discard_on_quit);
        let f = root_keyboard(&ctx, &mut app, size, egui::Key::Num1, egui::Modifiers::CTRL);
        assert_eq!(app.tab, Tab::Updates);
        assert!(visible_text_pos(&f, "Keep working", size).is_some());
        assert!(app.confirm_discard_on_quit);
    }

    #[test]
    fn subscription_review_locks_actual_fields_and_matching_callbacks_belong_to_one_request() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        let size = egui::vec2(390.0, 560.0);
        app.tab = Tab::Updates;
        app.release_origin = Some("https://example.invalid".into());
        app.email = "first-fixture@example.invalid".into();
        app.consent = true;
        let _ = draw(&ctx, &mut app, size, vec![]);
        // Simulate explicit UI-reviewed request start without invoking transport.
        let (generation, _, email) = app.begin_release().expect("review ready");
        assert_eq!(email, "first-fixture@example.invalid");
        assert!(
            app.begin_release().is_none(),
            "cannot submit a second request"
        );
        let f = draw(&ctx, &mut app, size, vec![]);
        assert!(text_pos(
            &f,
            "Email and consent stay locked until this request finishes."
        )
        .is_some());
        let _ = click(&ctx, &mut app, size, &f, "first-fixture@example.invalid");
        let f = draw(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Text("new draft".into())],
        );
        let _ = click(
            &ctx,
            &mut app,
            size,
            &f,
            "I consent to optional release emails.",
        );
        assert_eq!(app.email, "first-fixture@example.invalid");
        assert!(app.consent);
        app.tx
            .send(Event::Release {
                generation: generation + 1,
                result: Ok(()),
            })
            .unwrap();
        app.drain_events(&ctx);
        assert!(app.pending_release.is_some(), "wrong generation ignored");
        app.tx
            .send(Event::Release {
                generation,
                result: Err("private fixture transport detail".into()),
            })
            .unwrap();
        app.drain_events(&ctx);
        assert!(app.pending_release.is_none());
        assert_eq!(app.email, email);
        assert!(app.consent);
        assert!(app.release_notice.contains("Review and retry"));
        assert!(!app.release_notice.contains("private fixture"));

        let (retry, _, _) = app.begin_release().unwrap();
        app.tx
            .send(Event::Release {
                generation,
                result: Ok(()),
            })
            .unwrap();
        app.drain_events(&ctx);
        assert_eq!(app.pending_release.as_ref().unwrap().generation, retry);
        app.tx
            .send(Event::Release {
                generation: retry,
                result: Ok(()),
            })
            .unwrap();
        app.drain_events(&ctx);
        assert!(app.pending_release.is_none());
        assert!(app.email.is_empty());
        assert!(!app.consent);
        assert!(app
            .release_notice
            .contains("not subscribed until confirmed"));
        let f = draw(&ctx, &mut app, size, vec![]);
        let _ = click(&ctx, &mut app, size, &f, "you@example.org");
        let _ = draw(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Text("next-fixture@example.invalid".into())],
        );
        assert_eq!(app.email, "next-fixture@example.invalid");
        assert!(app.release_notice.is_empty(), "new draft clears old status");
        assert!(!app.consent);
    }

    #[test]
    fn accepted_callback_never_erases_a_different_in_memory_review() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        app.release_origin = Some("https://example.invalid".into());
        app.email = "fixture@example.invalid".into();
        assert!(app.begin_release().is_none(), "consent required");
        app.consent = true;
        let (generation, _, _) = app.begin_release().unwrap();
        // Defensive invariant: even if another future UI edits the model while
        // pending, the response cannot consume a different review.
        app.email = "different@example.invalid".into();
        app.consent = false;
        app.finish_release(generation, Ok(()));
        assert_eq!(app.email, "different@example.invalid");
        assert!(!app.consent);
        assert!(app.pending_release.is_none());
        app.finish_release(generation, Err("late".into()));
        assert!(app.release_notice.contains("current draft unchanged"));
    }

    #[test]
    fn actual_opt_in_display_size_survives_new_session_and_forget_preserves_recovery() {
        use routerune_desktop_native::display_preference::{DisplaySize, DisplayStore};
        let root = std::env::temp_dir().join(format!(
            "routerune-native-display-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let store = DisplayStore::from_data_root(root).unwrap();
        let physical = egui::vec2(340.0, 430.0);
        let ctx = egui::Context::default();
        let mut app = App::new_with_display_preference(
            &ctx,
            display_preference_ui::DisplayPreferenceUi::new(Some(store.clone())),
        );
        let _ = draw(&ctx, &mut app, physical, vec![]);
        let f = draw(&ctx, &mut app, physical, vec![]);
        let f = click(&ctx, &mut app, physical, &f, "Aa 100%");
        let _ = click(&ctx, &mut app, physical, &f, "115% · Larger");
        let logical = physical / 1.15;
        let _ = draw(&ctx, &mut app, logical, vec![]);
        let f = draw(&ctx, &mut app, logical, vec![]);
        assert_eq!(
            store.load().unwrap(),
            None,
            "changing scale alone never saves"
        );
        let f = click(&ctx, &mut app, logical, &f, "Aa 115%");
        let _ = click(&ctx, &mut app, logical, &f, "Remember size on device");
        let f = menu_scroll_to_control(&ctx, &mut app, logical, "Remember current size");
        let _ = click(&ctx, &mut app, logical, &f, "Remember current size");
        assert_eq!(store.load().unwrap(), Some(DisplaySize::Larger));
        // A completely new window/context reads only the opted-in preset.
        let ctx = egui::Context::default();
        let mut app = App::new_with_display_preference(
            &ctx,
            display_preference_ui::DisplayPreferenceUi::new(Some(store.clone())),
        );
        app.tunnel_ui.fixture_uncertain_session();
        app.workspace = ConnectWorkspace::Compare;
        app.ping_ui
            .fixture_draft("preserve in accessibility session");
        let _ = draw(&ctx, &mut app, logical, vec![]);
        let f = draw(&ctx, &mut app, logical, vec![]);
        assert!((ctx.zoom_factor() - 1.15).abs() < 0.001);
        let f = click(&ctx, &mut app, logical, &f, "Aa 115%");
        let _ = click(&ctx, &mut app, logical, &f, "130% · Largest");
        let larger = physical / 1.30;
        let _ = draw(&ctx, &mut app, larger, vec![]);
        let f = draw(&ctx, &mut app, larger, vec![]);
        assert_eq!(store.load().unwrap(), Some(DisplaySize::Larger));
        let f = click(&ctx, &mut app, larger, &f, "Aa 130%");
        let _ = click(&ctx, &mut app, larger, &f, "Remember size on device");
        let f = menu_scroll_to_control(&ctx, &mut app, larger, "Forget remembered size");
        let _ = click(&ctx, &mut app, larger, &f, "Forget remembered size");
        assert_eq!(store.load().unwrap(), None);
        assert!(
            (ctx.zoom_factor() - 1.30).abs() < 0.001,
            "forget does not change current session"
        );
        // Close menu via Escape, retain active recovery and manual draft.
        let f = draw(
            &ctx,
            &mut app,
            larger,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(visible_text_pos(&f, "Connection controls", larger).is_some());
        assert_eq!(
            app.ping_ui.fixture_draft_values(),
            ("preserve in accessibility session", "71 72 73")
        );
        let _ = click(&ctx, &mut app, larger, &f, "Connection controls");
        assert!(app.tunnel_ui.blocks_quit());
        scroll_to_control(&ctx, &mut app, larger, "Disconnect");
        let ctx = egui::Context::default();
        let mut fresh = App::new_with_display_preference(
            &ctx,
            display_preference_ui::DisplayPreferenceUi::new(Some(store)),
        );
        let _ = draw(&ctx, &mut fresh, physical, vec![]);
        let _ = draw(&ctx, &mut fresh, physical, vec![]);
        assert!((ctx.zoom_factor() - 1.0).abs() < 0.001);
    }
    #[test]
    fn invalid_display_preference_falls_back_and_explicit_remember_does_not_erase_it() {
        use routerune_desktop_native::display_preference::{DisplaySize, DisplayStore};
        let root = std::env::temp_dir().join(format!(
            "routerune-native-invalid-display-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let store = DisplayStore::from_data_root(root.clone()).unwrap();
        store.remember(None, DisplaySize::Larger).unwrap();
        let path = root.join("cc.sidalikharef.RouteRune/display-preference-v1.json");
        let bad = br#"{"version":1,"scale_percent":170}"#;
        std::fs::write(&path, bad).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new_with_display_preference(
            &ctx,
            display_preference_ui::DisplayPreferenceUi::new(Some(store)),
        );
        let size = egui::vec2(390.0, 560.0);
        let _ = draw(&ctx, &mut app, size, vec![]);
        let f = draw(&ctx, &mut app, size, vec![]);
        assert!((ctx.zoom_factor() - 1.0).abs() < 0.001);
        let f = click(&ctx, &mut app, size, &f, "Aa 100%");
        let f = click(&ctx, &mut app, size, &f, "Remember size on device");
        assert!(text_pos(&f, "No saved display size").is_some());
        let _ = click(&ctx, &mut app, size, &f, "Remember current size");
        assert_eq!(std::fs::read(path).unwrap(), bad);
    }
}
