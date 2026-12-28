//! Zip files: reading any ordinary one, and writing small ones uncompressed. For the settings
//! file and for release packages, in place of a dependency.

use crate::{Error, Result};

/// A file inside an archive that is held in memory.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    name: &'a [u8],
    /// Unpacked size, as the archive states it.
    pub size: u32,
    crc: u32,
    method: u16,
    encrypted: bool,
    data: &'a [u8],
}

const LOCAL: u32 = 0x0403_4B50;
const CENTRAL: u32 = 0x0201_4B50;
const END: u32 = 0x0605_4B50;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

fn bad(what: &str) -> Error {
    Error::invalid(format!("The zip file is damaged: {what}."))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..)?.first_chunk().map(|b| u16::from_le_bytes(*b))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..)?.first_chunk().map(|b| u32::from_le_bytes(*b))
}

/// Lists what is in an archive. Folders are listed too; their names end in a slash.
pub fn entries(archive: &[u8]) -> Result<Vec<Entry<'_>>> {
    // The end record is last, before a comment of up to 64 KB.
    let first = archive.len().saturating_sub(22 + 0xFFFF);
    let end = (first..=archive.len().saturating_sub(22)).rev().find(|&at| u32_at(archive, at) == Some(END));
    let end = end.ok_or_else(|| Error::invalid("This is not a zip file."))?;
    let read = || {
        let count = u16_at(archive, end + 10)?;
        let mut at = u32_at(archive, end + 16)? as usize;
        let mut entries = Vec::with_capacity(count.into());
        for _ in 0..count {
            if u32_at(archive, at)? != CENTRAL {
                return None;
            }
            let long = |offset| u32_at(archive, at + offset);
            let short = |offset| u16_at(archive, at + offset).map(usize::from);
            let name_length = short(28)?;
            let local = long(42)? as usize;
            if u32_at(archive, local)? != LOCAL {
                return None;
            }
            let data =
                local + 30 + usize::from(u16_at(archive, local + 26)?) + usize::from(u16_at(archive, local + 28)?);
            entries.push(Entry {
                name: archive.get(at + 46..at + 46 + name_length)?,
                size: long(24)?,
                crc: long(16)?,
                method: u16_at(archive, at + 10)?,
                encrypted: short(8)? & 1 != 0,
                data: archive.get(data..)?.get(..long(20)? as usize)?,
            });
            at += 46 + name_length + short(30)? + short(32)?;
        }
        Some(entries)
    };
    read().ok_or_else(|| bad("its list of files does not add up"))
}

impl Entry<'_> {
    /// The name, with folders separated by `/`. It comes from the file: check where it points
    /// before writing anything there.
    pub fn name(&self) -> String {
        String::from_utf8_lossy(self.name).replace('\\', "/")
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.name.last(), Some(b'/' | b'\\'))
    }

    /// The unpacked content, checked against its size and checksum. Refuses more than `limit`.
    pub fn read(&self, limit: usize) -> Result<Vec<u8>> {
        let size = self.size as usize;
        if size > limit {
            return Err(Error::invalid(format!("'{}' in the zip file is too large.", self.name())));
        }
        let content = match self.method {
            _ if self.encrypted => return Err(Error::invalid("The zip file is encrypted.")),
            STORED => self.data.to_vec(),
            DEFLATED => inflate(self.data, size).ok_or_else(|| bad("its content does not unpack"))?,
            _ => return Err(Error::invalid("The zip file uses a compression this program does not know.")),
        };
        if content.len() != size || crc32(&content) != self.crc {
            return Err(bad("the content does not match its checksum"));
        }
        Ok(content)
    }
}

