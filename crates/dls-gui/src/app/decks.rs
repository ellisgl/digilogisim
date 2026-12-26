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
            // One on the front panel has its keys there.
            let open = self.decks.entry(name.clone()).or_insert(!self.doc.on_panel(&name));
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
                .show(ctx, |ui| asked = status.show(ui, slot.as_ref()));
            if let Some(asked) = asked {
                self.operate_deck(ctx, &name, id, asked);
            }
        }
    }

    /// Does what the user asked of deck `name`, part `id`.
    fn operate_deck(&mut self, ctx: &egui::Context, name: &str, id: dls_core::PartId, asked: Asked) {
        match asked {
            Asked::Press(press) => {
                self.session.operate(id, move |deck: &mut Deck| deck.press(press));
            }
            Asked::Slot(action) => self.change_slot(name, Ok(action)),
            Asked::Save => {
                let deck = self.session.sim().and_then(|sim| sim.component(id)?.downcast_ref::<Deck>());
                if let Some(tape) = deck.and_then(Deck::tape)
                    && let Some(slot) = self.session.saves.slots().find(|s| s.name == name)
                {
                    self.slot_menus.save_tape(&slot, tape.to_wav(), ctx);
                }
            }
            Asked::Pick => {
                if let Some(slot) = self.session.saves.slots().find(|s| s.name == name) {
                    self.slot_menus.pick(&slot, ctx);
                }
            }
        }
    }

    /// A click at `at` on deck `name`: one of its keys on the front panel.
    /// Elsewhere on it, and on the schematic, it opens the deck's window.
    pub(super) fn deck_clicked(
        &mut self,
        ctx: &egui::Context,
        canvas: egui::Rect,
        at: egui::Pos2,
        name: &str,
    ) {
        let Some((id, status)) = self.session.sim().and_then(|sim| {
            let id = sim.part(name)?;
            Some((id, DeckStatus::of(sim.component(id)?.downcast_ref::<Deck>()?, sim.now())))
        }) else {
            return;
        };
        let key = if self.panel {
            crate::panel::deck_key_at(&self.doc, &self.view, canvas, at, name, &status)
        } else {
            None
        };
        match key {
            Some(key) => {
                if let Some(asked) = key.asks(&status) {
                    if matches!(asked, Asked::Pick) {
                        // Its window has the circuit's own tape too.
                        self.show_deck(name);
                    }
                    self.operate_deck(ctx, name, id, asked);
                }
            }
            None => self.show_deck(name),
        }
    }

    /// Opens the window of deck `name` if it was closed.
    pub(super) fn show_deck(&mut self, name: &str) {
        if let Some(open) = self.decks.get_mut(name) {
            *open = true;
        }
    }
}
