use crate::{MINT, MUTED, PAPER, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::display_preference::{DisplaySize, DisplayStore};

pub(crate) struct DisplayPreferenceUi {
    store: Option<DisplayStore>,
    remembered: Option<DisplaySize>,
    notice: String,
    failed: bool,
}
impl DisplayPreferenceUi {
    pub(crate) fn new(store: Option<DisplayStore>) -> Self {
        let mut state = Self {
            store,
            remembered: None,
            notice: String::new(),
            failed: false,
        };
        if let Some(store) = &state.store {
            match store.load() {
                Ok(value) => state.remembered = value,
                Err(error) => {
                    state.notice =
                        format!("{error} Using 100% for this session. Existing data unchanged.");
                    state.failed = true;
                }
            }
        }
        state
    }
    pub(crate) fn initial_scale(&self) -> f32 {
        self.remembered.unwrap_or_default().scale()
    }
    pub(crate) fn render(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Remember size on device",|ui|{
            ui.label(RichText::new(match self.remembered{
                Some(preset)=>format!("Remembered: {}%",preset.percent()),
                None=>"No saved display size".into(),
            }).small().color(PAPER));
            ui.label(RichText::new("Only this display-size preset is saved. Changes remain session-only until you explicitly remember them.").small().color(MUTED));
            if self.store.is_none(){
                ui.label(RichText::new("Local preference storage unavailable.").small().color(WARN));
            }
            let preset=DisplaySize::from_scale(ui.ctx().zoom_factor());
            if ui.add_enabled(self.store.is_some()&&preset.is_some(),egui::Button::new("Remember current size")).clicked(){
                if let (Some(store),Some(preset))=(&self.store,preset) {
                    match store.remember(self.remembered,preset){
                        Ok(())=>{self.remembered=Some(preset);self.notice="Display size remembered on this device.".into();self.failed=false;}
                        Err(error)=>{self.notice=error.into();self.failed=true;}
                    }
                }
            }
            if ui.add_enabled(self.store.is_some()&&self.remembered.is_some(),egui::Button::new("Forget remembered size")).clicked(){
                if let (Some(store),Some(old))=(&self.store,self.remembered){
                    match store.forget(old){
                        Ok(())=>{self.remembered=None;self.notice="Saved size forgotten; this session is unchanged.".into();self.failed=false;}
                        Err(error)=>{self.notice=error.into();self.failed=true;}
                    }
                }
            }
            if !self.notice.is_empty(){
                ui.label(RichText::new(&self.notice).small().color(if self.failed{WARN}else{MINT}));
            }
        });
    }
}