/// An archive with these files, uncompressed.
pub fn write(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::with_capacity(files.iter().map(|(n, c)| c.len() + 2 * n.len() + 76).sum::<usize>() + 22);
    let mut list = Vec::new();
    for (name, content) in files {
        let offset = out.len() as u32;
        let size = content.len() as u32;
        // Version 2.0, UTF-8 names, stored, 1980-01-01 00:00.
        let mut header = Vec::with_capacity(26);
        for v in [20u16, 0x0800, STORED, 0, 0x0021] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc32(content), size, size] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        header.extend_from_slice(&(name.len() as u16).to_le_bytes());
        header.extend_from_slice(&[0, 0]);

        out.extend_from_slice(&LOCAL.to_le_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(content);

        list.extend_from_slice(&CENTRAL.to_le_bytes());
        list.extend_from_slice(&[20, 0]);
        list.extend_from_slice(&header);
        list.extend_from_slice(&[0; 10]);
        list.extend_from_slice(&offset.to_le_bytes());
        list.extend_from_slice(name.as_bytes());
    }
    let (start, count) = (out.len() as u32, files.len() as u16);
    out.extend_from_slice(&list);
    out.extend_from_slice(&END.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&(list.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

/// Eight bytes at a time ("slicing by 8"): a release package is megabytes.
fn crc32(bytes: &[u8]) -> u32 {
    static TABLES: [[u32; 256]; 8] = {
        let mut tables = [[0u32; 256]; 8];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                bit += 1;
            }
            tables[0][i] = c;
            i += 1;
        }
        let mut t = 1;
        while t < 8 {
            let mut i = 0;
            while i < 256 {
                let c = tables[t - 1][i];
                tables[t][i] = (c >> 8) ^ tables[0][(c & 0xFF) as usize];
                i += 1;
            }
            t += 1;
        }
        tables
    };
    let (chunks, rest) = bytes.as_chunks::<8>();
    let crc = chunks.iter().fold(!0u32, |crc, chunk| {
        let v = (u64::from_le_bytes(*chunk) ^ u64::from(crc)).to_le_bytes();
        v.iter().enumerate().fold(0, |c, (i, &b)| c ^ TABLES[7 - i][usize::from(b)])
    });
    !rest.iter().fold(crc, |crc, &b| (crc >> 8) ^ TABLES[0][((crc ^ u32::from(b)) & 0xFF) as usize])
}

// ------------------------------------------------------------------ inflate (RFC 1951)

struct Bits<'a> {
    source: &'a [u8],
    buffer: u64,
    count: u32,
}

impl Bits<'_> {
    /// Tops up to at least 56 bits, or whatever is left.
    fn fill(&mut self) {
        if let Some(next) = self.source.first_chunk::<8>() {
            self.buffer |= u64::from_le_bytes(*next) << self.count;
            let bytes = (63 - self.count) / 8;
            self.source = &self.source[bytes as usize..];
            self.count += bytes * 8;
        } else {
            while self.count <= 56
                && let Some((&byte, rest)) = self.source.split_first()
            {
                self.buffer |= u64::from(byte) << self.count;
                self.source = rest;
                self.count += 8;
            }
        }
    }

    fn drop(&mut self, count: u32) -> Option<()> {
        self.count = self.count.checked_sub(count)?;
        self.buffer >>= count;
        Some(())
    }

    /// Up to 16 bits, from what `fill` has put there.
    fn take(&mut self, count: u32) -> Option<usize> {
        let value = self.buffer & ((1 << count) - 1);
        self.drop(count)?;
        Some(value as usize)
    }
}

/// How many bits the first look-up covers. Longer codes are rare and decoded bit by bit.
const FAST_BITS: u32 = 10;

struct Codes {
    /// By the next bits: symbol and length, or zero for a longer code.
    fast: [u16; 1 << FAST_BITS],
    /// How many codes there are of each length, and the symbols in code order.
    counts: [u16; 16],
    symbols: [u16; 288],
}

