//! Bounded Java Edition NBT decoding for player data and region chunks.

use std::{collections::HashMap, io::Read};

use fastnbt::{DeOpts, Value};
use flate2::read::{GzDecoder, ZlibDecoder};

pub type Compound = HashMap<String, Value>;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_TAGS: usize = 100_000;

#[derive(Clone, Copy)]
pub enum Compression {
    Gzip,
    Zlib,
    Raw,
}

pub fn decode(input: impl Read, compression: Compression) -> Option<(Vec<u8>, Compound)> {
    let mut buffer = Vec::new();
    let limit = MAX_BYTES as u64 + 1;
    match compression {
        Compression::Gzip => GzDecoder::new(input).take(limit).read_to_end(&mut buffer),
        Compression::Zlib => ZlibDecoder::new(input).take(limit).read_to_end(&mut buffer),
        Compression::Raw => input.take(limit).read_to_end(&mut buffer),
    }
    .ok()?;
    if buffer.len() > MAX_BYTES {
        return None;
    }
    // Validate shape, depth and allocation bounds before recursively deserializing.
    let mut cursor = Cursor {
        bytes: &buffer,
        tags: MAX_TAGS,
    };
    if cursor.byte()? != 10 {
        return None;
    }
    cursor.string()?;
    cursor.tag(10, 0)?;
    if !cursor.bytes.is_empty() {
        return None;
    }
    let compound =
        fastnbt::from_bytes_with_opts(&buffer, DeOpts::new().max_seq_len(MAX_TAGS)).ok()?;
    Some((buffer, compound))
}

struct Cursor<'a> {
    bytes: &'a [u8],
    tags: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.bytes.split_at_checked(len)?;
        self.bytes = rest;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn string(&mut self) -> Option<()> {
        let len = u16::from_be_bytes(self.take(2)?.try_into().ok()?);
        self.take(usize::from(len))?;
        Some(())
    }

    fn count(&mut self) -> Option<usize> {
        let len = i32::from_be_bytes(self.take(4)?.try_into().ok()?);
        usize::try_from(len).ok().filter(|n| *n <= MAX_TAGS)
    }

    fn tag(&mut self, tag: u8, depth: u8) -> Option<()> {
        self.tags = self.tags.checked_sub(1)?;
        if depth > 64 {
            return None;
        }
        let size = match tag {
            1 => 1,
            2 => 2,
            3 | 5 => 4,
            4 | 6 => 8,
            7 | 11 | 12 => {
                self.count()?
                    * match tag {
                        7 => 1,
                        11 => 4,
                        _ => 8,
                    }
            }
            8 => return self.string(),
            9 => {
                let item = self.byte()?;
                let count = self.count()?;
                if item > 12 || (item == 0 && count != 0) {
                    return None;
                }
                for _ in 0..count {
                    self.tag(item, depth + 1)?;
                }
                return Some(());
            }
            10 => {
                loop {
                    let child = self.byte()?;
                    if child == 0 {
                        break;
                    }
                    self.string()?;
                    self.tag(child, depth + 1)?;
                }
                return Some(());
            }
            _ => return None,
        };
        self.take(size)?;
        Some(())
    }
}

pub fn compound(tag: &Value) -> Option<&Compound> {
    match tag {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

pub fn integer(tag: &Value) -> Option<i32> {
    match tag {
        Value::Byte(value) => Some(i32::from(*value)),
        Value::Short(value) => Some(i32::from(*value)),
        Value::Int(value) => Some(*value),
        _ => None,
    }
}

#[test]
fn rejects_deep_or_truncated_tags() {
    let mut tags = vec![10, 0, 0];
    tags.extend([10, 0, 0].repeat(70));
    tags.extend([0; 71]);
    assert!(decode(tags.as_slice(), Compression::Raw).is_none());
    assert!(decode(&[10, 0, 0, 7, 0, 0, 0, 0, 0, 2, 1][..], Compression::Raw).is_none());
    assert!(decode(&[10, 0, 0, 0][..], Compression::Raw).is_some());
}
