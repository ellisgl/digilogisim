//! Lining up what is selected, and spacing it evenly.

use std::collections::BTreeMap;

use eframe::egui;

use super::EditorApp;
use crate::symbol::GridPos;

/// A box in grid units, as `(x0, y0, x1, y1)`.
pub(super) type Bounds = (f32, f32, f32, f32);

/// A way to arrange the selection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Arrange {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    Across,
    Down,
}

impl Arrange {
    const ALIGN: [Arrange; 6] =
        [Arrange::Left, Arrange::Center, Arrange::Right, Arrange::Top, Arrange::Middle, Arrange::Bottom];
    const SPACE: [Arrange; 2] = [Arrange::Across, Arrange::Down];

    fn name(self) -> &'static str {
        match self {
            Arrange::Left => "Align left",
            Arrange::Center => "Align centers",
            Arrange::Right => "Align right",
            Arrange::Top => "Align top",
            Arrange::Middle => "Align middles",
            Arrange::Bottom => "Align bottom",
            Arrange::Across => "Space evenly across",
            Arrange::Down => "Space evenly down",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Arrange::Left => "Put the left sides in line with the leftmost",
            Arrange::Center => "Put the centers in one column",
            Arrange::Right => "Put the right sides in line with the rightmost",
            Arrange::Top => "Put the tops in line with the highest",
            Arrange::Middle => "Put the centers in one row",
            Arrange::Bottom => "Put the bottoms in line with the lowest",
            Arrange::Across => "Make the gaps from left to right equal; the outer two stay",
            Arrange::Down => "Make the gaps from top to bottom equal; the outer two stay",
        }
    }

    /// The fewest things it does anything to.
    fn least(self) -> usize {
        if Self::SPACE.contains(&self) { 3 } else { 2 }
    }

    /// How far each of `boxes` moves, in whole grid units.
    fn moves(self, boxes: &[Bounds]) -> Vec<GridPos> {
        let down = matches!(self, Arrange::Top | Arrange::Middle | Arrange::Bottom | Arrange::Down);
        let spans: Vec<(f32, f32)> =
            boxes.iter().map(|&(x0, y0, x1, y1)| if down { (y0, y1) } else { (x0, x1) }).collect();
        let low = spans.iter().map(|s| s.0).fold(f32::INFINITY, f32::min);
        let high = spans.iter().map(|s| s.1).fold(f32::NEG_INFINITY, f32::max);
        let by: Vec<f32> = match self {
            Arrange::Left | Arrange::Top => spans.iter().map(|s| low - s.0).collect(),
            Arrange::Right | Arrange::Bottom => spans.iter().map(|s| high - s.1).collect(),
            Arrange::Center | Arrange::Middle => {
                spans.iter().map(|s| (low + high - s.0 - s.1) / 2.0).collect()
            }
            Arrange::Across | Arrange::Down => space(&spans),
        };
        by.into_iter()
            .map(|d| d.round() as i32)
            .map(|d| if down { GridPos::new(0, d) } else { GridPos::new(d, 0) })
            .collect()
    }
}

/// How far each of `spans` moves for equal gaps between them. The first
/// and the last, by their middles, stay.
fn space(spans: &[(f32, f32)]) -> Vec<f32> {
    let mut by = vec![0.0; spans.len()];
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|&a, &b| (spans[a].0 + spans[a].1).total_cmp(&(spans[b].0 + spans[b].1)));
    let (Some(&first), Some(&last)) = (order.first(), order.last()) else { return by };
    if order.len() < 3 {
        return by;
    }
    let inner = &order[1..order.len() - 1];
    let taken: f32 = inner.iter().map(|&i| spans[i].1 - spans[i].0).sum();
    let gap = (spans[last].0 - spans[first].1 - taken) / (order.len() - 1) as f32;
    let mut at = spans[first].1 + gap;
    for &i in inner {
        by[i] = at - spans[i].0;
        at += spans[i].1 - spans[i].0 + gap;
    }
    by
}

