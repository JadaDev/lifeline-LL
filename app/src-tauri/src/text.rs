//! Files as text for the editor. Whatever is opened here is written back byte for byte, apart from
//! what the user changed: a settings file must not lose its encoding because someone fixed a typo.

use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hasher};

/// Editors slow down on huge files, and those are rarely meant to be edited by hand.
pub const LIMIT: u64 = 5 << 20;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Encoding {
    #[serde(rename = "utf-8")]
    Utf8,
    #[serde(rename = "utf-8-bom")]
    Utf8Bom,
    #[serde(rename = "utf-16le")]
    Utf16Le,
    #[serde(rename = "utf-16be")]
    Utf16Be,
    #[serde(rename = "windows-1252")]
    Windows1252,
}

/// What Windows-1252 has at 0x80..=0x9f. Its five unused places keep their own number, so that every
/// byte has a character and comes back unchanged.
const HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

const BINARY: &str = "This is not a text file, so it can't be edited here. Download it instead.";

pub fn decode(b: &[u8]) -> Result<(String, Encoding), String> {
    let wide = |b: &[u8], unit: fn([u8; 2]) -> u16| {
        if b.len() % 2 != 0 {
            return Err(BINARY.to_string());
        }
        let units: Vec<u16> = b.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
        String::from_utf16(&units).map_err(|_| BINARY.to_string())
    };
    match b {
        [0xef, 0xbb, 0xbf, rest @ ..] => {
            if let Ok(s) = std::str::from_utf8(rest) {
                return Ok((s.into(), Encoding::Utf8Bom));
            }
        }
        [0xff, 0xfe, rest @ ..] => return Ok((wide(rest, u16::from_le_bytes)?, Encoding::Utf16Le)),
        [0xfe, 0xff, rest @ ..] => return Ok((wide(rest, u16::from_be_bytes)?, Encoding::Utf16Be)),
        _ => {}
    }
    if b.contains(&0) {
        return Err(BINARY.into());
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return Ok((s.into(), Encoding::Utf8));
    }
    let odd = b.iter().filter(|c| **c < 0x20 && !matches!(**c, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)).count();
    if odd * 50 > b.len() {
        return Err(BINARY.into());
    }
    let s = b.iter().map(|&c| if (0x80..0xa0).contains(&c) { HIGH[c as usize - 0x80] } else { c as char }).collect();
    Ok((s, Encoding::Windows1252))
}

pub fn encode(text: &str, encoding: Encoding) -> Result<Vec<u8>, String> {
    Ok(match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
        Encoding::Utf16Le => [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        Encoding::Utf16Be => [0xfe, 0xff].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
        Encoding::Windows1252 => text
            .chars()
            .map(|c| match HIGH.iter().position(|h| *h == c) {
                Some(i) => Ok(0x80 + i as u8),
                None => u8::try_from(c as u32).ok().filter(|b| !(0x80..0xa0).contains(b)).ok_or(c),
            })
            .collect::<Result<_, _>>()
            .map_err(|c| format!("This file's encoding has no \"{c}\". Choose UTF-8 below the text, then save again."))?,
    })
}

/// Tells whether a file is still the one that was opened. Not a defence against forgery.
pub fn stamp(b: &[u8]) -> String {
    let mut h = DefaultHasher::new();
    h.write(b);
    format!("{:x}-{:016x}", b.len(), h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_encoding_comes_back_unchanged() {
        let all: Vec<u8> = (0x20..=0xff).chain(*b"\r\n\t").collect();
        for (bytes, encoding, text) in [
            (b"a\r\nb\n".to_vec(), Encoding::Utf8, Some("a\r\nb\n")),
            (vec![], Encoding::Utf8, Some("")),
            ("naïve 文件".as_bytes().to_vec(), Encoding::Utf8, Some("naïve 文件")),
            (b"\xef\xbb\xbfkey=1".to_vec(), Encoding::Utf8Bom, Some("key=1")),
            (b"\xff\xfeh\0i\0".to_vec(), Encoding::Utf16Le, Some("hi")),
            (b"\xfe\xff\0h\0i".to_vec(), Encoding::Utf16Be, Some("hi")),
            (b"caf\xe9 \x80".to_vec(), Encoding::Windows1252, Some("café €")),
            (all, Encoding::Windows1252, None),
        ] {
            let (s, e) = decode(&bytes).unwrap();
            assert_eq!(e, encoding);
            assert!(text.is_none_or(|t| t == s), "{s:?}");
            assert_eq!(encode(&s, e).unwrap(), bytes);
        }
    }

    #[test]
    fn binaries_are_refused() {
        for b in [&b"MZ\x90\0\x03\0\0"[..], b"\x89PNG\r\n\x1a\n\0\0", b"\xff\xfeodd", b"\xff\xfe\0\xd8", b"\x01\x02\x03\x04\xff\xfe\xfd"] {
            assert!(decode(b).is_err(), "{b:?}");
        }
    }

    #[test]
    fn characters_are_never_dropped() {
        assert!(encode("ж", Encoding::Windows1252).unwrap_err().contains('ж'));
        assert!(encode("\u{80}", Encoding::Windows1252).is_err());
        assert_ne!(stamp(b"a"), stamp(b"b"));
    }
}
