//! Memory images: the initial contents of ROM and RAM.
//!
//! * **Text** (any extension but `.bin`): hex words separated by spaces,
//!   commas or newlines, with an optional `0x` prefix. `N*word` repeats a
//!   word N times (N in decimal). `#` and `//` start comments. A first line
//!   of `v2.0 raw` (Logisim's image header) is skipped. The same syntax is
//!   used for contents written inline in a circuit file.
//! * **Binary** (`.bin`): raw bytes. Words wider than 8 bits take several
//!   bytes each, least significant first.

use std::path::Path;

/// Parses image text into words. Each word must fit in `data_width` bits.
pub fn parse_text(text: &str, data_width: u32) -> Result<Vec<u64>, String> {
    let limit = if data_width >= 64 { u64::MAX } else { (1u64 << data_width) - 1 };
    let mut words = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let line = line.split("//").next().unwrap_or("");
        if n == 0 && line.trim() == "v2.0 raw" {
            continue;
        }
        for token in line.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()) {
            let at = || format!("line {}: {token:?}", n + 1);
            let (count, word) = match token.split_once('*') {
                Some((c, w)) => (c.parse::<usize>().map_err(|_| format!("{}: bad repeat count", at()))?, w),
                None => (1, token),
            };
            let digits = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")).unwrap_or(word);
            let value = u64::from_str_radix(digits, 16).map_err(|_| format!("{}: not a hex number", at()))?;
            if value > limit {
                return Err(format!("{}: does not fit in {data_width} bits", at()));
            }
            if words.len() + count > 1 << 24 {
                return Err(format!("{}: image too large", at()));
            }
            words.extend(std::iter::repeat_n(value, count));
        }
    }
    Ok(words)
}

/// Splits raw bytes into words of `data_width` bits, least significant byte
/// first.
pub fn parse_binary(bytes: &[u8], data_width: u32) -> Vec<u64> {
    let per_word = data_width.div_ceil(8).max(1) as usize;
    let mask = if data_width >= 64 { u64::MAX } else { (1u64 << data_width) - 1 };
    bytes
        .chunks(per_word)
        .map(|chunk| chunk.iter().rev().fold(0u64, |w, &b| (w << 8) | b as u64) & mask)
        .collect()
}

/// Loads an image file: binary for `.bin`, text otherwise.
pub fn load(path: &Path, data_width: u32) -> Result<Vec<u64>, String> {
    let shown = path.display();
    let binary = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin"));
    if binary {
        let bytes = crate::files::read(path).map_err(|e| format!("cannot read image {shown}: {e}"))?;
        Ok(parse_binary(&bytes, data_width))
    } else {
        let text =
            crate::files::read_to_string(path).map_err(|e| format!("cannot read image {shown}: {e}"))?;
        parse_text(&text, data_width).map_err(|e| format!("image {shown}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_images() {
        let text = "v2.0 raw\n1e 0x2F, ff # comment\n3*0 // more\n2*a5\n";
        assert_eq!(parse_text(text, 8).unwrap(), [0x1e, 0x2f, 0xff, 0, 0, 0, 0xa5, 0xa5]);
        assert!(parse_text("100", 8).unwrap_err().contains("does not fit"));
        assert!(parse_text("zz", 8).unwrap_err().contains("line 1"));
        assert!(parse_text("x*1", 8).is_err());
        assert_eq!(parse_text("", 8).unwrap(), Vec::<u64>::new());
    }

    #[test]
    fn binary_images() {
        assert_eq!(parse_binary(&[1, 2, 3], 8), [1, 2, 3]);
        assert_eq!(parse_binary(&[0x34, 0x12, 0x78], 16), [0x1234, 0x78]);
        assert_eq!(parse_binary(&[0xff], 4), [0xf]);
    }
}
