use eframe::egui::{self, Color32, RichText};
use routerune_desktop_native::connection_diagnostics::{Diagnostics, Evidence, Readiness};
#[cfg(not(target_os = "windows"))]
use routerune_desktop_native::nm_tunnel as tunnel;
use routerune_desktop_native::nm_tunnel::{Discovery, Outcome, Profile, State};
use routerune_desktop_native::tunnel_status::{
    connect_readiness, needs_explicit_recovery, ConnectReadiness, Operation, Proof,
};
#[cfg(target_os = "windows")]
use routerune_desktop_native::win_tunnel as tunnel;
use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use crate::{ACCENT_LOW, CARD, MINT, MUTED, PAPER, WARN};

const CONNECT_PREFLIGHT_MAX_AGE_SECONDS: u64 = 300;

const SECONDARY_ACTION_FILL: Color32 = Color32::from_rgb(51, 68, 85);
const DISABLED_ACTION_FILL: Color32 = Color32::from_rgb(31, 43, 56);
const DISABLED_ACTION_STROKE: Color32 = Color32::from_rgb(72, 85, 100);

#[derive(Clone, Copy)]
enum ActionStyle {
    Connect,
    Disconnect,
    Verify,
}

/// The same existing semantic enablement controls both egui interaction and
/// appearance. A disabled action must never retain the enabled mint fill.
fn action_button(
    ui: &mut egui::Ui,
    label: &'static str,
    style: ActionStyle,
    enabled: bool,
) -> egui::Response {
    let (fill, text) = if enabled {
        match style {
            ActionStyle::Connect => (MINT, ACCENT_LOW),
            ActionStyle::Disconnect | ActionStyle::Verify => (SECONDARY_ACTION_FILL, PAPER),
        }
    } else {
        (DISABLED_ACTION_FILL, Color32::WHITE)
    };
    let wide = !matches!(style, ActionStyle::Verify);
    let label = RichText::new(label).color(text);
    let label = if wide {
        label.strong().size(15.0)
    } else {
        label
    };
    let mut button = egui::Button::new(label).fill(fill).corner_radius(8);
    if wide {
        button = button.min_size(egui::vec2(ui.available_width(), 42.0));
    }
    if !enabled {
        // Keep the disabled boundary and label readable after egui applies
        // its normal disabled fade; no hover/focus affordance is added.
        button = button.stroke(egui::Stroke::new(1.0_f32, DISABLED_ACTION_STROKE));
    }
    ui.add_enabled(enabled, button)
}

/// A local-only label shared by the selector, current selection and managed
/// card. NetworkManager can have multiple profiles with identical names;
/// expand a deterministic ID prefix only when a same-name row would otherwise
/// be ambiguous. The actual chosen ID and all readiness gates remain unchanged.
fn local_profile_label(profiles: &[Profile], profile: &Profile) -> String {
    let same_name: Vec<_> = profiles
        .iter()
        .filter(|other| {
            other.uuid != profile.uuid && other.name.eq_ignore_ascii_case(&profile.name)
        })
        .collect();
    if same_name.is_empty() {
        return profile.name.clone();
    }
    let full_len = profile.uuid.chars().count();
    for length in 8.min(full_len)..=full_len {
        let prefix: String = profile.uuid.chars().take(length).collect();
        if same_name
            .iter()
            .all(|other| !other.uuid.chars().take(length).eq(prefix.chars()))
        {
            return format!("{} · {}", profile.name, prefix);
        }
    }
    // Distinct real profile IDs are unique, including in the extremely rare
    // case where the full length is required for disambiguation.
    format!("{} · {}", profile.name, profile.uuid)
}

enum Event {
    Discovery(Result<Discovery, String>),
    Operation(Outcome, Operation),
}

#[derive(Clone, Copy, Default, PartialEq)]
enum RecoveryJump {
    #[default]
    None,
    Reset,
    Reveal {
        offset: f32,
        retries: u8,
    },
}

pub struct TunnelUi {
    discovery: Option<Discovery>,
    initial_scan_started: bool,
    chosen: Option<String>,
    owned: Option<String>,
    state: State,
    consent: bool,
    probe: bool,
    busy: bool,
    operation: Option<Operation>,
    notice: String,
    last_check: Instant,
    proof: Option<Proof>,
    diagnostics: Diagnostics,
    diagnostics_copied: bool,
    setup_guide: crate::local_setup_ui::SetupGuide,
    // One-shot navigation only; never a connection action.
    recovery_jump: RecoveryJump,
    #[cfg(test)]
    action_capture: Option<Vec<Operation>>,
    #[cfg(all(test, not(feature = "tray")))]
    recovery_button_id: Option<egui::Id>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}
impl Default for TunnelUi {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            discovery: None,
            initial_scan_started: false,
            chosen: None,
            owned: None,
            state: State::Disconnected,
            consent: false,
            probe: false,
            busy: false,
            operation: None,
            notice: String::new(),
            last_check: Instant::now(),
            proof: None,
            diagnostics: Diagnostics::default(),
            diagnostics_copied: false,
            setup_guide: crate::local_setup_ui::SetupGuide::default(),
            recovery_jump: RecoveryJump::None,
            #[cfg(test)]
            action_capture: None,
            #[cfg(all(test, not(feature = "tray")))]
            recovery_button_id: None,
            tx,
            rx,
        }
    }
}
impl TunnelUi {
    /// Replacement or revocation of previously imported planner authorization
    /// is blocked while OS state is unknown, transitioning or active.
    pub fn authorization_changes_locked(&self) -> bool {
        self.authorization_changes_locked_at(Instant::now())
    }
    fn authorization_changes_locked_at(&self, now: Instant) -> bool {
        cfg!(any(target_os = "linux", target_os = "windows"))
            && (self.busy
                || self.owned.is_some()
                || self.discovery.as_ref().is_none_or(|d| d.conflicting_tunnel)
                || !self.diagnostics.recent_non_conflicting_scan(now, 60))
    }
    pub fn blocks_quit(&self) -> bool {
        self.owned.is_some()
    }

    pub(crate) fn recovery_scroll_offset(&self) -> Option<f32> {
        self.owned.as_ref()?;
        match self.recovery_jump {
            RecoveryJump::None => None,
            RecoveryJump::Reset => Some(0.0),
            RecoveryJump::Reveal { offset, .. } => Some(offset),
        }
    }

