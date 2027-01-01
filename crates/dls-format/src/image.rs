//! Memory images: the initial contents of ROM and RAM.
//!
//! * **Text** (any extension but `.bin`): hex words separated by spaces,
//!   commas or newlines, with an optional `0x` prefix. `N*word` repeats a
//!   word N times (N in decimal). `#` and `//` start comments. A first line
//!   of `v2.0 raw` (Logisim's image header) is skipped. The same syntax is
//!   used for contents written inline in a circuit file. After a first line
//!   that starts with `v3.0 hex words` (Logisim-evolution's), a line may
//!   start with the address of its first word, as in `01f0: 12 34`; what is
//!   left out before it is 0.
//! * **Intel HEX** (any extension but `.bin`; the first line starts with a
//!   colon): bytes with their addresses, as assemblers and EPROM programmers
//!   write them. An address beyond the memory lands where the chip would put
//!   it: a 2 KB ROM has no more than 11 address lines, so what is for `F800`
//!   is its first byte. What is left out is 0.
//! * **Binary** (`.bin`): raw bytes. Words wider than 8 bits take several
//!   bytes each, least significant first unless the memory says otherwise
//!   (its `byte_order`, which goes for Intel HEX too).

use std::path::Path;
use std::sync::Arc;

use crate::ByteOrder;

/// How a memory takes the words in an image file.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    /// Bits in a word.
    pub data_width: u32,
    /// Words the memory holds, if that is known.
    pub size: Option<usize>,
    pub byte_order: ByteOrder,
}

impl Layout {
    /// Bytes each word takes in a file of bytes.
    fn per_word(&self) -> usize {
        self.data_width.div_ceil(8).max(1) as usize
    }

    /// The words in `bytes`.
    fn words(&self, bytes: &[u8]) -> Vec<u64> {
        match self.byte_order {
            ByteOrder::LowFirst => parse_binary(bytes, self.data_width),
            ByteOrder::HighFirst => {
                let per_word = self.per_word();
                // (A last word with bytes missing has its first ones.)
                let whole = bytes.len().next_multiple_of(per_word);
                let mut turned = bytes.to_vec();
                turned.resize(whole, 0);
                turned.chunks_mut(per_word).for_each(<[u8]>::reverse);
                parse_binary(&turned, self.data_width)
            }
        }
    }
}

/// The most words a text may stand for.
const MOST_WORDS: usize = 1 << 24;

/// Parses image text into words. Each word must fit in `data_width` bits.
pub fn parse_text(text: &str, data_width: u32) -> Result<Vec<u64>, String> {
    let limit = if data_width >= 64 { u64::MAX } else { (1u64 << data_width) - 1 };
    let mut words = Vec::new();
    let mut may_have_addresses = false;
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let mut line = line.split("//").next().unwrap_or("");
        if n == 0 && line.trim() == "v2.0 raw" {
            continue;
        }
        if n == 0 && line.trim().starts_with("v3.0 hex") {
            if !line.trim().starts_with("v3.0 hex words") {
                return Err("an image of bytes: save it as \"v3.0 hex words\" or \"v2.0 raw\"".into());
            }
            may_have_addresses = true;
            continue;
        }
        if may_have_addresses && let Some((address, rest)) = line.split_once(':') {
            let at = |why: &str| format!("line {}: {:?}: {why}", n + 1, address.trim());
            let digits = address.trim().trim_start_matches("0x");
            let address = usize::from_str_radix(digits, 16).map_err(|_| at("not an address"))?;
            if address < words.len() {
                return Err(at("the addresses have to go up"));
            }
            if address > MOST_WORDS {
                return Err(at("image too large"));
            }
            words.resize(address, 0);
            // Two spaces start what the words are as text.
            line = rest.trim_start().split("  ").next().unwrap_or("");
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
            if words.len() + count > MOST_WORDS {
                return Err(format!("{}: image too large", at()));
            }
            words.extend(std::iter::repeat_n(value, count));
        }
    }
    Ok(words)
}

/// True if `text` is an Intel HEX file: its first record starts with a colon.
fn is_intel_hex(text: &str) -> bool {
    text.trim_start().starts_with(':')
}