impl Codes {
    fn new(lengths: &[u8]) -> Option<Self> {
        let mut codes = Self { fast: [0; 1 << FAST_BITS], counts: [0; 16], symbols: [0; 288] };
        for &length in lengths {
            codes.counts[usize::from(length)] += 1;
        }
        codes.counts[0] = 0;

        let (mut next, mut offsets) = ([0u32; 16], [0usize; 16]);
        let (mut code, mut offset) = (0u32, 0usize);
        for length in 1..16 {
            code <<= 1;
            next[length] = code;
            offsets[length] = offset;
            code += u32::from(codes.counts[length]);
            offset += usize::from(codes.counts[length]);
            if code > 1 << length {
                return None;
            }
        }
        for (symbol, &length) in lengths.iter().enumerate().filter(|(_, length)| **length > 0) {
            let index = usize::from(length);
            codes.symbols[offsets[index]] = symbol as u16;
            offsets[index] += 1;
            let code = next[index];
            next[index] += 1;
            let length = u32::from(length);
            if length <= FAST_BITS {
                let first = (code.reverse_bits() >> (32 - length)) as usize;
                for slot in codes.fast[first..].iter_mut().step_by(1 << length) {
                    *slot = (symbol as u16) << 4 | length as u16;
                }
            }
        }
        Some(codes)
    }

