//! The file a shortcut points at, read from the .lnk itself (MS-SHLLINK), without COM. A shortcut
//! to anything but a local file, such as a web address or a Store app, has none.

use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};

const HEADER_SIZE: usize = 0x4C;
const HAS_LINK_TARGET_ID_LIST: u32 = 0x01;
const HAS_LINK_INFO: u32 = 0x02;
const VOLUME_ID_AND_LOCAL_BASE_PATH: u32 = 0x01;

pub fn read(path: &str) -> Option<String> {
    parse(&std::fs::read(path).ok()?)
}

pub fn parse(data: &[u8]) -> Option<String> {
    if dword(data, 0)? as usize != HEADER_SIZE {
        return None;
    }
    let flags = dword(data, 0x14)?;
    let mut offset = HEADER_SIZE;
    if flags & HAS_LINK_TARGET_ID_LIST != 0 {
        let length = data.get(offset..offset + 2)?;
        offset += 2 + usize::from(u16::from_le_bytes([length[0], length[1]]));
    }
    if flags & HAS_LINK_INFO == 0 {
        return None;
    }

    let info = data.get(offset..)?;
    let info = info.get(..dword(info, 0)? as usize)?;
    if dword(info, 8)? & VOLUME_ID_AND_LOCAL_BASE_PATH == 0 {
        return None;
    }
    // The Unicode path, where the header is long enough to have one.
    if dword(info, 4)? >= 0x24
        && let Some(unicode @ 1..) = dword(info, 0x1C)
        && let Some(text) = info.get(unicode as usize..)
    {
        let units = text.as_chunks::<2>().0.iter().map(|unit| u16::from_le_bytes(*unit));
        let units: Vec<u16> = units.take_while(|unit| *unit != 0).collect();
        return local(String::from_utf16_lossy(&units));
    }
    let ansi = info.get(dword(info, 16).filter(|a| *a > 0)? as usize..)?;
    local(from_ansi(ansi.split(|b| *b == 0).next()?))
}

fn dword(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4)?.try_into().ok().map(u32::from_le_bytes)
}

fn local(path: String) -> Option<String> {
    (path.len() > 2 && path.as_bytes()[1] == b':').then_some(path)
}

fn from_ansi(bytes: &[u8]) -> String {
    let mut buffer = vec![0u16; bytes.len()];
    let size = unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, Some(&mut buffer)) };
    String::from_utf16_lossy(&buffer[..size.max(0) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header, no ID list, and a LinkInfo with a local path.
    fn shortcut(target: &str, unicode: bool) -> Vec<u8> {
        let mut data = vec![0u8; HEADER_SIZE];
        data[0] = 0x4C;
        data[0x14] = 0x02;

        let ansi = [target.as_bytes(), &[0]].concat();
        let wide: Vec<u8> = nostos_sys::wide(target).into_iter().flat_map(u16::to_le_bytes).collect();
        let header = if unicode { 0x24 } else { 0x1C };
        let size = header + ansi.len() + if unicode { wide.len() } else { 0 };
        let mut info = vec![0u8; header];
        let mut put = |at: usize, value: usize| info[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
        put(0, size);
        put(4, header);
        put(8, 1);
        put(16, header);
        if unicode {
            put(0x1C, header + ansi.len());
        }
        data.extend(info);
        data.extend(ansi);
        if unicode {
            data.extend(wide);
        }
        data
    }

    #[test]
    fn a_shortcut_gives_the_program_it_starts() {
        let target = r"C:\Users\Me\AppData\Local\Programs\Ollama\ollama app.exe";
        for unicode in [false, true] {
            assert_eq!(parse(&shortcut(target, unicode)).as_deref(), Some(target));
        }
        assert_eq!(parse(&shortcut("https://x", true)), None);
    }

    #[test]
    fn something_that_is_not_a_whole_shortcut_gives_nothing_and_never_panics() {
        assert_eq!(parse(b"not a shortcut at all, just text"), None);
        let whole = shortcut(r"C:\a.exe", true);
        for cut in 0..whole.len() {
            parse(&whole[..cut]);
        }
    }
}
