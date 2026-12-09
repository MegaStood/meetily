//! A minimal ZIP writer: enough to package a Word document.
//!
//! Files are stored without compression, which every ZIP reader accepts and
//! keeps this crate free of dependencies. A memo is text, so the size cost
//! is small.

/// Builds a ZIP archive in memory.
#[derive(Debug, Default)]
pub(crate) struct ZipWriter {
    bytes: Vec<u8>,
    directory: Vec<u8>,
    entries: u16,
}

const LOCAL_FILE_HEADER: u32 = 0x0403_4b50;
const CENTRAL_FILE_HEADER: u32 = 0x0201_4b50;
const END_OF_CENTRAL_DIRECTORY: u32 = 0x0605_4b50;
/// ZIP specification 2.0, the lowest version every reader understands.
const VERSION: u16 = 20;
const METHOD_STORED: u16 = 0;
/// 1980-01-01 00:00, a fixed time so the same memo always gives the same file.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021;

impl ZipWriter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Adds a file. `name` uses forward slashes and must be ASCII.
    pub(crate) fn add(&mut self, name: &str, data: &[u8]) {
        debug_assert!(name.is_ascii());
        let offset = self.bytes.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;

        // The fields the local header and the directory entry share.
        let mut common = Vec::with_capacity(26);
        put_u16(&mut common, VERSION);
        put_u16(&mut common, 0); // flags
        put_u16(&mut common, METHOD_STORED);
        put_u16(&mut common, DOS_TIME);
        put_u16(&mut common, DOS_DATE);
        put_u32(&mut common, crc);
        put_u32(&mut common, size); // compressed size
        put_u32(&mut common, size); // uncompressed size
        put_u16(&mut common, name.len() as u16);
        put_u16(&mut common, 0); // extra field length

        put_u32(&mut self.bytes, LOCAL_FILE_HEADER);
        self.bytes.extend_from_slice(&common);
        self.bytes.extend_from_slice(name.as_bytes());
        self.bytes.extend_from_slice(data);

        put_u32(&mut self.directory, CENTRAL_FILE_HEADER);
        put_u16(&mut self.directory, VERSION); // version made by
        self.directory.extend_from_slice(&common);
        put_u16(&mut self.directory, 0); // comment length
        put_u16(&mut self.directory, 0); // disk number
        put_u16(&mut self.directory, 0); // internal attributes
        put_u32(&mut self.directory, 0); // external attributes
        put_u32(&mut self.directory, offset);
        self.directory.extend_from_slice(name.as_bytes());

        self.entries += 1;
    }

    /// Appends the directory and returns the finished archive.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        let directory_offset = self.bytes.len() as u32;
        let directory_size = self.directory.len() as u32;
        self.bytes.append(&mut self.directory);

        put_u32(&mut self.bytes, END_OF_CENTRAL_DIRECTORY);
        put_u16(&mut self.bytes, 0); // this disk
        put_u16(&mut self.bytes, 0); // disk with the directory
        put_u16(&mut self.bytes, self.entries);
        put_u16(&mut self.bytes, self.entries);
        put_u32(&mut self.bytes, directory_size);
        put_u32(&mut self.bytes, directory_offset);
        put_u16(&mut self.bytes, 0); // comment length
        self.bytes
    }
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// CRC-32 as used by ZIP (IEEE 802.3, reflected, polynomial 0xEDB88320).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Reads back an archive written by [`ZipWriter`], checking sizes and
/// checksums on the way. Test support for this module and the Word writer.
#[cfg(test)]
pub(crate) fn read_stored(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
    let u16_at = |at: usize| u16::from_le_bytes([archive[at], archive[at + 1]]) as usize;
    let u32_at = |at: usize| {
        u32::from_le_bytes([
            archive[at],
            archive[at + 1],
            archive[at + 2],
            archive[at + 3],
        ])
    };

    let end = archive.len() - 22;
    assert_eq!(u32_at(end), END_OF_CENTRAL_DIRECTORY);
    let count = u16_at(end + 10);
    let directory_size = u32_at(end + 12) as usize;
    let mut at = u32_at(end + 16) as usize;
    assert_eq!(at + directory_size, end);

    let mut files = Vec::new();
    for _ in 0..count {
        assert_eq!(u32_at(at), CENTRAL_FILE_HEADER);
        assert_eq!(u16_at(at + 10), usize::from(METHOD_STORED));
        let crc = u32_at(at + 16);
        let size = u32_at(at + 24) as usize;
        let name_len = u16_at(at + 28);
        let local = u32_at(at + 42) as usize;
        let name = String::from_utf8(archive[at + 46..at + 46 + name_len].to_vec()).unwrap();

        assert_eq!(u32_at(local), LOCAL_FILE_HEADER);
        assert_eq!(u32_at(local + 14), crc);
        assert_eq!(u32_at(local + 18) as usize, size);
        assert_eq!(u16_at(local + 26), name_len);
        let data_at = local + 30 + name_len + u16_at(local + 28);
        assert_eq!(&archive[local + 30..local + 30 + name_len], name.as_bytes());
        let data = archive[data_at..data_at + size].to_vec();
        assert_eq!(crc32(&data), crc, "{name}");

        files.push((name, data));
        at += 46 + name_len;
    }
    assert_eq!(at, end);
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_standard_check_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }

    #[test]
    fn files_come_back_out_in_order_with_their_contents() {
        let mut zip = ZipWriter::new();
        zip.add("a.txt", b"hello");
        zip.add("dir/b.xml", "<x>\u{4f60}\u{597d}</x>".as_bytes());
        zip.add("empty", b"");
        let archive = zip.finish();

        assert_eq!(&archive[..4], b"PK\x03\x04");
        assert_eq!(
            read_stored(&archive),
            vec![
                ("a.txt".to_string(), b"hello".to_vec()),
                ("dir/b.xml".to_string(), "<x>你好</x>".as_bytes().to_vec()),
                ("empty".to_string(), Vec::new()),
            ]
        );
    }

    #[test]
    fn the_same_input_always_gives_the_same_archive() {
        let build = || {
            let mut zip = ZipWriter::new();
            zip.add("a.txt", b"hello");
            zip.finish()
        };
        assert_eq!(build(), build());
    }

    #[test]
    fn an_archive_without_files_is_just_the_end_record() {
        let archive = ZipWriter::new().finish();
        assert_eq!(archive.len(), 22);
        assert!(read_stored(&archive).is_empty());
    }
}