    pub(crate) fn request_recovery_jump(&mut self) {
        if self.owned.is_some() {
            self.recovery_jump = RecoveryJump::Reset;
        }
    }

    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_ready_session(&mut self) {
        self.initial_scan_started = true;
        let discovery = Discovery {
            profiles: vec![routerune_desktop_native::nm_tunnel::Profile {
                uuid: "synthetic-fixture".into(),
                name: "Synthetic profile".into(),
            }],
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        self.diagnostics
            .finished_scan(Some(&discovery), Instant::now());
        self.discovery = Some(discovery);
        self.chosen = Some("synthetic-fixture".into());
        self.consent = true;
        self.probe = true;
    }
    #[cfg(all(test, not(feature = "tray"), target_os = "linux"))]
    pub(crate) fn fixture_gallery_ready(&mut self) {
        self.fixture_ready_session();
        self.consent = false;
        self.probe = false;
    }

    #[cfg(all(test, not(feature = "tray"), target_os = "linux"))]
    pub(crate) fn fixture_gallery_authorized(&mut self) {
        self.fixture_ready_session();
        self.probe = false;
    }

    #[cfg(all(test, not(feature = "tray"), target_os = "linux"))]
    pub(crate) fn fixture_gallery_busy(&mut self) {
        self.fixture_uncertain_session();
        self.busy = true;
        self.operation = Some(Operation::Disconnect);
    }

    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_readiness(&self) -> (bool, bool, bool) {
        (self.can_connect(), self.consent, self.probe)
    }

    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_uncertain_session(&mut self) {
        self.initial_scan_started = true;
        self.owned = Some("synthetic-fixture".into());
        self.state = State::Unknown;
        self.request_recovery_jump();
    }

    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_recovery_idle(&self) -> bool {
        self.owned.is_some()
            && self.state == State::Unknown
            && !self.busy
            && self.operation.is_none()
            && self.recovery_jump == RecoveryJump::None
    }

    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_recovery_focus(&self, ctx: &egui::Context) -> bool {
        self.recovery_button_id
            .is_some_and(|id| ctx.memory(|m| m.has_focus(id)))
    }

    pub fn quit_notice(&mut self) {
        self.notice = "Disconnect the active or uncertain RouteRune profile before quitting. Use system network settings if needed.".into();
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.busy || self.owned.is_some() {
            return;
        }
        self.initial_scan_started = true;
        self.diagnostics.begin_scan(Instant::now());
        self.busy = true;
        self.discovery = None;
        self.consent = false;
        self.probe = false;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(Event::Discovery(tunnel::discover()));
            ctx.request_repaint();
        });
    }

    fn preflight_fresh_at(&self, now: Instant) -> bool {
        self.diagnostics
            .recent_non_conflicting_scan(now, CONNECT_PREFLIGHT_MAX_AGE_SECONDS)
    }
    fn connect_readiness_at(&self, now: Instant) -> ConnectReadiness {
        connect_readiness(
            self.discovery.as_ref(),
            self.chosen.as_deref(),
            self.consent,
            self.busy,
            self.owned.is_some(),
            self.preflight_fresh_at(now),
        )
    }
    fn can_connect_at(&self, now: Instant) -> bool {
        self.connect_readiness_at(now).enabled()
    }
    fn can_connect(&self) -> bool {
        self.can_connect_at(Instant::now())
    }
    fn expire_preflight_at(&mut self, now: Instant) {
        if self.owned.is_none() && !self.preflight_fresh_at(now) {
            if (self.consent || self.probe)
                && self
                    .discovery
                    .as_ref()
                    .is_some_and(|d| !d.conflicting_tunnel)
            {
                self.notice =
                    "Local profile inspection expired. Refresh and authorize again.".into();
            }
            self.consent = false;
            self.probe = false;
        }
    }

    fn start(&mut self, ctx: &egui::Context, action: Operation) {
        #[cfg(test)]
        if let Some(capture) = &mut self.action_capture {
            // Pointer/keyboard UI tests can observe attempts without ever
            // executing real profile operations, including regressions.
            capture.push(action);
            return;
        }
        if self.busy {
            return;
        }
        let id = if action == Operation::Connect {
            if !self.can_connect() {
                return;
            }
            let Some(id) = self.chosen.clone() else {
                return;
            };
            self.owned = Some(id.clone());
            self.request_recovery_jump();
            ctx.request_repaint();
            self.proof = None;
            id
        } else {
            let Some(id) = self.owned.clone() else {
                return;
            };
            id
        };
        self.busy = true;
        self.operation = Some(action);
        self.diagnostics.requested(action, Instant::now());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let probe = self.probe;
        if action != Operation::Poll {
            self.notice = match action {
                Operation::Connect => "Activating your selected profile…",
                Operation::Disconnect => "Confirming deactivation…",
                Operation::Verify if cfg!(target_os = "windows") => "Checking kernel handshake…",
                Operation::Verify => "Checking bound IPv4 HTTPS…",
                Operation::Poll => unreachable!(),
            }
            .into();
            self.proof = None;
            self.diagnostics.evidence(Evidence::None, Instant::now());
        }
        thread::spawn(move || {
            let result = match action {
                Operation::Connect => tunnel::connect(&id, probe),
                Operation::Disconnect => tunnel::disconnect(&id),
                Operation::Verify => tunnel::verify(&id),
                Operation::Poll => tunnel::status(&id),
            };
            let _ = tx.send(Event::Operation(result, action));
            ctx.request_repaint();
        });
    }

    fn profile_label(&self, id: &str) -> String {
        self.discovery
            .as_ref()
            .and_then(|d| {
                d.profiles
                    .iter()
                    .find(|p| p.uuid == id)
                    .map(|p| local_profile_label(&d.profiles, p))
            })
            .unwrap_or_else(|| "Selected profile".into())
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        if cfg!(any(target_os = "linux", target_os = "windows")) && !self.initial_scan_started {
            // Read-only discovery on launch, not a connection or network probe.
            self.refresh(ctx);
        }
        while let Ok(event) = self.rx.try_recv() {
            self.busy = false;
            self.operation = None;
            match event {
                Event::Discovery(Ok(discovery)) => {
                    self.consent = false;
                    self.probe = false;
                    self.diagnostics
                        .finished_scan(Some(&discovery), Instant::now());
                    self.chosen = self
                        .chosen
                        .take()
                        .filter(|id| discovery.profiles.iter().any(|p| &p.uuid == id));
                    if self.chosen.is_none() && discovery.profiles.len() == 1 {
                        self.chosen = Some(discovery.profiles[0].uuid.clone());
                    }
                    if self.notice.is_empty() || self.notice == "Scanning local profiles…" {
                        self.notice = if discovery.conflicting_tunnel {
                            "Another tunnel is active or transitioning. RouteRune will not take it over.".into()
                        } else if discovery.profiles.is_empty() {
                            "No eligible local WireGuard profile is configured.".into()
                        } else {
                            "Choose your own dedicated profile and confirm routing scope.".into()
                        };
                    }
                    self.discovery = Some(discovery);
                }
                Event::Discovery(Err(e)) => {
                    self.diagnostics.finished_scan(None, Instant::now());
                    self.discovery = None;
                    self.chosen = None;
                    self.consent = false;
                    self.probe = false;
                    self.notice = format!("Local profile inspection unavailable. {e}");
                }
                Event::Operation(result, action) => {
                    self.last_check = Instant::now();
                    let explicit_recovery =
                        needs_explicit_recovery(&self.state, &result.state, action);
                    self.diagnostics.observed(
                        action,
                        &result.state,
                        explicit_recovery,
                        self.last_check,
                    );
                    if explicit_recovery {
                        self.notice = "System reports inactive. Click Disconnect to confirm recovery before continuing.".into();
                        continue;
                    }
                    match &result.state {
                        State::Disconnected => {
                            self.owned = None;
                            self.recovery_jump = RecoveryJump::None;
                            self.proof = None;
                            self.consent = false;
                            self.probe = false;
                        }
                        State::TrafficVerified(dev) | State::HandshakeVerified(dev) => {
                            self.proof = Some(Proof {
                                interface: dev.clone(),
                                at: Instant::now(),
                                handshake: matches!(&result.state, State::HandshakeVerified(_)),
                            });
                        }
                        State::Active(dev) => {
                            if self.proof.as_ref().is_some_and(|p| p.interface != *dev) {
                                self.proof = None;
                            }
                        }
                        State::Unknown => self.proof = None,
                    }
                    if action != Operation::Poll
                        || !matches!(&result.state, State::Active(_))
                        || matches!(&self.state, State::Unknown)
                    {
                        self.notice = result.message;
                    }
                    self.state = result.state;
                    if self.owned.is_none() {
                        // Recheck the current inventory after a failed or
                        // ended session. Do not reuse stale preflight evidence.
                        self.refresh(ctx);
                    }
                }
            }
        }
        let now = Instant::now();
        self.expire_preflight_at(now);
        if self.owned.is_none() && self.preflight_fresh_at(now) {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        self.diagnostics.evidence(
            Evidence::from_observed(&self.state, self.proof.as_ref(), now),
            now,
        );
        if self.owned.is_some() {
            let cadence = Duration::from_secs(if cfg!(target_os = "windows") { 15 } else { 5 });
            if !self.busy && self.last_check.elapsed() >= cadence {
                self.start(ctx, Operation::Poll);
            }
            ctx.request_repaint_after(cadence);
        }
    }

    fn readiness_at(&self, now: Instant) -> Readiness {
        Readiness {
            managed: self.owned.is_some(),
            selected: self.chosen.as_ref().is_some_and(|id| {
                self.discovery
                    .as_ref()
                    .is_some_and(|d| d.profiles.iter().any(|p| &p.uuid == id))
            }),
            consent: self.consent,
            connect_readiness: self.connect_readiness_at(now),
            operation: self.operation,
            evidence: Evidence::from_observed(&self.state, self.proof.as_ref(), now),
        }
    }
    pub(crate) fn support_context_at(&self, now: Instant) -> (&Diagnostics, Readiness) {
        (&self.diagnostics, self.readiness_at(now))
    }
    pub fn render(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !cfg!(any(target_os = "linux", target_os = "windows")) {
            ui.label("Live connection is unavailable on this platform.");
            return;
        }
        let (status, color) = match self.operation {
            Some(Operation::Connect) => ("ACTIVATING", MINT),
            Some(Operation::Disconnect) => ("DISCONNECTING", MINT),
            Some(Operation::Verify) => ("VERIFYING", MINT),
            Some(Operation::Poll) if self.owned.is_some() => ("CHECKING PROFILE", MUTED),
            _ if self.owned.is_some() => match self.state {
                State::Disconnected => ("ACTIVATION PENDING", WARN),
                State::Active(_) | State::TrafficVerified(_) | State::HandshakeVerified(_) => {
                    ("PROFILE ACTIVE", MINT)
                }
                State::Unknown => ("RECOVERY REQUIRED", WARN),
            },
            _ if self.busy => ("LOOKING FOR PROFILES", MUTED),
            _ => match &self.discovery {
                Some(d) if d.conflicting_tunnel => ("OTHER TUNNEL ACTIVE", WARN),
                Some(d) if d.profiles.is_empty() && d.excluded_profiles > 0 => {
                    ("PROFILE NEEDS SETUP", WARN)
                }
                Some(d) if d.profiles.is_empty() => ("SETUP REQUIRED", WARN),
                Some(_) if !self.preflight_fresh_at(Instant::now()) => {
                    ("PROFILE INSPECTION EXPIRED", WARN)
                }
                Some(_) => ("NOT CONNECTED BY ROUTERUNE", MUTED),
                None => ("STATUS UNAVAILABLE", WARN),
            },
        };

        egui::Frame::new()
            .fill(CARD)
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(39, 58, 76)))
            .inner_margin(16)
            .corner_radius(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("•").color(color));
                    ui.label(RichText::new(status).size(11.5).strong().color(color));
                    if self.busy {
                        ui.spinner();
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(if self.owned.is_some() {
                        "Your connection"
                    } else {
                        "Your route, your control."
                    })
                    .size(21.0)
                    .strong()
                    .color(PAPER),
                );
                ui.label(
                    RichText::new("Personal WireGuard test · may route all device traffic.")
                        .small()
                        .color(MUTED),
                );
                ui.add_space(8.0);
                if self.owned.is_none() {
                    self.setup(ui, ctx);
                } else {
                    self.managed(ui, ctx);
                }
                if !self.notice.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&self.notice).small().color(MUTED));
                }
            });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("•").color(MINT).small());
            ui.label(RichText::new("No account required").small().color(MUTED));
            ui.label(RichText::new("·").color(MUTED));
            ui.label(RichText::new("No hosted relays yet").small().color(MUTED));
        });
        let now = Instant::now();
        let readiness = self.readiness_at(now);
        crate::connection_diagnostics_ui::panel(
            ui,
            &mut self.diagnostics,
            readiness,
            now,
            &mut self.diagnostics_copied,
        );
    }

    fn setup(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let profile_controls = ui
            .horizontal_wrapped(|ui| {
                let heading = ui.add(
                    egui::Label::new(RichText::new("LOCAL PROFILE").small().strong().color(MUTED))
                        .sense(egui::Sense::focusable_noninteractive()),
                );
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Refresh"))
                    .clicked()
                {
                    self.notice = "Scanning local profiles…".into();
                    self.refresh(ctx);
                }
                heading
            })
            .inner;
        let preflight_fresh = self.preflight_fresh_at(Instant::now());
        if let Some(d) = &self.discovery {
            ui.label(
                RichText::new(format!(
                    "{} eligible manual-start profile(s)",
                    d.profiles.len()
                ))
                .small()
                .color(MUTED),
            );
            if d.excluded_profiles > 0 {
                let advice = if cfg!(target_os = "windows") {
                    "Only dedicated manual-start official WireGuard services are eligible."
                } else {
                    "Autoconnect must be disabled for your dedicated profile."
                };
                ui.label(
                    RichText::new(format!(
                        "{} profile(s) excluded. {}",
                        d.excluded_profiles, advice
                    ))
                    .small()
                    .color(WARN),
                );
            }
            if !d.profiles.is_empty() {
                let old = self.chosen.clone();
                let label = self
                    .chosen
                    .as_deref()
                    .map(|id| self.profile_label(id))
                    .unwrap_or_else(|| "Choose a profile".into());
                ui.add_enabled_ui(
                    !self.busy && !d.conflicting_tunnel && preflight_fresh,
                    |ui| {
                        let width = ui.available_width().max(80.0) - 24.0;
                        egui::ComboBox::from_id_salt("local-wg-profile")
                            .width(width)
                            .wrap()
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                // A long collision-resistant suffix must be
                                // readable in the compact window, not widen
                                // the popup or hide its distinguishing end.
                                ui.set_max_width(width.max(80.0));
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                for p in &d.profiles {
                                    ui.selectable_value(
                                        &mut self.chosen,
                                        Some(p.uuid.clone()),
                                        local_profile_label(&d.profiles, p),
                                    );
                                }
                            });
                    },
                );
                if old != self.chosen {
                    self.consent = false;
                    self.probe = false;
                }
                ui.add_enabled_ui(
                    !self.busy && !d.conflicting_tunnel && preflight_fresh,
                    |ui| {
                        ui.checkbox(
                            &mut self.consent,
                            "I authorize this profile and accept system-wide routing changes.",
                        );
                        ui.checkbox(
                            &mut self.probe,
                            if cfg!(target_os = "windows") {
                                "Check handshake after activation (no external probe)."
                            } else {
                                "Optional bound IPv4 HTTPS check via Proton ip.me."
                            },
                        );
                    },
                );
            }
        }
        let readiness = self.connect_readiness_at(Instant::now());
        if action_button(ui, "Connect", ActionStyle::Connect, readiness.enabled()).clicked() {
            self.start(ctx, Operation::Connect);
        }
        // Re-evaluate after any input or operation in this frame; never claim
        // success on the basis of an enabled button.
        let readiness = self.connect_readiness_at(Instant::now());
        ui.label(RichText::new("NEXT STEP").small().strong().color(MUTED));
        ui.label(
            RichText::new(readiness.guidance())
                .small()
                .color(if readiness.enabled() { MINT } else { WARN }),
        );
        ui.add_space(4.0);
        if self.owned.is_some() {
            // Once activation is requested the managed controls take over;
            // the guide never competes with recovery.
            return;
        }
        let needs_setup = self
            .discovery
            .as_ref()
            .is_none_or(|d| d.profiles.is_empty());
        let platform = crate::local_setup_ui::Platform::current();
        let readiness = self.connect_readiness_at(Instant::now());
        let jump = if needs_setup {
            ui.label(RichText::new("Get ready to connect").strong().color(PAPER));
            self.setup_guide.render(ui, platform, readiness)
        } else {
            ui.collapsing("First-time setup", |ui| {
                self.setup_guide.render(ui, platform, readiness)
            })
            .body_returned
            .unwrap_or(false)
        };
        if jump {
            profile_controls.request_focus();
            profile_controls.scroll_to_me_animation(
                Some(egui::Align::TOP),
                egui::style::ScrollAnimation::none(),
            );
        }
    }

    fn managed(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(id) = &self.owned {
            ui.label(RichText::new(self.profile_label(id)).strong());
        }
        let active = match &self.state {
            State::Active(device)
            | State::TrafficVerified(device)
            | State::HandshakeVerified(device) => Some(device.as_str()),
            _ => None,
        };
        let can_verify = active.is_some();
        if let Some((proof, device)) = self.proof.as_ref().zip(active) {
            let recent = proof.recent(device, Instant::now());
            ui.label(
                RichText::new(format!(
                    "{} {} check {}s ago",
                    if recent {
                        "Last successful"
                    } else {
                        "Historical"
                    },
                    if proof.handshake {
                        "kernel handshake"
                    } else {
                        "bound IPv4 HTTPS"
                    },
                    proof.at.elapsed().as_secs()
                ))
                .color(if recent { MINT } else { MUTED })
                .small(),
            );
            if !recent {
                ui.label(
                    RichText::new("Evidence expired; verify again if needed.")
                        .small()
                        .color(WARN),
                );
            }
        } else {
            ui.label(
                RichText::new("No current traffic evidence.")
                    .small()
                    .color(MUTED),
            );
        }
        if self.operation != Some(Operation::Connect) {
            ui.label(
                RichText::new(format!(
                    "Last state observation {}s ago",
                    self.last_check.elapsed().as_secs()
                ))
                .small()
                .color(MUTED),
            );
        }
        ui.add_space(5.0);
        let disconnect = action_button(ui, "Disconnect", ActionStyle::Disconnect, !self.busy);
        #[cfg(all(test, not(feature = "tray")))]
        {
            self.recovery_button_id = Some(disconnect.id);
        }
        if disconnect.clicked() {
            self.start(ctx, Operation::Disconnect);
        }
        match self.recovery_jump {
            RecoveryJump::Reset => {
                // The parent laid out this pass at offset zero. Record the
                // real button's center relative to the visible content clip.
                let offset = (disconnect.rect.center().y - ui.clip_rect().center().y).max(0.0);
                self.recovery_jump = RecoveryJump::Reveal { offset, retries: 3 };
                ctx.request_repaint();
            }
            RecoveryJump::Reveal { offset, retries } => {
                let clip = ui.clip_rect().intersect(ctx.screen_rect());
                if !clip.contains(disconnect.rect.center()) && retries > 0 {
                    // First-pass DPI/layout changes may invalidate the initial
                    // geometry. Correct against the actual viewport, bounded
                    // to three passes; never lock the user's normal scrolling.
                    let offset = (offset + disconnect.rect.center().y - clip.center().y).max(0.0);
                    self.recovery_jump = RecoveryJump::Reveal {
                        offset,
                        retries: retries - 1,
                    };
                    ctx.request_repaint();
                } else {
                    self.recovery_jump = RecoveryJump::None;
                    if !self.busy {
                        disconnect.request_focus();
                    }
                }
            }
            RecoveryJump::None => {}
        }
        if action_button(
            ui,
            if cfg!(target_os = "windows") {
                "Check handshake"
            } else {
                "Verify via Proton ip.me"
            },
            ActionStyle::Verify,
            !self.busy && can_verify,
        )
        .on_hover_text(if cfg!(target_os = "windows") {
            "Reads latest handshake timestamp; no traffic generated."
        } else {
            "Sends an HTTPS request bound to the selected tunnel interface."
        })
        .clicked()
        {
            self.start(ctx, Operation::Verify);
        }
        ui.label(RichText::new("No game latency, kill-switch, DNS or IPv6 leak protection claim. If the app is killed, disconnect using your OS.").small().color(MUTED));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted_text(ui: &mut TunnelUi, width: f32) -> String {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 720.0),
            )),
            ..Default::default()
        };
        // First frame builds font layout; second validates the actual
        // native render path. No tick, network command or event is run.
        let _ = ctx.run(input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |frame| ui.render(frame, ctx));
        });
        input.time = Some(0.2);
        let frame = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |frame| ui.render(frame, ctx));
        });
        fn collect(shape: &egui::Shape, out: &mut String) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push_str(t.galley.text());
                    out.push('\n');
                }
                egui::Shape::Vec(items) => {
                    for item in items {
                        collect(item, out);
                    }
                }
                _ => {}
            }
        }
        let mut text = String::new();
        for item in frame.shapes {
            collect(&item.shape, &mut text);
        }
        text
    }

    #[test]
    fn duplicate_name_labels_expand_only_as_far_as_needed_and_unique_names_stay_simple() {
        let profiles = vec![
            Profile {
                name: "Private profile".into(),
                uuid: "12345678-aaaa-4000-8000-000000000001".into(),
            },
            Profile {
                name: "Private profile".into(),
                uuid: "12345678-aaab-4000-8000-000000000002".into(),
            },
            Profile {
                name: "private profile".into(),
                uuid: "87654321-aaaa-4000-8000-000000000003".into(),
            },
            Profile {
                name: "Unique profile".into(),
                uuid: "12345678-aaab-4000-8000-000000000004".into(),
            },
        ];
        let labels: Vec<_> = profiles
            .iter()
            .map(|p| local_profile_label(&profiles, p))
            .collect();
        assert_eq!(
            labels,
            [
                "Private profile · 12345678-aaaa",
                "Private profile · 12345678-aaab",
                "private profile · 87654321",
                "Unique profile",
            ]
        );
        let reversed: Vec<_> = profiles.iter().cloned().rev().collect();
        for (profile, label) in profiles.iter().zip(labels) {
            assert_eq!(local_profile_label(&reversed, profile), label);
        }
        let almost_same = [
            Profile {
                name: "Same".into(),
                uuid: "12345678-aaaa-4000-8000-000000000001".into(),
            },
            Profile {
                name: "Same".into(),
                uuid: "12345678-aaaa-4000-8000-000000000002".into(),
            },
        ];
        for profile in &almost_same {
            assert_eq!(
                local_profile_label(&almost_same, profile),
                format!("Same · {}", profile.uuid)
            );
        }
    }

    #[cfg(not(feature = "tray"))]
    #[test]
    fn duplicate_profile_pointer_selection_resets_consent_and_managed_label_remains_exact() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        let mut tunnel = TunnelUi {
            action_capture: Some(Vec::new()),
            ..Default::default()
        };
        tunnel.fixture_ready_session();
        let ids = [
            "12345678-aaaa-4000-8000-000000000001",
            "12345678-aaab-4000-8000-000000000002",
            "98765432-aaaa-4000-8000-000000000003",
        ];
        let labels = [
            "Private demo · 12345678-aaaa",
            "Private demo · 12345678-aaab",
            "Other profile",
        ];
        let discovery = Discovery {
            profiles: ids
                .iter()
                .enumerate()
                .map(|(i, id)| Profile {
                    uuid: (*id).into(),
                    name: if i < 2 {
                        "Private demo"
                    } else {
                        "Other profile"
                    }
                    .into(),
                })
                .collect(),
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        tunnel.discovery = Some(discovery.clone());
        tunnel.chosen = Some(ids[0].into());
        tunnel
            .diagnostics
            .finished_scan(Some(&discovery), Instant::now());
        assert_eq!(tunnel.fixture_readiness(), (true, true, true));

        fn render(
            ctx: &egui::Context,
            tunnel: &mut TunnelUi,
            events: Vec<egui::Event>,
        ) -> egui::FullOutput {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(540.0, 720.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| tunnel.render(ui, ctx));
                },
            )
        }
        fn position(frame: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
            fn find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == wanted => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    egui::Shape::Vec(items) => items.iter().find_map(|item| find(item, wanted)),
                    _ => None,
                }
            }
            frame
                .shapes
                .iter()
                .find_map(|s| find(&s.shape, wanted).filter(|p| s.clip_rect.contains(*p)))
        }
        fn click(ctx: &egui::Context, tunnel: &mut TunnelUi, at: egui::Pos2) -> egui::FullOutput {
            let pointer = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = render(
                ctx,
                tunnel,
                vec![egui::Event::PointerMoved(at), pointer(true)],
            );
            let _ = render(ctx, tunnel, vec![pointer(false)]);
            render(ctx, tunnel, vec![])
        }
        let _ = render(&ctx, &mut tunnel, vec![]);
        let frame = render(&ctx, &mut tunnel, vec![]);
        assert!(position(&frame, labels[1]).is_none());
        let frame = click(&ctx, &mut tunnel, position(&frame, labels[0]).unwrap());
        for label in labels {
            assert!(
                position(&frame, label).is_some(),
                "Missing selector row {label}"
            );
        }
        let frame = click(&ctx, &mut tunnel, position(&frame, labels[1]).unwrap());
        assert_eq!(tunnel.chosen.as_deref(), Some(ids[1]));
        assert_eq!(tunnel.fixture_readiness(), (false, false, false));
        assert!(position(&frame, labels[1]).is_some());
        assert!(position(&frame, labels[0]).is_none());
        assert!(tunnel.action_capture.as_ref().unwrap().is_empty());

        // The managed card uses the very same local label for the exact
        // selected identity, without needing to start any profile.
        tunnel.owned = tunnel.chosen.clone();
        tunnel.state = State::Unknown;
        let frame = render(&ctx, &mut tunnel, vec![]);
        assert!(position(&frame, labels[1]).is_some());
        assert!(position(&frame, "Disconnect").is_some());
        let now = Instant::now();
        let diagnostics = tunnel
            .diagnostics
            .redacted_report(tunnel.readiness_at(now), now);
        for private in ids.iter().copied().chain([
            "Private demo",
            "12345678-aaaa",
            "12345678-aaab",
            "Other profile",
        ]) {
            assert!(!diagnostics.contains(private));
        }
        assert!(tunnel.action_capture.as_ref().unwrap().is_empty());
        assert!(tunnel.blocks_quit());
    }

    #[cfg(not(feature = "tray"))]
    #[test]
    fn complete_duplicate_id_stays_visible_in_narrow_wrapped_selection() {
        let ctx = egui::Context::default();
        let mut tunnel = TunnelUi::default();
        tunnel.fixture_ready_session();
        let profiles = [
            Profile {
                name: "Same long dedicated profile name".into(),
                uuid: "12345678-aaaa-4000-8000-000000000001".into(),
            },
            Profile {
                name: "Same long dedicated profile name".into(),
                uuid: "12345678-aaaa-4000-8000-000000000002".into(),
            },
        ];
        let labels = profiles
            .iter()
            .map(|p| local_profile_label(&profiles, p))
            .collect::<Vec<_>>();
        tunnel.chosen = Some(profiles[0].uuid.clone());
        tunnel.discovery = Some(Discovery {
            profiles: profiles.to_vec(),
            conflicting_tunnel: false,
            excluded_profiles: 0,
        });
        let width = 340.0 / 1.30;
        let draw = |tunnel: &mut TunnelUi, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 720.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| tunnel.render(ui, ctx));
                },
            )
        };
        fn text<'a>(shape: &'a egui::Shape, wanted: &str) -> Option<&'a egui::epaint::TextShape> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == wanted => Some(t),
                egui::Shape::Vec(items) => items.iter().find_map(|item| text(item, wanted)),
                _ => None,
            }
        }
        let check = |frame: &egui::FullOutput, label: &str| {
            let rendered = frame
                .shapes
                .iter()
                .find_map(|s| text(&s.shape, label))
                .expect("complete profile label");
            let bounds = rendered.visual_bounding_rect();
            assert!(rendered.galley.rows.len() > 1, "long label should wrap");
            assert!(
                bounds.min.x >= 0.0 && bounds.max.x <= width + 1.0,
                "wrapped label outside viewport: {bounds:?}"
            );
            rendered.pos + rendered.galley.rect.center().to_vec2()
        };
        let _ = draw(&mut tunnel, vec![]);
        let frame = draw(&mut tunnel, vec![]);
        let at = check(&frame, &labels[0]);
        let pointer = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = draw(
            &mut tunnel,
            vec![egui::Event::PointerMoved(at), pointer(true)],
        );
        let _ = draw(&mut tunnel, vec![pointer(false)]);
        let frame = draw(&mut tunnel, vec![]);
        for label in labels {
            check(&frame, &label);
        }
    }

    #[cfg(not(feature = "tray"))]
    #[test]
    fn actual_action_style_and_pointer_follow_existing_readiness() {
        fn draw(
            ctx: &egui::Context,
            tunnel: &mut TunnelUi,
            events: Vec<egui::Event>,
        ) -> egui::FullOutput {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(540.0, 720.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| tunnel.render(ui, ctx));
                },
            )
        }
        fn button(frame: &egui::FullOutput, label: &str) -> (egui::Pos2, Color32, Color32) {
            fn collect<'a>(shape: &'a egui::Shape, shapes: &mut Vec<&'a egui::Shape>) {
                match shape {
                    egui::Shape::Vec(items) => {
                        for item in items {
                            collect(item, shapes);
                        }
                    }
                    _ => shapes.push(shape),
                }
            }
            let mut shapes = Vec::new();
            for shape in &frame.shapes {
                collect(&shape.shape, &mut shapes);
            }
            let (label_pos, label_color) = shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        let color = text
                            .override_text_color
                            .or_else(|| {
                                text.galley
                                    .rows
                                    .iter()
                                    .flat_map(|row| &row.visuals.mesh.vertices)
                                    .find(|vertex| {
                                        vertex.color != Color32::PLACEHOLDER
                                            && vertex.color != Color32::TRANSPARENT
                                    })
                                    .map(|vertex| vertex.color)
                            })
                            .unwrap_or(text.fallback_color);
                        Some((text.pos + text.galley.rect.center().to_vec2(), color))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing action {label}"));
            let fill = shapes
                .iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Rect(rect)
                        if rect.rect.contains(label_pos) && rect.fill != Color32::TRANSPARENT =>
                    {
                        Some((rect.rect.area(), rect.fill))
                    }
                    _ => None,
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .expect("button fill")
                .1;
            (label_pos, fill, label_color)
        }
        fn contrast(a: Color32, b: Color32) -> f32 {
            let luminance = |c: Color32| {
                let linear = |channel: u8| {
                    let v = f32::from(channel) / 255.0;
                    if v <= 0.04045 {
                        v / 12.92
                    } else {
                        ((v + 0.055) / 1.055).powf(2.4)
                    }
                };
                0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
            };
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }
        fn click(ctx: &egui::Context, tunnel: &mut TunnelUi, at: egui::Pos2) {
            let pointer = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = draw(
                ctx,
                tunnel,
                vec![egui::Event::PointerMoved(at), pointer(true)],
            );
            let _ = draw(ctx, tunnel, vec![pointer(false)]);
        }
        fn context() -> egui::Context {
            let ctx = egui::Context::default();
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = crate::NAVY;
            ctx.set_visuals(visuals);
            ctx
        }
        let verify = if cfg!(target_os = "windows") {
            "Check handshake"
        } else {
            "Verify via Proton ip.me"
        };
        let connected = [
            ("Disconnect", Operation::Disconnect),
            (verify, Operation::Verify),
        ];
        for consent in [false, true] {
            let ctx = context();
            let mut tunnel = TunnelUi::default();
            tunnel.fixture_ready_session();
            tunnel.consent = consent;
            tunnel.probe = false;
            tunnel.action_capture = Some(Vec::new());
            let _ = draw(&ctx, &mut tunnel, vec![]);
            let frame = draw(&ctx, &mut tunnel, vec![]);
            let (pos, fill, ink) = button(&frame, "Connect");
            assert!(
                contrast(fill, ink) >= 4.5,
                "Connect contrast: {fill:?} / {ink:?}"
            );
            assert_eq!(tunnel.can_connect(), consent);
            if consent {
                assert_eq!(fill, MINT);
            } else {
                assert!(
                    fill.b() >= fill.g() && fill.g() >= fill.r(),
                    "disabled Connect retained bright mint: {fill:?}"
                );
                assert_ne!(fill, MINT);
            }
            click(&ctx, &mut tunnel, pos);
            assert_eq!(
                tunnel.action_capture.as_deref().unwrap(),
                if consent {
                    &[Operation::Connect][..]
                } else {
                    &[]
                }
            );
        }
        for (busy, active) in [(true, false), (false, false), (false, true)] {
            let ctx = context();
            let mut tunnel = TunnelUi::default();
            tunnel.fixture_uncertain_session();
            tunnel.recovery_jump = RecoveryJump::None;
            tunnel.busy = busy;
            tunnel.operation = busy.then_some(Operation::Disconnect);
            if active {
                tunnel.state = State::Active("synthetic-interface".into());
            }
            tunnel.action_capture = Some(Vec::new());
            let _ = draw(&ctx, &mut tunnel, vec![]);
            for (label, operation) in connected {
                let frame = draw(&ctx, &mut tunnel, vec![]);
                let (pos, fill, ink) = button(&frame, label);
                assert!(
                    contrast(fill, ink) >= 4.5,
                    "{label} contrast: {fill:?} / {ink:?}"
                );
                let enabled = !busy && (operation == Operation::Disconnect || active);
                if enabled {
                    assert_eq!(fill, SECONDARY_ACTION_FILL);
                } else {
                    assert_ne!(fill, SECONDARY_ACTION_FILL);
                    assert!(fill.b() >= fill.g() && fill.g() >= fill.r());
                }
                click(&ctx, &mut tunnel, pos);
                let attempts = tunnel.action_capture.as_mut().unwrap();
                assert_eq!(
                    attempts.as_slice(),
                    if enabled {
                        std::slice::from_ref(&operation)
                    } else {
                        &[]
                    }
                );
                attempts.clear();
            }
            assert!(tunnel.blocks_quit());
        }
    }

    #[test]
    fn diagnostics_consumes_existing_events_without_private_identifiers_or_commands() {
        let ctx = egui::Context::default();
        let mut ui = TunnelUi {
            initial_scan_started: true,
            busy: true,
            ..Default::default()
        };
        // Deliver an isolated fixture result over the existing channel. The
        // initial_scan_started flag prevents a real local discovery.
        ui.tx
            .send(Event::Discovery(Ok(Discovery {
                profiles: vec![Profile {
                    uuid: "fixture-secret-id".into(),
                    name: "Fixture Secret Profile".into(),
                }],
                conflicting_tunnel: false,
                excluded_profiles: 2,
            })))
            .unwrap();
        ui.tick(&ctx);
        assert!(ui
            .diagnostics
            .scan_text(false, Instant::now())
            .contains("1 manual-start candidate(s); 2 excluded"));
        assert!(!ui.consent, "auto-select must never opt in");
        assert!(!ui.can_connect());
        assert!(painted_text(&mut ui, 390.0).contains("Connection diagnostics"));

        ui.owned = Some("fixture-secret-id".into());
        ui.operation = Some(Operation::Verify);
        ui.busy = true;
        ui.tx
            .send(Event::Operation(
                Outcome {
                    state: State::TrafficVerified("fixture-secret-interface".into()),
                    message: "fixture raw private OS details 192.0.2.91".into(),
                },
                Operation::Verify,
            ))
            .unwrap();
        ui.tick(&ctx);
        let now = Instant::now();
        let readiness = Readiness {
            managed: true,
            selected: true,
            consent: true,
            connect_readiness: ConnectReadiness::Managed,
            operation: None,
            evidence: Evidence::from_observed(&ui.state, ui.proof.as_ref(), now),
        };
        let report = ui.diagnostics.redacted_report(readiness, now);
        assert!(report.contains("bound IPv4 HTTPS check succeeded"));
        assert!(report.contains("point-in-time evidence only"));
        assert!(!report.contains("fixture-secret"));
        assert!(!report.contains("Fixture Secret Profile"));
        assert!(!report.contains("192.0.2.91"));
        assert!(ui.blocks_quit());
    }

    #[test]
    fn launch_without_profiles_shows_setup_and_no_connected_claim() {
        let mut ui = TunnelUi {
            discovery: Some(Discovery {
                profiles: vec![],
                conflicting_tunnel: false,
                excluded_profiles: 0,
            }),
            ..Default::default()
        };
        for width in [340.0, 390.0, 540.0] {
            let text = painted_text(&mut ui, width);
            assert!(text.contains("SETUP REQUIRED"), "{text}");
            assert!(text.contains("No hosted relays yet"), "{text}");
            assert!(!text.contains("PROFILE ACTIVE"), "{text}");
            assert!(!ui.can_connect());
        }
    }

    #[test]
    fn excluded_profiles_show_actionable_setup_and_connect_stays_blocked() {
        let mut ui = TunnelUi {
            discovery: Some(Discovery {
                profiles: vec![],
                conflicting_tunnel: false,
                excluded_profiles: 2,
            }),
            ..Default::default()
        };
        let text = painted_text(&mut ui, 390.0);
        assert!(text.contains("PROFILE NEEDS SETUP"), "{text}");
        assert!(text.contains("2 profile(s) excluded"), "{text}");
        assert!(text.contains("Detailed "), "{text}");
        assert!(!ui.can_connect());
    }

    #[test]
    fn authorization_changes_require_recent_nonconflicting_idle_observation() {
        if !cfg!(any(target_os = "linux", target_os = "windows")) {
            return;
        }
        let mut ui = TunnelUi::default();
        let now = Instant::now();
        assert!(ui.authorization_changes_locked_at(now));
        let idle = Discovery {
            profiles: vec![],
            excluded_profiles: 0,
            conflicting_tunnel: false,
        };
        ui.diagnostics.finished_scan(Some(&idle), now);
        ui.discovery = Some(idle);
        assert!(!ui.authorization_changes_locked_at(now));
        assert!(ui.authorization_changes_locked_at(now + Duration::from_secs(61)));
        ui.busy = true;
        assert!(ui.authorization_changes_locked_at(now));
        ui.busy = false;
        ui.owned = Some("fixture".into());
        ui.state = State::Unknown;
        assert!(ui.authorization_changes_locked_at(now));
        ui.owned = None;
        ui.discovery.as_mut().unwrap().conflicting_tunnel = true;
        assert!(ui.authorization_changes_locked_at(now));
        ui.discovery = None;
        assert!(ui.authorization_changes_locked_at(now));
    }

    #[test]
    fn stale_preflight_revokes_only_idle_consent_and_requires_fresh_reauthorization() {
        let ctx = egui::Context::default();
        let mut ui = TunnelUi {
            initial_scan_started: true,
            chosen: Some("fixture".into()),
            consent: true,
            probe: true,
            ..Default::default()
        };
        let at = Instant::now() - Duration::from_secs(301);
        let observation = Discovery {
            profiles: vec![Profile {
                uuid: "fixture".into(),
                name: "Synthetic".into(),
            }],
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        ui.diagnostics.finished_scan(Some(&observation), at);
        ui.discovery = Some(observation.clone());
        assert!(ui.can_connect_at(at + Duration::from_secs(300)));
        assert!(!ui.can_connect_at(at + Duration::from_secs(300) + Duration::from_millis(1)));
        ui.expire_preflight_at(Instant::now());
        assert!(!ui.consent && !ui.probe);
        assert!(painted_text(&mut ui, 390.0).contains("PROFILE INSPECTION EXPIRED"));
        assert!(!ui.can_connect());
        // Synthetic callback uses the real discovery handler, without OS calls.
        ui.busy = true;
        ui.tx
            .send(Event::Discovery(Ok(observation.clone())))
            .unwrap();
        ui.tick(&ctx);
        assert!(ui.preflight_fresh_at(Instant::now()));
        assert!(!ui.can_connect());
        // Native pointer selection of the authorization checkbox, not Connect.
        let draw = |ui: &mut TunnelUi, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(390.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |frame| ui.render(frame, ctx));
                },
            )
        };
        let _ = draw(&mut ui, vec![]);
        let f = draw(&mut ui, vec![]);
        fn find(shape: &egui::Shape) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t)
                    if t.galley.text()
                        == "I authorize this profile and accept system-wide routing changes." =>
                {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(items) => items.iter().find_map(find),
                _ => None,
            }
        }
        let pos = f
            .shapes
            .iter()
            .find_map(|s| find(&s.shape))
            .expect("authorization checkbox label");
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = draw(&mut ui, vec![egui::Event::PointerMoved(pos), button(true)]);
        let _ = draw(&mut ui, vec![button(false)]);
        assert!(ui.can_connect());
        ui.owned = Some("fixture".into());
        ui.state = State::Active("fixture-interface".into());
        ui.probe = true;
        ui.expire_preflight_at(Instant::now() + Duration::from_secs(301));
        assert!(ui.consent && ui.probe && ui.blocks_quit());
        assert!(matches!(ui.state, State::Active(_)));
        ui.owned = None;
        ui.busy = true;
        let mut conflict = observation;
        conflict.conflicting_tunnel = true;
        ui.tx.send(Event::Discovery(Ok(conflict))).unwrap();
        ui.tick(&ctx);
        assert!(!ui.can_connect() && !ui.consent && !ui.probe);
    }

    #[test]
    fn blocked_and_expired_evidence_have_distinct_rendered_states() {
        let mut ui = TunnelUi {
            discovery: Some(Discovery {
                profiles: vec![Profile {
                    uuid: "test".into(),
                    name: "Local profile".into(),
                }],
                conflicting_tunnel: true,
                excluded_profiles: 0,
            }),
            chosen: Some("test".into()),
            consent: true,
            ..Default::default()
        };
        let text = painted_text(&mut ui, 390.0);
        assert!(text.contains("OTHER TUNNEL ACTIVE"), "{text}");
        assert!(!ui.can_connect());
        ui.owned = Some("test".into());
        ui.state = State::Unknown;
        assert!(painted_text(&mut ui, 390.0).contains("RECOVERY REQUIRED"));
        assert!(ui.blocks_quit());
        ui.state = State::Active("wg0".into());
        ui.proof = Some(Proof {
            interface: "wg0".into(),
            at: Instant::now() - Duration::from_secs(200),
            handshake: false,
        });
        let text = painted_text(&mut ui, 390.0);
        assert!(text.contains("Evidence expired"), "{text}");
        assert!(text.contains("Historical"), "{text}");
    }
    #[test]
    fn actual_compact_connect_guidance_matches_every_prioritized_gate() {
        use ConnectReadiness::*;
        let profile = Profile {
            uuid: "private-fixture-id".into(),
            name: "Private fixture profile".into(),
        };
        let d = Discovery {
            profiles: vec![profile],
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        let empty = Discovery {
            profiles: vec![],
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        let excluded = Discovery {
            excluded_profiles: 1,
            ..empty.clone()
        };
        let conflict = Discovery {
            conflicting_tunnel: true,
            ..d.clone()
        };
        for (discovery, chosen, consent, busy, managed, stale, expected) in [
            (
                Some(d.clone()),
                Some("private-fixture-id"),
                true,
                true,
                true,
                false,
                Managed,
            ),
            (None, None, false, true, false, false, Busy),
            (
                None,
                None,
                false,
                false,
                false,
                false,
                InspectionUnavailable,
            ),
            (
                Some(conflict.clone()),
                None,
                false,
                false,
                false,
                false,
                ConflictingTunnel,
            ),
            (
                Some(empty.clone()),
                None,
                false,
                false,
                false,
                false,
                NoEligibleProfile,
            ),
            (
                Some(excluded.clone()),
                None,
                false,
                false,
                false,
                false,
                ProfileSetupRequired,
            ),
            (
                Some(d.clone()),
                None,
                false,
                false,
                false,
                true,
                StaleInspection,
            ),
            (
                Some(d.clone()),
                None,
                false,
                false,
                false,
                false,
                SelectProfile,
            ),
            (
                Some(d.clone()),
                Some("invalid"),
                true,
                false,
                false,
                false,
                SelectionUnavailable,
            ),
            (
                Some(d.clone()),
                Some("private-fixture-id"),
                false,
                false,
                false,
                false,
                Authorize,
            ),
            (
                Some(d.clone()),
                Some("private-fixture-id"),
                true,
                false,
                false,
                false,
                Ready,
            ),
        ] {
            let now = Instant::now();
            let mut model = TunnelUi {
                discovery,
                chosen: chosen.map(str::to_owned),
                consent,
                busy,
                owned: managed.then(|| "private-fixture-id".to_owned()),
                state: if managed {
                    State::Unknown
                } else {
                    State::Disconnected
                },
                ..Default::default()
            };
            if let Some(d) = &model.discovery {
                model.diagnostics.finished_scan(
                    Some(d),
                    if stale {
                        now - Duration::from_secs(301)
                    } else {
                        now
                    },
                );
            }
            assert_eq!(model.connect_readiness_at(now), expected);
            let report = model
                .diagnostics
                .redacted_report(model.readiness_at(now), now);
            assert!(report.contains(expected.code()));
            assert!(
                !report.contains("private-fixture-id")
                    && !report.contains("Private fixture profile")
            );
            for width in [260.0, 340.0, 390.0] {
                let text = painted_text(&mut model, width);
                if managed {
                    assert!(
                        text.contains("RECOVERY REQUIRED") && text.contains("Disconnect"),
                        "{text}"
                    );
                    assert!(!text.contains("NEXT STEP"), "{text}");
                } else {
                    assert!(
                        text.contains("NEXT STEP") && text.contains(expected.guidance()),
                        "{expected:?} {text}"
                    );
                }
                assert_eq!(model.can_connect(), expected.enabled());
            }
        }
    }
}
