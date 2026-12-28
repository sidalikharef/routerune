use eframe::egui::{self, RichText};
use routerune_desktop_native::nm_tunnel::{self as tunnel, Outcome, Profile, State};
use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

enum Event {
    Profiles(Result<Vec<Profile>, String>),
    Operation(Outcome, bool),
}
pub struct TunnelUi {
    profiles: Vec<Profile>,
    chosen: Option<String>,
    owned: Option<String>,
    state: State,
    consent: bool,
    probe: bool,
    busy: bool,
    notice: String,
    last_check: Instant,
    proof: Option<(String, Instant)>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}
impl Default for TunnelUi {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            profiles: vec![],
            chosen: None,
            owned: None,
            state: State::Disconnected,
            consent: false,
            probe: false,
            busy: false,
            notice: String::new(),
            last_check: Instant::now(),
            proof: None,
            tx,
            rx,
        }
    }
}
impl TunnelUi {
    pub fn blocks_quit(&self) -> bool {
        self.owned.is_some()
    }
    pub fn quit_notice(&mut self) {
        self.notice="Disconnect the active or uncertain RouteRune profile before quitting. Use system network settings if needed.".into();
    }
    fn refresh(&mut self, ctx: &egui::Context) {
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(Event::Profiles(tunnel::list()));
            ctx.request_repaint();
        });
    }
    fn start(&mut self, ctx: &egui::Context, action: u8) {
        if self.busy {
            return;
        }
        let uuid = if action == 0 {
            if !self.consent {
                return;
            }
            let Some(uuid) = self.chosen.clone() else {
                return;
            };
            self.owned = Some(uuid.clone());
            self.proof = None;
            uuid
        } else {
            let Some(uuid) = self.owned.clone() else {
                return;
            };
            uuid
        };
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let probe = self.probe;
        if action != 3 {
            self.notice = match action {
                0 => "Activating selected WireGuard profile…",
                1 => "Disconnecting…",
                _ => "Checking IPv4 HTTPS through the tunnel…",
            }
            .into();
            self.proof = None;
        }
        thread::spawn(move || {
            let result = match action {
                0 => tunnel::connect(&uuid, probe),
                1 => tunnel::disconnect(&uuid),
                2 => tunnel::verify(&uuid),
                _ => tunnel::status(&uuid),
            };
            let _ = tx.send(Event::Operation(result, action == 3));
            ctx.request_repaint();
        });
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            self.busy = false;
            match event {
                Event::Profiles(Ok(profiles)) => {
                    self.profiles = profiles;
                    self.chosen = self
                        .chosen
                        .take()
                        .filter(|id| self.profiles.iter().any(|p| &p.uuid == id));
                    if self.chosen.is_none() && self.profiles.len() == 1 {
                        self.chosen = Some(self.profiles[0].uuid.clone());
                    }
                    self.consent = false;
                    self.notice = if self.profiles.is_empty() {
                        "No WireGuard profiles found. Import your own configuration into NetworkManager first.".into()
                    } else {
                        "Choose your dedicated, authorized test profile.".into()
                    };
                }
                Event::Profiles(Err(e)) => {
                    self.profiles.clear();
                    self.chosen = None;
                    self.consent = false;
                    self.notice = e;
                }
                Event::Operation(result, poll) => {
                    self.last_check = Instant::now();
                    match &result.state {
                        State::Disconnected => {
                            self.owned = None;
                            self.proof = None;
                            self.consent = false;
                        }
                        State::TrafficVerified(dev) => {
                            self.proof = Some((dev.clone(), Instant::now()))
                        }
                        State::Active(dev) => {
                            if self.proof.as_ref().is_some_and(|(p, _)| p != dev) {
                                self.proof = None;
                            }
                        }
                        State::Unknown => self.proof = None,
                    }
                    if !poll
                        || !matches!(result.state, State::Active(_))
                        || matches!(self.state, State::Unknown)
                    {
                        self.notice = result.message;
                    }
                    self.state = result.state;
                }
            }
        }
        if self.owned.is_some() {
            if !self.busy && self.last_check.elapsed() >= Duration::from_secs(5) {
                self.start(ctx, 3);
            }
            ctx.request_repaint_after(Duration::from_secs(5));
        }
    }
    pub fn render(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !cfg!(target_os = "linux") {
            ui.label("Live connection is not available on Windows yet.");
            return;
        }
        ui.group(|ui|{
            let title=match self.state {State::Disconnected if self.owned.is_some()=>"CONNECTING / CHECKING",State::Disconnected=>"DISCONNECTED",State::Active(_)|State::TrafficVerified(_)=>"WIREGUARD PROFILE ACTIVE",State::Unknown=>"CONNECTION STATE UNKNOWN"};
            ui.label(RichText::new(title).strong().size(14.0));
            if let Some((_,when))=&self.proof {ui.label(RichText::new(format!("Last bound IPv4 HTTPS check passed {}s ago",when.elapsed().as_secs())).color(egui::Color32::from_rgb(84,246,195)).small());}
            else if self.owned.is_some(){ui.label("No verified tunnel traffic yet.");}
            ui.label(RichText::new("Linux personal VPN test • may route all device traffic, not just your game.").small());
            if self.owned.is_none(){
                if ui.add_enabled(!self.busy,egui::Button::new("Find WireGuard profiles")).clicked(){self.refresh(ctx);}
                if !self.profiles.is_empty(){let old=self.chosen.clone();let label=self.profiles.iter().find(|p|Some(&p.uuid)==self.chosen.as_ref()).map(|p|format!("{} · {}",p.name,&p.uuid[..8])).unwrap_or_else(||"Choose profile".into());
                    ui.add_enabled_ui(!self.busy,|ui|{egui::ComboBox::from_id_salt("nm-wg-profile").selected_text(label).show_ui(ui,|ui|{for p in &self.profiles {ui.selectable_value(&mut self.chosen,Some(p.uuid.clone()),format!("{} · {}",p.name,&p.uuid[..8]));}});});if old!=self.chosen{self.consent=false;}
                }
                ui.checkbox(&mut self.consent,"I own/authorize this dedicated profile and accept system-wide routing changes.");
                ui.checkbox(&mut self.probe,"Verify using Proton ip.me (sends an HTTPS request via the tunnel).");
                if ui.add_enabled(!self.busy&&self.chosen.is_some()&&self.consent,egui::Button::new("Connect WireGuard")).clicked(){self.start(ctx,0);}
                ui.collapsing("First-time Proton / own relay setup",|ui|{ui.hyperlink_to("Official Proton WireGuard setup for Linux","https://protonvpn.com/support/wireguard-linux");ui.label("Import your own .conf into NetworkManager. Disable autoconnect and keep the profile disconnected until you click Connect. No keys need to be shared with RouteRune.");});
            }else{
                if let Some(id)=&self.owned {ui.label(RichText::new(format!("Selected profile UUID: {id}")).small());}
                ui.horizontal_wrapped(|ui|{if ui.add_enabled(!self.busy,egui::Button::new("Disconnect")).clicked(){self.start(ctx,1);}
                if ui.add_enabled(!self.busy,egui::Button::new("Verify via Proton ip.me")).on_hover_text("Sends an HTTPS request bound to the selected tunnel interface.").clicked(){self.start(ctx,2);}});
                ui.label(RichText::new("No game latency, kill-switch, DNS or IPv6 leak protection claim. If the app is killed, disconnect using NetworkManager.").small());
            }
            if self.busy{ui.spinner();}
            if !self.notice.is_empty(){ui.label(RichText::new(&self.notice).small());}
        });
    }
}
