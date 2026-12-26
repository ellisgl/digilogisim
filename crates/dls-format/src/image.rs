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
use std::sync::Arc;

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

/// The raw bytes of `words` of `data_width` bits: what [`parse_binary`]
/// reads.
pub fn to_binary(words: &[u64], data_width: u32) -> Vec<u8> {
    let per_word = data_width.div_ceil(8).max(1) as usize;
    words.iter().flat_map(|w| w.to_le_bytes().into_iter().take(per_word)).collect()
}

/// An image file read into memory, to start a memory with in place of its
/// own: see [`crate::CircuitFile::set_image`].
#[derive(Clone, PartialEq, Eq)]
pub struct ImageFile {
    name: String,
    bytes: Arc<[u8]>,
}

impl ImageFile {
    /// An image file called `name`, which says whether it is text or
    /// binary, holding `bytes`.
    pub fn new(name: impl Into<String>, bytes: impl Into<Arc<[u8]>>) -> ImageFile {
        ImageFile { name: name.into(), bytes: bytes.into() }
    }

    /// Reads the image file at `path`.
    pub fn read(path: &Path) -> Result<ImageFile, String> {
        let bytes = read(path)?;
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        Ok(ImageFile::new(name, bytes))
    }

    /// The file's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What it holds.
    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// The words of `data_width` bits it holds.
    pub fn words(&self, data_width: u32) -> Result<Vec<u64>, String> {
        words(Path::new(&self.name), &self.bytes, data_width)
    }
}

impl std::fmt::Debug for ImageFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageFile({:?}, {} bytes)", self.name, self.bytes.len())
    }
}

/// The words in the image file `path`, which holds `bytes`: binary for
/// `.bin`, text otherwise.
fn words(path: &Path, bytes: &[u8], data_width: u32) -> Result<Vec<u64>, String> {
    let shown = path.display();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin")) {
        return Ok(parse_binary(bytes, data_width));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("image {shown}: not text (the name of a binary image ends in .bin)"))?;
    parse_text(text, data_width).map_err(|e| format!("image {shown}: {e}"))
}

/// Reads an image file, whatever is in it.
pub(crate) fn read(path: &Path) -> Result<Vec<u8>, String> {
    crate::files::read(path).map_err(|e| format!("cannot read image {}: {e}", path.display()))
}

/// Loads an image file: binary for `.bin`, text otherwise.
pub fn load(path: &Path, data_width: u32) -> Result<Vec<u64>, String> {
    words(path, &read(path)?, data_width)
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
        assert_eq!(to_binary(&[0x1234, 0x78], 16), [0x34, 0x12, 0x78, 0]);
        assert_eq!(to_binary(&[0xf, 1], 4), [0xf, 1]);
        for width in [1, 8, 12, 64] {
            let words = [1, 0, 1];
            assert_eq!(parse_binary(&to_binary(&words, width), width), words);
        }
    }
}
