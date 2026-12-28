use eframe::egui::{self, Color32, RichText};
use routerune_desktop_native::relay_workspace::{
    self as local, MeasurementRound, ReviewRow, SessionGuard, SessionPin,
};
use routerune_route_directory::{Decision, DecisionReason, Directory, Region, Selection};
use std::{
    collections::HashMap,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
const MUTED: Color32 = Color32::from_rgb(155, 171, 190);
#[derive(Clone, PartialEq, Eq)]
enum Choice {
    Direct,
    Manual,
    Relay(String),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum GamePreset {
    Cs2,
    League,
    Custom,
}
pub struct RelayUi {
    game_preset: GamePreset,
    custom_game: String,
    region: Option<Region>,
    choice: Choice,
    manifest_path: String,
    rows: Vec<ReviewRow>,
    directories: HashMap<String, Directory>,
    measurements_path: String,
    measurements_consent: bool,
    round: Option<MeasurementRound>,
    decision: Option<Decision>,
    session: SessionGuard,
    notice: String,
    config_confirmed: bool,
}
impl Default for RelayUi {
    fn default() -> Self {
        Self {
            game_preset: GamePreset::Cs2,
            custom_game: String::new(),
            region: None,
            choice: Choice::Direct,
            manifest_path: String::new(),
            rows: Vec::new(),
            directories: HashMap::new(),
            measurements_path: String::new(),
            measurements_consent: false,
            round: None,
            decision: None,
            session: SessionGuard::default(),
            notice: String::new(),
            config_confirmed: false,
        }
    }
}
impl RelayUi {
    fn game(&self) -> String {
        match self.game_preset {
            GamePreset::Cs2 => "cs2".into(),
            GamePreset::League => "league-of-legends".into(),
            GamePreset::Custom => self.custom_game.clone(),
        }
    }
    fn clear_choice(&mut self, helper_id: &mut String, config: &mut String) {
        self.choice = Choice::Direct;
        helper_id.clear();
        config.clear();
        self.config_confirmed = false;
    }
    fn choose(&mut self, choice: Choice, helper_id: &mut String, config: &mut String) {
        if self.choice == choice {
            return;
        }
        helper_id.clear();
        config.clear();
        self.config_confirmed = false;
        if let Choice::Relay(id) = &choice {
            if routerune_desktop_native::valid_relay_id(id) {
                *helper_id = id.clone();
            }
        }
        self.choice = choice;
    }
    fn recompute(&mut self) {
        self.decision = None;
        let game = self.game();
        if let (Some(round), Some(dir)) = (&self.round, self.directories.get(&game)) {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|x| x.as_secs())
                .unwrap_or(0);
            self.decision = Some(round.decide(dir, now, self.region));
        }
    }
    pub fn can_preview_connect(&self) -> bool {
        self.choice != Choice::Direct && self.config_confirmed
    }
    pub fn can_preview_disconnect(&self) -> bool {
        self.choice != Choice::Direct
    }
    pub fn render(
        &mut self,
        ui: &mut egui::Ui,
        helper_id: &mut String,
        config: &mut String,
        busy: bool,
    ) -> bool {
        let mut changed = false;
        let locked = busy || self.session.active().is_some();
        ui.add_enabled_ui(!locked,|ui|{
    let old_game=self.game();
    ui.horizontal(|ui|{
      egui::ComboBox::from_id_salt("game-selection").selected_text(match self.game_preset {GamePreset::Cs2=>"CS2",GamePreset::League=>"League of Legends",GamePreset::Custom=>"Custom game"}).show_ui(ui,|ui|{
       ui.selectable_value(&mut self.game_preset,GamePreset::Cs2,"CS2");ui.selectable_value(&mut self.game_preset,GamePreset::League,"League of Legends");ui.selectable_value(&mut self.game_preset,GamePreset::Custom,"Custom game");
      });
      let old_region=self.region;
      egui::ComboBox::from_id_salt("region-selection").selected_text(self.region.map(local::region_name).unwrap_or("Any region")).show_ui(ui,|ui|{
       ui.selectable_value(&mut self.region,None,"Any region");
       for r in local::REGIONS{ui.selectable_value(&mut self.region,Some(r),local::region_name(r));}
      });
      if old_region!=self.region{self.clear_choice(helper_id,config);self.recompute();changed=true;}
    });
    if self.game_preset==GamePreset::Custom{ui.add(egui::TextEdit::singleline(&mut self.custom_game).hint_text("Custom game ID (lowercase)"));}
    let game=self.game();
    if old_game!=game {self.clear_choice(helper_id,config);self.round=None;self.decision=None;self.measurements_consent=false;for row in &mut self.rows{row.approved=false;}changed=true;}
    if !local::game_id_valid(&game){ui.label(RichText::new("Use a lowercase game ID.").small().color(MUTED));}
    ui.collapsing("Local configuration help",|ui|{
      ui.label("Proton VPN Free: personal testing only. Export your own authorized configuration; no endpoints or credentials are bundled.");
      ui.hyperlink_to("Proton official WireGuard instructions","https://protonvpn.com/support/wireguard-configurations");
      ui.label("RouteRune relay: self-host later on infrastructure you control; no RouteRune account is needed.");
      ui.hyperlink_to("Self-host RouteRune relay documentation","https://github.com/sidalikharef/routerune/tree/integration/routerune-preview/docs/relay-deployment");
      ui.label(RichText::new("Keep private keys in your local configuration file; never paste them in issues or relay lists.").small().color(MUTED));
    });
    ui.collapsing("Import local relay list",|ui|{
      ui.add(egui::TextEdit::singleline(&mut self.manifest_path).hint_text("Authorized relay TSV path"));
      if ui.button("Load for review").clicked(){
       let result=local::read_local_file(Path::new(&self.manifest_path)).and_then(|text|local::stage_manifest(&text));
       self.rows.clear();self.directories.clear();self.round=None;self.decision=None;self.measurements_consent=false;self.clear_choice(helper_id,config);changed=true;
       match result{Ok(rows)=>{self.rows=rows;self.notice="Review every relay you authorize for this game. Nothing is approved yet.".into();},Err(err)=>self.notice=err}
      }
      if !self.rows.is_empty(){
       ui.label("Review exact metadata. Select only relays with provider permission and an independently verified local profile.");
       for row in &mut self.rows{
         ui.group(|ui|{
           ui.label(format!("{} · {} · {}",row.relay.id,row.relay.provider,local::region_name(row.relay.region)));
           ui.label(format!("Private probe: {} · Profile: {}",row.relay.probe,row.relay.profile));
           ui.checkbox(&mut row.approved,format!("I authorize this relay for {game} and verified its local profile"));
         });
       }
       if ui.add_enabled(local::game_id_valid(&game),egui::Button::new("Import reviewed relays")).clicked(){
        self.clear_choice(helper_id,config);self.round=None;self.decision=None;self.measurements_consent=false;changed=true;
        match local::import_reviewed(&self.rows,&game){
         Ok(dir)=>{let count=dir.relays_for(&game).count();self.directories.insert(game.clone(),dir);self.notice=format!("Imported {count} explicitly reviewed relay(s) for {game}. No network access.");}
         Err(err)=>{self.notice=err;self.directories.remove(&game);}
        }
       }
      }
    });
    let relays:Vec<_>=self.directories.get(&game).map(|d|d.relays_for(&game).filter(|r|self.region.is_none_or(|region|r.region==region)).cloned().collect()).unwrap_or_default();
    let old=self.choice.clone();let mut choice=old.clone();
    let label=match &old{Choice::Direct=>"Direct / no route applied".into(),Choice::Manual=>"Manual local profile (unmeasured)".into(),Choice::Relay(id)=>id.clone()};
    egui::ComboBox::from_id_salt("relay-choice").selected_text(label).show_ui(ui,|ui|{
     ui.selectable_value(&mut choice,Choice::Direct,"Direct / no route applied");
     ui.selectable_value(&mut choice,Choice::Manual,"Manual local profile (unmeasured)");
     for r in relays{ui.selectable_value(&mut choice,Choice::Relay(r.id.clone()),format!("{} · {}",r.id,local::region_name(r.region)));}
    });
    if choice!=old{self.choose(choice,helper_id,config);changed=true;}
    ui.collapsing("Local measurement evidence",|ui|{
      ui.label("Import actual authorized same-target RTT results only; no probes run here. Region preference only breaks ties in the measurement policy.");
      ui.add(egui::TextEdit::singleline(&mut self.measurements_path).hint_text("Authorized measurement JSON path"));
      ui.checkbox(&mut self.measurements_consent,"These are actual authorized target measurements.");
      if ui.add_enabled(self.measurements_consent&&self.directories.contains_key(&game),egui::Button::new("Import measurement round")).clicked(){
       let result=local::read_local_file(Path::new(&self.measurements_path)).and_then(|text|local::parse_round(&text,&game,self.measurements_consent));
       match result{Ok(round)=>{self.round=Some(round);self.recompute();self.notice="Evaluated supplied measurement round.".into();},Err(err)=>{self.round=None;self.decision=None;self.notice=err;}}
      }
      if self.round.is_some()&&ui.button("Re-evaluate freshness").clicked(){self.recompute();}
      if let Some(round)=&self.round{ui.label(RichText::new(format!("Reported target: {}",round.target_label())).small().color(MUTED));}
    });
    if let Some(decision)=&self.decision {
      let reason=match &decision.reason{DecisionReason::NoComparableDirectBaseline=>"No comparable direct baseline",DecisionReason::NoEligibleRelay=>"No eligible measured relay",DecisionReason::NoSignificantImprovement=>"No significant measured improvement",DecisionReason::Improved=>"Measured improvement"};
      ui.label(reason);
      if let (Some(a),Some(b))=(decision.direct_score_us,decision.selected_score_us){ui.label(RichText::new(format!("Policy score: direct {:.1} → selected {:.1} ms-equivalent (not ping)",a as f64/1000.0,b as f64/1000.0)).small().color(MUTED));}
      let chosen=match &decision.selection{Selection::Relay(r)=>Choice::Relay(r.id.clone()),Selection::Direct=>Choice::Direct};
      let label=match &decision.selection{Selection::Relay(r)=>format!("Use measured recommendation: {}",r.id),Selection::Direct=>"Keep direct / no route applied".into()};
      if ui.button(label).clicked(){self.recompute();let now_choice=self.decision.as_ref().map(|x|match &x.selection{Selection::Relay(r)=>Choice::Relay(r.id.clone()),Selection::Direct=>Choice::Direct});if now_choice.as_ref()==Some(&chosen){self.choose(chosen,helper_id,config);changed=true;}else{self.notice="Measurement recommendation changed or expired. Review it before selection.".into();}}
    }else{ui.label(RichText::new("No measured routes • direct/default until comparable data is provided.").small().color(MUTED));}
    if self.choice!=Choice::Direct{
      if let Choice::Relay(id)=&self.choice{if let Some(r)=self.directories.get(&game).and_then(|d|d.relays_for(&game).find(|r|&r.id==id)){ui.label(format!("Selected local profile: {}",r.profile));}}
      ui.label("Local helper instance ID (1–10 lowercase letters or digits)");
      if ui.text_edit_singleline(helper_id).changed(){changed=true;self.config_confirmed=false;}
      ui.label("Private WireGuard config path (local only)");
      if ui.add(egui::TextEdit::singleline(config).hint_text("/path/to/private-profile.conf")).changed(){self.config_confirmed=false;changed=true;}
      if ui.add_enabled(!config.is_empty(),egui::Button::new("Use this matching local configuration")).clicked(){self.config_confirmed=Path::new(config.as_str()).is_file();self.notice=if self.config_confirmed{"Local config path selected; contents not copied or logged.".into()}else{"Choose an existing regular local configuration file.".into()};}
    }
  });
        if let Some(pin) = self.session.active() {
            ui.label(format!(
                "Session pinned: {} · {}",
                pin.game,
                pin.relay.as_deref().unwrap_or("direct")
            ));
            if !busy && ui.button("End pinned session").clicked() {
                self.session.unpin();
                self.notice = "Pin released. No routing changes were made.".into();
            }
        } else {
            let can_pin = local::game_id_valid(&self.game())
                && (self.choice == Choice::Direct
                    || (self.config_confirmed
                        && routerune_desktop_native::valid_relay_id(helper_id)));
            if ui
                .add_enabled(can_pin && !busy, egui::Button::new("Pin planned session"))
                .clicked()
            {
                let relay = match &self.choice {
                    Choice::Relay(id) => Some(id.clone()),
                    Choice::Manual => Some("manual operator profile".into()),
                    Choice::Direct => None,
                };
                let pin = SessionPin {
                    game: self.game(),
                    region: self.region,
                    relay,
                    helper_id: helper_id.clone(),
                    profile_path: config.clone(),
                };
                if self.session.pin(pin).is_ok() {
                    self.notice =
                        "Selection pinned for this planned session. No network route applied."
                            .into();
                }
            }
        }
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).small().color(MUTED));
        }
        changed
    }
}
