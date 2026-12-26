//! The cassette decks' windows.

use dls_parts::io::Deck;
use eframe::egui;

use super::EditorApp;
use crate::deck::{Asked, DeckStatus};

impl EditorApp {
    /// A window for each cassette deck, with its buttons.
    pub(super) fn deck_windows(&mut self, ctx: &egui::Context) {
        let Some(sim) = self.session.sim() else { return };
        let decks: Vec<(String, dls_core::PartId, DeckStatus)> = sim
            .parts_of_type("cassette")
            .into_iter()
            .filter_map(|id| {
                let deck = sim.component(id)?.downcast_ref::<Deck>()?;
                Some((sim.part_name(id).to_string(), id, DeckStatus::of(deck, sim.now())))
            })
            .collect();
        self.decks.retain(|name, _| decks.iter().any(|(n, ..)| n == name));
        for (i, (name, id, status)) in decks.into_iter().enumerate() {
            let open = self.decks.entry(name.clone()).or_insert(true);
            if !*open {
                continue;
            }
            let slot = self.session.saves.slots().find(|s| s.name == name);
            let at = self.canvas_rect.left_bottom() + egui::vec2(16.0, -120.0 * (i + 1) as f32);
            let mut asked = None;
            egui::Window::new(format!("Cassette: {name}"))
                .id(egui::Id::unique(("deck", &name)))
                .open(open)
                .default_pos(at)
                .resizable(false)
                .show(ctx, |ui| asked = status.show(ui, slot.as_ref(), &self.slot_menus));
            match asked {
                Some(Asked::Press(press)) => {
                    self.session.operate(id, move |deck: &mut Deck| deck.press(press));
                }
                Some(Asked::Slot(action)) => self.change_slot(&name, Ok(action)),
                None => {}
            }
        }
    }

    /// Opens the window of deck `name` if it was closed.
    pub(super) fn show_deck(&mut self, name: &str) {
        if let Some(open) = self.decks.get_mut(name) {
            *open = true;
        }
    }
}
