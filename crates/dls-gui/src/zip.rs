//! Writes zip archives, to give several files to a browser as one
//! download. The files are stored as they are, not compressed.

/// The checksum that zip files use (CRC-32).
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg()))
    })
}

/// An archive of `files`: the path of each, with `/` between its parts,
/// and its contents.
pub fn archive<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    let mut count = 0u16;
    for (name, data) in files {
        let start = out.len() as u32;
        let size = (data.len() as u32).to_le_bytes();
        // What the archive's directory has of a file, and the file's own
        // header too.
        let mut about = Vec::new();
        about.extend(20u16.to_le_bytes()); // Needs version 2.0 to read.
        about.extend(0x0800u16.to_le_bytes()); // The name is UTF-8.
        about.extend(0u16.to_le_bytes()); // Stored.
        about.extend([0, 0, 0x21, 0]); // Midnight, 1 January 1980.
        about.extend(crc32(data).to_le_bytes());
        about.extend(size);
        about.extend(size);
        about.extend((name.len() as u16).to_le_bytes());
        about.extend(0u16.to_le_bytes()); // Nothing extra.

        out.extend(b"PK\x03\x04");
        out.extend(&about);
        out.extend(name.as_bytes());
        out.extend(data);

        directory.extend(b"PK\x01\x02");
        directory.extend(20u16.to_le_bytes()); // Made by version 2.0.
        directory.extend(&about);
        directory.extend([0; 10]); // No comment, first disk, no attributes.
        directory.extend(start.to_le_bytes());
        directory.extend(name.as_bytes());
        count += 1;
    }
    let start = out.len() as u32;
    let size = directory.len() as u32;
    out.extend(directory);
    out.extend(b"PK\x05\x06");
    out.extend([0; 4]); // One disk.
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes()); // No comment.
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_the_usual_one() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn the_directory_says_where_each_file_is() {
        let zip = archive([("a.txt", &b"one"[..]), ("parts/b.txt", &b"three"[..])]);
        let word = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap()) as usize;
        let end = zip.len() - 22;
        assert_eq!(&zip[end..end + 4], b"PK\x05\x06");
        assert_eq!(word(end + 16) + word(end + 12), end);
        let mut at = word(end + 16);
        for (name, data) in [("a.txt", "one"), ("parts/b.txt", "three")] {
            assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
            assert_eq!(&zip[at + 46..at + 46 + name.len()], name.as_bytes());
            assert_eq!(word(at + 24), data.len());
            let file = word(at + 42);
            assert_eq!(&zip[file..file + 4], b"PK\x03\x04");
            let contents = file + 30 + name.len();
            assert_eq!(&zip[contents..contents + data.len()], data.as_bytes());
            at += 46 + name.len();
        }
        assert_eq!(at, end);
        // For a look at it with another program.
        if let Ok(path) = std::env::var("DLS_ZIP") {
            std::fs::write(path, &zip).unwrap();
        }
    }
}