    fn decode(&self, bits: &mut Bits) -> Option<usize> {
        let entry = self.fast[bits.buffer as usize & ((1 << FAST_BITS) - 1)];
        if entry != 0 {
            bits.drop(u32::from(entry & 15))?;
            return Some(usize::from(entry >> 4));
        }
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for length in 1..16 {
            code |= (bits.buffer >> (length - 1)) as u32 & 1;
            let count = u32::from(self.counts[length as usize]);
            if code < first + count {
                bits.drop(length)?;
                return Some(self.symbols[(index + code - first) as usize].into());
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

/// Unpacks a deflate stream into exactly `size` bytes; `None` when it is not one.
fn inflate(source: &[u8], size: usize) -> Option<Vec<u8>> {
    // A header may claim any size; no deflate stream grows more than 1032 times.
    let mut out = Vec::with_capacity(size.min(source.len().saturating_mul(1032)));
    let mut bits = Bits { source, buffer: 0, count: 0 };
    loop {
        bits.fill();
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => {
                // Back to whole bytes: a length, its complement, and that many bytes as they are.
                bits.drop(bits.count % 8)?;
                let length = bits.take(16)?;
                if bits.take(16)? != length ^ 0xFFFF {
                    return None;
                }
                let buffered = length.min(bits.count as usize / 8);
                for _ in 0..buffered {
                    out.push(bits.take(8)? as u8);
                }
                if buffered < length {
                    // The buffer is empty now, but for bits `fill` read ahead and will read again.
                    bits.buffer = 0;
                    let (copied, rest) = bits.source.split_at_checked(length - buffered)?;
                    out.extend_from_slice(copied);
                    bits.source = rest;
                }
            }
            1 => {
                let mut lengths = [8u8; 288];
                lengths[144..256].fill(9);
                lengths[256..280].fill(7);
                block(&mut bits, &mut out, size, &Codes::new(&lengths)?, &Codes::new(&[5; 30])?)?;
            }
            2 => {
                let (literals, distances) = dynamic_codes(&mut bits)?;
                block(&mut bits, &mut out, size, &literals, &distances)?;
            }
            _ => return None,
        }
        if out.len() > size {
            return None;
        }
        if last {
            return Some(out);
        }
    }
}

fn dynamic_codes(bits: &mut Bits) -> Option<(Codes, Codes)> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let (literals, distances) = (bits.take(5)? + 257, bits.take(5)? + 1);
    let count = bits.take(4)? + 4;
    if literals > 286 || distances > 30 {
        return None;
    }
    let mut lengths = [0u8; 19];
    for &at in &ORDER[..count] {
        bits.fill();
        lengths[at] = bits.take(3)? as u8;
    }
    let codes = Codes::new(&lengths)?;

    let mut lengths = [0u8; 286 + 30];
    let total = literals + distances;
    let mut at = 0;
    while at < total {
        bits.fill();
        let (length, repeat) = match codes.decode(bits)? {
            16 => (*lengths.get(at.checked_sub(1)?)?, bits.take(2)? + 3),
            17 => (0, bits.take(3)? + 3),
            18 => (0, bits.take(7)? + 11),
            length => (length as u8, 1),
        };
        lengths[..total].get_mut(at..at + repeat)?.fill(length);
        at += repeat;
    }
    let (literals, distances) = lengths[..total].split_at(literals);
    Some((Codes::new(literals)?, Codes::new(distances)?))
}

fn block(bits: &mut Bits, out: &mut Vec<u8>, size: usize, literals: &Codes, distances: &Codes) -> Option<()> {
    #[rustfmt::skip]
    const LENGTHS: [(u16, u8); 29] = [
        (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2),
        (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5),
        (163, 5), (195, 5), (227, 5), (258, 0),
    ];
    loop {
        // One round takes at most 15 + 5 + 15 + 13 bits.
        bits.fill();
        let symbol = literals.decode(bits)?;
        if symbol < 256 {
            out.push(symbol as u8);
            continue;
        }
        if symbol == 256 {
            return Some(());
        }
        let (base, extra) = *LENGTHS.get(symbol - 257)?;
        let length = usize::from(base) + bits.take(extra.into())?;
        let distance = match distances.decode(bits)? {
            code @ 0..4 => code + 1,
            code @ 4..30 => {
                let extra = code as u32 / 2 - 1;
                ((2 + (code & 1)) << extra) + 1 + bits.take(extra)?
            }
            _ => return None,
        };
        let from = out.len().checked_sub(distance)?;
        if out.len() + length > size {
            return None;
        }
        if distance >= length {
            out.extend_from_within(from..from + length);
        } else {
            // The copy overlaps what it writes: the last few bytes, over and over.
            for i in from..from + length {
                out.push(out[i]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_matches_the_published_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn what_is_written_is_read_back() {
        let archive = write(&[("nostos-settings.json", b"{}"), ("Ordner/Bär.txt", b"")]);
        let entries = entries(&archive).unwrap();
        assert_eq!(entries.iter().map(Entry::name).collect::<Vec<_>>(), ["nostos-settings.json", "Ordner/Bär.txt"]);
        assert_eq!(entries[0].read(2).unwrap(), b"{}");
        assert!(entries[0].read(1).is_err());
        assert_eq!(entries[1].read(0).unwrap(), b"");
    }

    #[test]
    fn a_damaged_archive_is_an_error_whatever_is_wrong_with_it() {
        assert!(entries(b"").is_err());
        assert!(entries(b"not a zip, and a little longer than an end record").is_err());
        let good = crate::base64::decode(DEFLATED_ZIP).unwrap();
        // Whatever byte is wrong: no panic, no endless loop, and never other content.
        let expected = expected();
        for at in 0..good.len() {
            let mut archive = good.clone();
            archive[at] ^= 1 << (at % 8);
            for entry in entries(&archive).unwrap_or_default() {
                if let Ok(content) = entry.read(1 << 20) {
                    assert!(expected.iter().any(|(_, c)| *c == content), "{at}");
                }
            }
        }
        for cut in 0..good.len() {
            assert!(entries(&good[..cut]).is_err());
        }
    }

    /// Made with zlib: one entry per kind of deflate block.
    const DEFLATED_ZIP: &str = include_str!("zip_test.txt");

    fn expected() -> [(&'static str, Vec<u8>); 3] {
        let mut mixed = String::new();
        for i in 0..400u32 {
            mixed += &format!("{} tweak {} = {}\n", i, i * 7919 % 613, i * i % 97);
        }
        [
            ("fixed.txt", b"abcabcabcabcabcabcabc!".to_vec()),
            ("dynamic.txt", mixed.into_bytes()),
            ("raw.bin", (0..=255).collect()),
        ]
    }

    #[test]
    fn every_kind_of_deflate_block_unpacks() {
        let archive = crate::base64::decode(DEFLATED_ZIP).unwrap();
        let entries = entries(&archive).unwrap();
        assert_eq!(entries.len(), 3);
        for (entry, (name, content)) in entries.iter().zip(expected()) {
            assert_eq!((entry.name().as_str(), entry.method), (name, DEFLATED));
            assert!(entry.read(1 << 20).unwrap() == content, "{name}");
        }
    }
}