/// Parses an Intel HEX file into the bytes of a memory of `size` bytes, if
/// that is known; else into as many as the addresses go up to.
pub fn parse_intel_hex(text: &str, size: Option<usize>) -> Result<Vec<u8>, String> {
    let most = size.unwrap_or(MOST_WORDS).min(8 * MOST_WORDS);
    let mut bytes: Vec<Option<u8>> = Vec::new();
    // What extended address records add to the addresses after them.
    let mut base = 0usize;
    // Addresses go around within 64 KB after a segment's record.
    let mut segment = true;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let at = |why: &str| format!("line {}: {why}", n + 1);
        let digits =
            line.strip_prefix(':').ok_or_else(|| at("a record of an Intel HEX file starts with `:`"))?;
        let record = hex_bytes(digits).ok_or_else(|| at("not pairs of hex digits"))?;
        let &[count, high, low, kind, ref rest @ ..] = &record[..] else {
            return Err(at("the record is too short"));
        };
        if rest.len() != count as usize + 1 {
            return Err(at(&format!(
                "the record says {count} bytes, and has {}",
                rest.len().saturating_sub(1)
            )));
        }
        if record.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != 0 {
            return Err(at("the checksum is wrong: the file is damaged"));
        }
        let data = &rest[..count as usize];
        let offset = (high as usize) << 8 | low as usize;
        match (kind, data) {
            (0, _) => {
                for (i, &byte) in data.iter().enumerate() {
                    let address =
                        if segment { base + ((offset + i) & 0xffff) } else { base.wrapping_add(offset + i) };
                    let place = size.map_or(address, |size| address % size.max(1));
                    if place >= most {
                        return Err(at(&format!("address {address:X}: image too large")));
                    }
                    if place >= bytes.len() {
                        bytes.resize(place + 1, None);
                    }
                    if bytes[place].replace(byte).is_some_and(|before| before != byte) {
                        return Err(at(&match size {
                            Some(size) if address >= size => {
                                format!(
                                    "address {address:X}: the image does not fit in the memory's {size} bytes"
                                )
                            }
                            _ => format!("address {address:X} is given twice"),
                        }));
                    }
                }
            }
            (1, _) => return Ok(bytes.into_iter().map(Option::unwrap_or_default).collect()),
            (2, &[high, low]) => (base, segment) = ((high as usize) << 12 | (low as usize) << 4, true),
            (4, &[high, low]) => (base, segment) = ((high as usize) << 24 | (low as usize) << 16, false),
            // Where a program starts, which is the CPU's business.
            (3 | 5, _) => {}
            _ => return Err(at(&format!("a record of type {kind:02X} with {count} bytes is unknown"))),
        }
    }
    Err("the last record (`:00000001FF`) is missing: the file is cut off".into())
}

/// The bytes that pairs of hex digits stand for.
fn hex_bytes(digits: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let pairs = digits.as_bytes().chunks(2);
    pairs.map(|p| Some(digit(p[0])? << 4 | digit(*p.get(1)?)?)).collect()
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

    /// The words it holds.
    pub fn words(&self, layout: Layout) -> Result<Vec<u64>, String> {
        words(Path::new(&self.name), &self.bytes, layout)
    }
}

impl std::fmt::Debug for ImageFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageFile({:?}, {} bytes)", self.name, self.bytes.len())
    }
}

/// The words in the image file `path`, which holds `bytes`: binary for
/// `.bin`, text otherwise.
fn words(path: &Path, bytes: &[u8], layout: Layout) -> Result<Vec<u64>, String> {
    let shown = path.display();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin")) {
        return Ok(layout.words(bytes));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("image {shown}: not text (the name of a binary image ends in .bin)"))?;
    let words = if is_intel_hex(text) {
        let size = layout.size.map(|s| s.saturating_mul(layout.per_word()));
        parse_intel_hex(text, size).map(|bytes| layout.words(&bytes))
    } else {
        parse_text(text, layout.data_width)
    };
    words.map_err(|e| format!("image {shown}: {e}"))
}

/// Reads an image file, whatever is in it.
pub(crate) fn read(path: &Path) -> Result<Vec<u8>, String> {
    crate::files::read(path).map_err(|e| format!("cannot read image {}: {e}", path.display()))
}

