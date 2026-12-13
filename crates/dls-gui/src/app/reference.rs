//! The parts reference in the user guide (`docs/guide/parts.md`), made
//! from the palette, so that it lists every part with its settings and
//! pins as they are.

use dls_core::PinDir;
use dls_format::PartKind;

use crate::symbol::{new_entry, symbol_of};

/// The parts reference, in Markdown.
pub fn parts_reference() -> String {
    let mut out = String::from(
        "# Parts reference\n\n\
         <!-- Made from the editor's palette: do not edit. To make it again, run\n     \
         DLS_UPDATE_DOCS=1 cargo test -p dls-gui --test docs -->\n\n\
         Every part in the editor's palette, in its groups. For each: what it does, how a circuit file \
         writes it with its default settings, and its pins with their widths in bits. Widths follow the \
         settings: a `width: 8` part has 8-bit pins where these have 4.\n\n\
         In a circuit file, settings left out take their defaults, so `And()` is a 2-input, 1-bit AND \
         gate. A chip is written `Chip(name: \"...\")`, with any parameters in `params`. \
         [Tutorial 5](5-command-line.md) shows how a circuit file uses parts.\n",
    );
    let groups = super::edit::palette();
    out.push_str("\n## Groups\n\n");
    for (group, _) in groups {
        out.push_str(&format!("* [{group}](#{})\n", anchor(group)));
    }
    for (group, entries) in groups {
        out.push_str(&format!("\n## {group}\n"));
        for entry in entries {
            let mut blocks = vec![format!("### {}", entry.label)];
            if !entry.help.is_empty() {
                blocks.push(sentence(&entry.help));
            }
            blocks.push(format!("`{}`", entry.kind.to_ron()));
            blocks.push(pins(&entry.kind));
            if let PartKind::Chip { name, .. } = &entry.kind {
                blocks.extend(params(name));
            }
            out.push_str(&format!("\n{}\n", blocks.join("\n\n")));
        }
    }
    out
}

/// A heading's anchor, as GitHub makes it.
fn anchor(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// `text` ending in a full stop. Its first letter stays as it is: it may
/// be a value, such as `vga`.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.ends_with(['.', '!', '?']) { text.to_string() } else { format!("{text}.") }
}

/// The pins of a part of `kind`, by direction, as a list.
fn pins(kind: &PartKind) -> String {
    let symbol = symbol_of(&new_entry(kind.clone()));
    let mut lines = Vec::new();
    for (dir, title) in [
        (PinDir::In, "Inputs"),
        (PinDir::Out, "Outputs"),
        (PinDir::InOut, "Both ways"),
        (PinDir::Pass, "Contacts"),
    ] {
        let named: Vec<String> = symbol
            .pins
            .iter()
            .filter(|p| p.dir == dir)
            .map(|p| format!("`{}` ({})", p.name, p.width))
            .collect();
        if !named.is_empty() {
            lines.push(format!("* {title}: {}", named.join(", ")));
        }
    }
    if lines.is_empty() { "No pins.".into() } else { lines.join("\n") }
}

/// A chip's parameters, as a table.
fn params(chip: &str) -> Option<String> {
    let info = dls_format::library::chip(chip)?;
    if info.params.is_empty() {
        return None;
    }
    let mut out = String::from("| Parameter | Default | What it sets |\n|---|---|---|");
    for p in info.params {
        let mut what = sentence(p.description);
        let lower = what.to_lowercase();
        if !p.choices.iter().all(|c| lower.contains(&c.to_lowercase())) {
            let choices: Vec<String> = p.choices.iter().map(|c| format!("`{c}`")).collect();
            what.push_str(&format!(" One of {}.", choices.join(", ")));
        }
        let default = if p.default.is_empty() { "none".to_string() } else { format!("`{}`", p.default) };
        out.push_str(&format!("\n| `{}` | {default} | {} |", p.name, what.replace('|', "\\|")));
    }
    Some(out)
}
