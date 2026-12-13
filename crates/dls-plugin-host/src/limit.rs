//! A limit on the work one call into a module may do, so that a part
//! that never returns is stopped rather than stopping the program.
//!
//! Neither wasmtime nor a browser gives one way to stop a module that
//! both have (a browser cannot interrupt a module at all), so the limit
//! is written into the module as it is loaded. [`limit`] gives the module
//! a counter, a global it exports as [`BUDGET`]; every function the
//! module exports fills it when called, and every turn of every loop
//! takes one from it and traps at zero. A function that calls itself
//! without end needs no counter: it runs out of stack, which traps too.
//!
//! The limit counts turns of loops rather than time, so a part runs the
//! same on a slow machine as on a fast one.

use wasmparser::{Encoding, ExternalKind, FunctionBody, Operator, Parser, Payload};

/// The name of the counter the module exports: zero after a call that
/// was stopped for running too long.
pub(crate) const BUDGET: &str = "dls_budget";

/// Turns of loops one call may make. A loop that does nothing makes this
/// many in about a second.
pub(crate) const TURNS: u32 = 1 << 30;

const GLOBAL_SECTION: u8 = 6;
const EXPORT_SECTION: u8 = 7;
const CODE_SECTION: u8 = 10;

/// Where a section comes in a module: sections are in this order, apart
/// from custom ones (`None`), which may be anywhere.
fn place(id: u8) -> Option<u8> {
    Some(match id {
        1..=5 => id,
        // Tags come between memories and globals.
        13 => 6,
        6..=9 => id + 1,
        // The data count comes before the code.
        12 => 11,
        10 | 11 => id + 2,
        _ => return None,
    })
}