/// Loads an image file: binary for `.bin`, text otherwise.
pub fn load(path: &Path, layout: Layout) -> Result<Vec<u64>, String> {
    words(path, &read(path)?, layout)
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
    fn text_images_with_addresses() {
        let plain = "v3.0 hex words plain\n1 2\nff\n";
        assert_eq!(parse_text(plain, 8).unwrap(), [1, 2, 0xff]);
        let text = "v3.0 hex words addressed\n0: 01 02  .:\n004: 05\n0x5: ff # end\n";
        assert_eq!(parse_text(text, 8).unwrap(), [1, 2, 0, 0, 5, 0xff]);
        let fails = |lines: &str| parse_text(&format!("v3.0 hex words\n{lines}"), 8).unwrap_err();
        assert!(fails("0: 1 2\n1: 3").contains("line 3"));
        assert!(fails("fffffff: 1").contains("too large"));
        assert!(fails("g: 1").contains("not an address"));
        assert!(parse_text("v3.0 hex bytes plain\n0102", 8).unwrap_err().contains("hex words"));
    }

    /// A record with its length and checksum filled in.
    fn record(kind: u8, address: u16, data: &[u8]) -> String {
        let mut bytes = vec![data.len() as u8, (address >> 8) as u8, address as u8, kind];
        bytes.extend(data);
        bytes.push(bytes.iter().fold(0u8, |sum, b| sum.wrapping_sub(*b)));
        format!(":{}\r\n", bytes.iter().map(|b| format!("{b:02X}")).collect::<String>())
    }

    #[test]
    fn intel_hex_images() {
        let end = ":00000001FF\n";
        let hex = |records: &[String], size| parse_intel_hex(&(records.concat() + end), size);
        // The example that the format's descriptions use.
        let known = ":10010000214601360121470136007EFE09D2190140\n:00000001FF\n";
        let bytes = parse_intel_hex(known, None).unwrap();
        assert_eq!((bytes.len(), bytes[0xff], bytes[0x100], bytes[0x10f]), (0x110, 0, 0x21, 0x01));

        // Records in any order, with a gap.
        let two = [record(0, 4, &[5, 6]), record(0, 0, &[1, 2])];
        assert_eq!(hex(&two, None).unwrap(), [1, 2, 0, 0, 5, 6]);
        // For a CPU's addresses: the ROM sees only as many of their bits as it has.
        assert_eq!(hex(&[record(0, 0xf800, &[1, 2])], Some(0x800)).unwrap(), [1, 2]);
        assert_eq!(hex(&[record(0, 0xfffe, &[1, 2])], Some(4)).unwrap(), [0, 0, 1, 2]);
        // Extended addresses, by segment and linear; start addresses say nothing.
        let far = [record(2, 0, &[0x10, 0]), record(0, 1, &[7]), record(3, 0, &[0, 0, 0, 0])];
        assert_eq!(hex(&far, None).unwrap().len(), 0x10002);
        let far = [record(4, 0, &[0, 2]), record(0, 1, &[7]), record(5, 0, &[0, 0, 0, 0])];
        assert_eq!(hex(&far, None).unwrap().len(), 0x20002);
        assert_eq!(hex(&[record(4, 0, &[0x80, 0]), record(0, 1, &[7])], Some(4)).unwrap(), [0, 7]);

        let fails = |text: &str, size, why: &str| {
            let error = parse_intel_hex(text, size).unwrap_err();
            assert!(error.contains(why), "{text}: {error}");
        };
        fails(":0100000001FF\n:00000001FF", None, "line 1: the checksum is wrong");
        fails(":0200000001FD", None, "the record says 2 bytes, and has 1");
        fails(":010", None, "not pairs of hex digits");
        fails(":0100", None, "too short");
        fails(&record(9, 0, &[]), None, "a record of type 09");
        fails(&record(4, 0, &[1]), None, "a record of type 04 with 1 bytes");
        fails(&record(0, 0, &[1]), None, "cut off");
        fails(&(record(0, 0, &[1]) + "12"), None, "line 2: a record of an Intel HEX file starts with `:`");
        fails(&(record(0, 0, &[1]) + &record(0, 0, &[2])), None, "address 0 is given twice");
        fails(
            &record(0, 0, &[1, 2, 3]),
            Some(2),
            "address 2: the image does not fit in the memory's 2 bytes",
        );
        fails(&(record(4, 0, &[0x80, 0]) + &record(0, 0, &[1])), None, "address 80000000: image too large");

        // Found by what is in the file, and split into words as raw bytes are.
        let file = ImageFile::new("rom.hex", (record(0, 0, &[0x34, 0x12, 0x78, 0x56]) + end).into_bytes());
        let layout = |size, byte_order| Layout { data_width: 16, size: Some(size), byte_order };
        assert_eq!(file.words(layout(8, ByteOrder::LowFirst)).unwrap(), [0x1234, 0x5678]);
        assert_eq!(file.words(layout(8, ByteOrder::HighFirst)).unwrap(), [0x3412, 0x7856]);
        let small = file.words(layout(1, ByteOrder::LowFirst)).unwrap_err();
        assert!(small.contains("rom.hex: line 1: address 2"), "{small}");
    }

    #[test]
    fn bytes_go_into_words_in_either_order() {
        let words = |name: &str, bytes: &[u8], data_width, byte_order| {
            ImageFile::new(name, bytes).words(Layout { data_width, size: None, byte_order }).unwrap()
        };
        use ByteOrder::*;
        assert_eq!(words("a.bin", &[1, 2, 3, 4], 16, LowFirst), [0x0201, 0x0403]);
        assert_eq!(words("a.bin", &[1, 2, 3, 4], 16, HighFirst), [0x0102, 0x0304]);
        assert_eq!(words("a.bin", &[1, 2, 3, 4], 32, HighFirst), [0x01020304]);
        // The bits that a word does not have are its highest, and a last
        // word that is cut off has the bytes that come first.
        assert_eq!(words("a.bin", &[0xf1, 2, 3], 12, HighFirst), [0x102, 0x300]);
        // A byte is a byte, and text has its words as they are.
        assert_eq!(words("a.bin", &[1, 2], 8, HighFirst), [1, 2]);
        assert_eq!(words("a.hex", b"1234", 16, HighFirst), [0x1234]);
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