impl EditorApp {
    /// Arranges the selected parts and drawings of the view showing, as
    /// one change.
    fn arrange(&mut self, how: Arrange) {
        if !self.can_edit() {
            return;
        }
        let (mut names, mut boxes) = (Vec::new(), Vec::new());
        for name in &self.edit.selection {
            if let Some(bounds) = self.doc.shown_box(name, self.panel) {
                names.push(name.clone());
                boxes.push(bounds);
            }
        }
        let mut drawings = Vec::new();
        for &i in &self.edit.drawings {
            if let Some(d) = self.doc.drawings(self.panel).get(i) {
                let ((x0, y0), (x1, y1)) = d.bounds();
                drawings.push(i);
                boxes.push((x0, y0, x1, y1));
            }
        }
        if boxes.len() < how.least() {
            return;
        }
        let moves = how.moves(&boxes);
        if moves.iter().all(|&d| d == GridPos::default()) {
            self.set_status(format!("{}: they are already", how.name()));
            return;
        }
        let (parts, rest) = moves.split_at(names.len());
        let parts: BTreeMap<String, GridPos> = names.into_iter().zip(parts.iter().copied()).collect();
        self.doc.checkpoint();
        self.doc.move_parts_each(self.panel, &parts);
        for (i, &by) in drawings.into_iter().zip(rest) {
            self.doc.move_drawings_by(self.panel, &[i].into(), by);
        }
        self.set_status(format!("{}: done", how.name()));
    }

    /// The ways to arrange the selection, as buttons or menu items.
    pub(super) fn arrange_menu(&mut self, ui: &mut egui::Ui) {
        let count = self.edit.selection.len() + self.edit.drawings.len();
        let editable = self.is_editable();
        let mut picked = None;
        for (i, how) in Arrange::ALIGN.into_iter().chain(Arrange::SPACE).enumerate() {
            if i == 3 || i == 6 {
                ui.separator();
            }
            if ui
                .add_enabled(editable && count >= how.least(), egui::Button::new(how.name()))
                .on_hover_text(how.help())
                .clicked()
            {
                picked = Some(how);
            }
        }
        if let Some(how) = picked {
            self.arrange(how);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xs(how: Arrange, boxes: &[Bounds]) -> Vec<i32> {
        how.moves(boxes).iter().map(|d| d.x + d.y).collect()
    }

    #[test]
    fn lines_up_sides_and_centers() {
        let boxes = [(2.0, 0.0, 6.0, 4.0), (5.0, 10.0, 7.0, 12.0), (0.0, 20.0, 10.0, 22.0)];
        assert_eq!(xs(Arrange::Left, &boxes), [-2, -5, 0]);
        assert_eq!(xs(Arrange::Right, &boxes), [4, 3, 0]);
        assert_eq!(xs(Arrange::Center, &boxes), [1, -1, 0]);
        assert_eq!(xs(Arrange::Top, &boxes), [0, -10, -20]);
        assert_eq!(xs(Arrange::Bottom, &boxes), [18, 10, 0]);
        assert_eq!(xs(Arrange::Middle, &boxes), [9, 0, -10]);
    }

    #[test]
    fn spaces_evenly_whatever_the_order_and_sizes() {
        // Widths 2, 4, 2 and 2, from 0 to 22: gaps of 4.
        let boxes =
            [(20.0, 0.0, 22.0, 2.0), (3.0, 0.0, 7.0, 2.0), (0.0, 0.0, 2.0, 2.0), (8.0, 0.0, 10.0, 2.0)];
        assert_eq!(xs(Arrange::Across, &boxes), [0, 3, 0, 6]);
        // Gaps that do not come out whole differ by one at most.
        let boxes: Vec<Bounds> = [0.0, 1.0, 2.0, 11.0].iter().map(|&x| (x, 0.0, x + 1.0, 1.0)).collect();
        let moved: Vec<i32> =
            xs(Arrange::Across, &boxes).iter().zip(&boxes).map(|(d, b)| b.0 as i32 + d).collect();
        assert!(moved.windows(2).all(|w| (3..=4).contains(&(w[1] - w[0]))), "{moved:?}");
        assert_eq!((moved[0], moved[3]), (0, 11));
    }
}