/// Writes `v` as an unsigned LEB128 number.
fn put_number(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// How many bytes the LEB128 number at the start of `data` takes.
fn number_len(data: &[u8]) -> usize {
    data.iter().position(|b| b & 0x80 == 0).map_or(data.len(), |i| i + 1)
}

/// The bytes of `module` in `range`.
fn slice(module: &[u8], range: std::ops::Range<u64>) -> &[u8] {
    &module[range.start as usize..range.end as usize]
}

fn put_section(out: &mut Vec<u8>, id: u8, contents: &[u8]) {
    out.push(id);
    put_number(out, contents.len() as u32);
    out.extend_from_slice(contents);
}

/// `i32.const turns`, as a signed LEB128 number.
fn put_turns(out: &mut Vec<u8>, turns: u32) {
    out.push(0x41);
    let mut v = turns as i32 as i64;
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// The contents of a section of `count` entries, `entries`, and one more.
fn with_entry(count: u32, entries: &[u8], entry: &[u8]) -> Vec<u8> {
    let mut contents = Vec::with_capacity(entries.len() + entry.len() + 5);
    put_number(&mut contents, count + 1);
    contents.extend_from_slice(entries);
    contents.extend_from_slice(entry);
    contents
}

/// The counter: a global of its own, the module's number `index`.
struct Counter {
    index: u32,
    turns: u32,
}

impl Counter {
    /// Its entry in the global section: a mutable `i32` that starts full.
    fn global(&self) -> Vec<u8> {
        let mut entry = vec![0x7f, 0x01];
        put_turns(&mut entry, self.turns);
        entry.push(0x0b);
        entry
    }

    /// Its entry in the export section.
    fn export(&self) -> Vec<u8> {
        let mut entry = Vec::new();
        put_number(&mut entry, BUDGET.len() as u32);
        entry.extend_from_slice(BUDGET.as_bytes());
        entry.push(0x03);
        put_number(&mut entry, self.index);
        entry
    }

    /// Code that fills it: `i32.const turns`, `global.set`.
    fn fill(&self, out: &mut Vec<u8>) {
        put_turns(out, self.turns);
        out.push(0x24);
        put_number(out, self.index);
    }

    /// Code that traps if it is empty, and takes one from it otherwise.
    fn take(&self, out: &mut Vec<u8>) {
        // global.get, i32.eqz, if, unreachable, end
        out.push(0x23);
        put_number(out, self.index);
        out.extend_from_slice(&[0x45, 0x04, 0x40, 0x00, 0x0b]);
        // global.get, i32.const 1, i32.sub, global.set
        out.push(0x23);
        put_number(out, self.index);
        out.extend_from_slice(&[0x41, 0x01, 0x6b, 0x24]);
        put_number(out, self.index);
    }

    /// A function's body with the counter in it: taken from at the top
    /// of each loop, and filled first if the function is one the module
    /// exports (`entry`). Nothing else changes: the code is copied as it
    /// is, and a branch counts blocks, not bytes.
    fn body(&self, module: &[u8], body: &FunctionBody<'_>, entry: bool) -> Result<Vec<u8>, String> {
        let range = body.range();
        let mut copied = range.start as usize;
        let mut out = Vec::with_capacity((range.end - range.start) as usize + 16);
        let mut ops = body.get_operators_reader().map_err(|e| e.to_string())?;
        let mut copy_to = |out: &mut Vec<u8>, to: u64| {
            out.extend_from_slice(&module[copied..to as usize]);
            copied = to as usize;
        };
        if entry {
            // After the function's locals.
            copy_to(&mut out, ops.original_position());
            self.fill(&mut out);
        }
        while !ops.eof() {
            if let Operator::Loop { .. } = ops.read().map_err(|e| e.to_string())? {
                copy_to(&mut out, ops.original_position());
                self.take(&mut out);
            }
        }
        copy_to(&mut out, range.end);
        Ok(out)
    }
}

/// The module `module` with a limit of `turns` turns of its loops in each
/// call of a function it exports.
pub(crate) fn limit(module: &[u8], turns: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(module.len() + module.len() / 8 + 64);
    let mut counter = Counter { index: 0, turns };
    // Whether the global and export sections are written, with the
    // counter in them.
    let (mut has_global, mut has_export) = (false, false);
    // The functions the module exports, and the number of the next one
    // in the code section. A module that imports nothing has no others.
    let mut exported = Vec::new();
    let mut function = 0;
    // The code section in the making, and how many functions it is yet
    // to have.
    let mut code = Vec::new();
    let mut left = 0;
    for payload in Parser::new(0).parse_all(module) {
        let payload = payload.map_err(|e| e.to_string())?;
        // A module with no globals or exports gets a section for the
        // counter, before the first section that comes after it.
        let at = match &payload {
            Payload::End(_) => Some(u8::MAX),
            other => other.as_section().and_then(|(id, _)| place(id)),
        };
        if at.is_some_and(|at| at > place(GLOBAL_SECTION).unwrap()) && !has_global {
            put_section(&mut out, GLOBAL_SECTION, &with_entry(0, &[], &counter.global()));
            has_global = true;
        }
        if at.is_some_and(|at| at > place(EXPORT_SECTION).unwrap()) && !has_export {
            put_section(&mut out, EXPORT_SECTION, &with_entry(0, &[], &counter.export()));
            has_export = true;
        }
        match payload {
            Payload::Version { encoding: Encoding::Module, range, .. } => {
                out.extend_from_slice(slice(module, range));
            }
            Payload::Version { .. } => return Err("a component, not a module".into()),
            Payload::ImportSection(imports) if imports.count() > 0 => {
                return Err("the module imports something, and a plugin has all it needs in itself".into());
            }
            Payload::GlobalSection(globals) => {
                counter.index = globals.count();
                let contents = slice(module, globals.range());
                let entries = &contents[number_len(contents)..];
                put_section(
                    &mut out,
                    GLOBAL_SECTION,
                    &with_entry(globals.count(), entries, &counter.global()),
                );
                has_global = true;
            }
            Payload::ExportSection(exports) => {
                let range = exports.range();
                let count = exports.count();
                for export in exports {
                    let export = export.map_err(|e| e.to_string())?;
                    if export.name == BUDGET {
                        return Err(format!("the module exports {BUDGET}, a name kept for the program"));
                    }
                    if export.kind == ExternalKind::Func {
                        exported.push(export.index);
                    }
                }
                let contents = slice(module, range);
                let entries = &contents[number_len(contents)..];
                put_section(&mut out, EXPORT_SECTION, &with_entry(count, entries, &counter.export()));
                has_export = true;
            }
            Payload::CodeSectionStart { count, .. } => {
                code.clear();
                put_number(&mut code, count);
                left = count;
                if count == 0 {
                    put_section(&mut out, CODE_SECTION, &code);
                }
            }
            Payload::CodeSectionEntry(body) => {
                let body = counter.body(module, &body, exported.contains(&function))?;
                put_number(&mut code, body.len() as u32);
                code.extend_from_slice(&body);
                function += 1;
                left -= 1;
                if left == 0 {
                    put_section(&mut out, CODE_SECTION, &code);
                }
            }
            Payload::End(_) => {}
            other => {
                let (id, range) = other.as_section().ok_or("a part of the module that is not a section")?;
                put_section(&mut out, id, slice(module, range));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmparser::Validator;

    /// A module: its sections, as (id, contents).
    fn module(sections: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        for (id, contents) in sections {
            put_section(&mut out, *id, contents);
        }
        out
    }

    /// Sections, as (id, contents), and exports, as (name, index).
    type Sections = (Vec<(u8, Vec<u8>)>, Vec<(String, u32)>);

    /// The sections of `module` and its exports.
    fn sections(module: &[u8]) -> Sections {
        let (mut all, mut exports) = (Vec::new(), Vec::new());
        for payload in Parser::new(0).parse_all(module) {
            let payload = payload.unwrap();
            if let Payload::ExportSection(section) = &payload {
                for e in section.clone() {
                    let e = e.unwrap();
                    exports.push((e.name.to_string(), e.index));
                }
            }
            if let Some((id, range)) = payload.as_section() {
                all.push((id, slice(module, range).to_vec()));
            }
        }
        (all, exports)
    }

    // One type, () -> (); two functions of it; the second exported as "f".
    const TYPES: &[u8] = &[1, 0x60, 0, 0];
    const FUNCTIONS: &[u8] = &[2, 0, 0];
    const EXPORTS: &[u8] = &[1, 1, b'f', 0, 1];
    // The first is `loop br 0 end`; the second has a local, and calls it.
    const CODE: &[u8] = &[2, 7, 0, 0x03, 0x40, 0x0c, 0, 0x0b, 0x0b, 6, 1, 1, 0x7f, 0x10, 0, 0x0b];

    #[test]
    fn numbers_are_written_as_leb128() {
        let number = |v| {
            let mut out = Vec::new();
            put_number(&mut out, v);
            out
        };
        assert_eq!(number(0), [0]);
        assert_eq!(number(127), [0x7f]);
        assert_eq!(number(128), [0x80, 1]);
        assert_eq!(number(624485), [0xe5, 0x8e, 0x26]);
        assert_eq!(number_len(&[0xe5, 0x8e, 0x26, 0x80]), 3);
        let turns = |v| {
            let mut out = Vec::new();
            put_turns(&mut out, v);
            out
        };
        assert_eq!(turns(1), [0x41, 1]);
        // 64 needs a second byte, so as not to read as -64.
        assert_eq!(turns(64), [0x41, 0xc0, 0]);
        assert_eq!(turns(1 << 30), [0x41, 0x80, 0x80, 0x80, 0x80, 0x04]);
    }

    #[test]
    fn loops_count_and_exported_functions_fill_the_counter() {
        let plain = module(&[(1, TYPES), (3, FUNCTIONS), (7, EXPORTS), (10, CODE)]);
        Validator::new().validate_all(&plain).unwrap();
        let limited = limit(&plain, 1000).unwrap();
        Validator::new().validate_all(&limited).unwrap();
        let (all, exports) = sections(&limited);
        // The counter is the module's first global, in a section of its
        // own before the exports, and is exported.
        assert_eq!(all.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 3, 6, 7, 10]);
        assert_eq!(all[2].1, [1, 0x7f, 1, 0x41, 0xe8, 0x07, 0x0b]);
        assert_eq!(exports, [("f".to_string(), 1), (BUDGET.to_string(), 0)]);
        let take = [0x23, 0, 0x45, 0x04, 0x40, 0x00, 0x0b, 0x23, 0, 0x41, 1, 0x6b, 0x24, 0];
        let fill = [0x41, 0xe8, 0x07, 0x24, 0];
        let mut code = vec![2, 7 + take.len() as u8, 0, 0x03, 0x40];
        code.extend_from_slice(&take);
        code.extend_from_slice(&[0x0c, 0, 0x0b, 0x0b, 6 + fill.len() as u8, 1, 1, 0x7f]);
        code.extend_from_slice(&fill);
        code.extend_from_slice(&[0x10, 0, 0x0b]);
        assert_eq!(all[4].1, code);
    }

    #[test]
    fn the_counter_joins_the_globals_a_module_has() {
        // A global, exported as "g", and a custom section at the end.
        let globals: &[u8] = &[1, 0x7f, 0, 0x41, 5, 0x0b];
        let exports: &[u8] = &[2, 1, b'f', 0, 1, 1, b'g', 3, 0];
        let plain =
            module(&[(1, TYPES), (3, FUNCTIONS), (6, globals), (7, exports), (10, CODE), (0, b"\x04name")]);
        Validator::new().validate_all(&plain).unwrap();
        let limited = limit(&plain, 1).unwrap();
        Validator::new().validate_all(&limited).unwrap();
        let (all, exports) = sections(&limited);
        assert_eq!(all.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 3, 6, 7, 10, 0]);
        assert_eq!(all[2].1, [2, 0x7f, 0, 0x41, 5, 0x0b, 0x7f, 1, 0x41, 1, 0x0b]);
        assert_eq!(exports, [("f".to_string(), 1), ("g".to_string(), 0), (BUDGET.to_string(), 1)]);
        assert_eq!(all[5].1, b"\x04name");
    }

    #[test]
    fn a_module_of_nothing_gets_the_counter_too() {
        let limited = limit(&module(&[]), 7).unwrap();
        Validator::new().validate_all(&limited).unwrap();
        let (all, exports) = sections(&limited);
        assert_eq!(all.iter().map(|s| s.0).collect::<Vec<_>>(), [6, 7]);
        assert_eq!(exports, [(BUDGET.to_string(), 0)]);
    }

    #[test]
    fn what_cannot_be_limited_is_refused() {
        assert!(limit(b"nonsense", 1).is_err());
        // An import of a function of type 0.
        let imports: &[u8] = &[1, 1, b'm', 1, b'f', 0, 0];
        let importing = module(&[(1, TYPES), (2, imports)]);
        assert!(limit(&importing, 1).unwrap_err().contains("imports"));
        let exports: &[u8] = &[1, 10, b'd', b'l', b's', b'_', b'b', b'u', b'd', b'g', b'e', b't', 0, 0];
        let taken = module(&[(1, TYPES), (3, FUNCTIONS), (7, exports), (10, CODE)]);
        assert!(limit(&taken, 1).unwrap_err().contains("dls_budget"));
    }
}
