#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod connection_diagnostics_ui;
mod guided_capture_ui;
mod latency_journal_ui;
mod ping_ui;
mod relay_ui;
mod tunnel_ui;
use eframe::egui::{self, Color32, RichText, ViewportCommand};
use routerune_desktop_native::{Action, Plan};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

const MINT: Color32 = Color32::from_rgb(84, 246, 195);
const NAVY: Color32 = Color32::from_rgb(12, 20, 32);
const CARD: Color32 = Color32::from_rgb(20, 31, 46);
const PAPER: Color32 = Color32::from_rgb(235, 243, 251);
const ACCENT_LOW: Color32 = Color32::from_rgb(9, 43, 33);
const WARN: Color32 = Color32::from_rgb(250, 198, 113);
const MUTED: Color32 = Color32::from_rgb(158, 176, 197);
const SVG: &str = include_str!("../assets/logo.svg");
#[derive(PartialEq)]
enum Tab {
    Connect,
    Updates,
    Contact,
}
#[cfg_attr(not(feature = "tray"), allow(dead_code))]
enum Event {
    Plan(Result<Plan, String>),
    Release(Result<(), String>),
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
struct App {
    tab: Tab,
    relay_id: String,
    relay_ui: relay_ui::RelayUi,
    tunnel_ui: tunnel_ui::TunnelUi,
    ping_ui: ping_ui::PingUi,
    config: String,
    helper: PathBuf,
    release_origin: Option<String>,
    email: String,
    consent: bool,
    result: Option<Plan>,
    notice: String,
    release_notice: String,
    busy: bool,
    mail_busy: bool,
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
            relay_id: String::new(),
            relay_ui: relay_ui::RelayUi::default(),
            tunnel_ui: tunnel_ui::TunnelUi::default(),
            ping_ui: ping_ui::PingUi::default(),
            config: String::new(),
            helper: std::env::var_os("ROUTERUNE_HELPER")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("routerune")),
            release_origin: std::env::var("ROUTERUNE_RELEASE_URL").ok(),
            email: String::new(),
            consent: false,
            result: None,
            notice: String::new(),
            release_notice: String::new(),
            busy: false,
            mail_busy: false,
            tx,
            rx,
            tray_ready,
            tray_verified: false,
            logo,
            #[cfg(all(feature = "tray", target_os = "windows"))]
            _tray: tray,
        }
    }
    fn run_preview(&mut self, ctx: &egui::Context, action: Action) {
        if self.busy
            || !cfg!(target_os = "linux")
            || (action == Action::Connect && !self.relay_ui.can_preview_connect())
            || (action == Action::Disconnect && !self.relay_ui.can_preview_disconnect())
        {
            return;
        }
        let helper = self.helper.clone();
        let id = self.relay_id.clone();
        let config = PathBuf::from(&self.config);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.busy = true;
        self.notice = "Checking dry-run plan…".into();
        self.result = None;
        thread::spawn(move || {
            let result = routerune_desktop_native::preview(&helper, action, &id, Some(&config));
            notify(&ctx, &tx, Event::Plan(result));
        });
    }
    fn connect(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.tunnel_ui.render(ui, ctx);
        ui.collapsing("Latency comparison · manual", |ui| self.ping_ui.render(ui));
        ui.collapsing("Optional game route planning (dry run only)", |ui| {
            self.preview_route(ui, ctx)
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
        if self.relay_ui.render(
            ui,
            &mut self.relay_id,
            &mut self.config,
            self.busy,
            self.tunnel_ui.authorization_changes_locked(),
        ) {
            self.result = None;
            self.notice.clear();
        }
        if !cfg!(target_os = "linux") {
            ui.label(RichText::new("Game-specific route planning is unavailable on Windows. Personal WireGuard connection is separate.").color(MUTED));
            return;
        }
        let valid = routerune_desktop_native::valid_relay_id(&self.relay_id);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    valid && self.relay_ui.can_preview_connect() && !self.busy,
                    egui::Button::new("Preview connect"),
                )
                .clicked()
            {
                self.run_preview(ctx, Action::Connect)
            }
            if ui
                .add_enabled(
                    valid && self.relay_ui.can_preview_disconnect() && !self.busy,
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
            ui.label(format!("Plan only • {} steps", p.steps.len()));
            ui.label(format!("Namespace: {}", p.namespace));
            ui.label(format!("Interface: {}", p.interface));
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
        ui.add(egui::TextEdit::singleline(&mut self.email).hint_text("you@example.org"));
        ui.checkbox(&mut self.consent, "I consent to optional release emails.");
        let configured = self
            .release_origin
            .as_deref()
            .is_some_and(|origin| routerune_desktop_native::subscription_url(origin).is_ok());
        if configured {
            ui.label(
                RichText::new(format!(
                    "Release service: {}",
                    self.release_origin.as_deref().unwrap_or("")
                ))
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
            && !self.mail_busy;
        if ui
            .add_enabled(enabled, egui::Button::new("Request confirmation"))
            .clicked()
        {
            let origin = self.release_origin.clone().unwrap();
            let email = self.email.clone();
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            self.mail_busy = true;
            self.release_notice = "Sending opt-in request…".into();
            thread::spawn(move || {
                notify(
                    &ctx,
                    &tx,
                    Event::Release(routerune_desktop_native::subscribe(&origin, &email, true)),
                )
            });
        }
        if !self.release_notice.is_empty() {
            ui.label(RichText::new(&self.release_notice).small().color(MUTED));
        }
    }
    fn contact(ui: &mut egui::Ui) {
        ui.label(RichText::new("Contact RouteRune").strong().size(17.0));
        ui.label("Open-source software • Apache-2.0");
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
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Plan(res) => {
                    self.busy = false;
                    match res {
                        Ok(plan) => {
                            self.notice = "Dry-run only. No changes applied.".into();
                            self.result = Some(plan)
                        }
                        Err(err) => self.notice = err,
                    }
                }
                Event::Release(res) => {
                    self.mail_busy = false;
                    match res {
                        Ok(()) => {
                            self.email.clear();
                            self.consent = false;
                            self.release_notice="Request accepted. Check your email; not subscribed until confirmed.".into()
                        }
                        Err(err) => self.release_notice = err,
                    }
                }
                Event::Open => {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Event::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
                Event::TrayReady(ok) => {
                    self.tray_ready = ok;
                    if !ok {
                        self.tray_verified = false;
                    }
                }
            }
        }
        self.tunnel_ui.tick(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.tunnel_ui.blocks_quit() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            self.tab = Tab::Connect;
            self.tunnel_ui.quit_notice();
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(NAVY).inner_margin(14))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(logo) = &self.logo {
                        ui.add(egui::Image::new((logo.id(), egui::vec2(48.0, 48.0))));
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new("RouteRune").size(24.0).color(PAPER).strong());
                        ui.label(RichText::new("LOCAL-FIRST NETWORK TOOLS").size(10.0).color(MINT).strong());
                    });
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Connect, "Connect");
                    ui.selectable_value(&mut self.tab, Tab::Updates, "Subscribe");
                    ui.selectable_value(&mut self.tab, Tab::Contact, "Contact us");
                });
                ui.separator();
                let footer = if self.tray_ready { 88.0 } else { 49.0 };
                let height = (ui.available_height() - footer).max(80.0);
                egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(height).show(ui, |ui| {
                    match self.tab {
                        Tab::Connect => self.connect(ui, ctx),
                        Tab::Updates => self.updates(ui, ctx),
                        Tab::Contact => Self::contact(ui),
                    }
                });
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
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    ui.label(RichText::new("FREE · DEVELOPMENT PREVIEW").small().color(MUTED));
                });
            });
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
    let connect = MenuItem::with_id("connect", "Connect (not enabled)", false, None);
    let disconnect = MenuItem::with_id("disconnect", "Disconnect (not enabled)", false, None);
    let quit = MenuItem::with_id("quit", "Quit", true, None);
    menu.append_items(&[&status, &open, &connect, &disconnect, &quit])?;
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
fn main() -> eframe::Result<()> {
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
    eframe::run_native(
        "RouteRune",
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
    )
}
