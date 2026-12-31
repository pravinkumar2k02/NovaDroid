//! A bounds-checked reader for Android's compiled XML, enough to inspect AndroidManifest.xml before
//! installing. Input is untrusted, so every offset is validated.

use std::collections::HashMap;

const XML_CHUNK: u16 = 0x0003;
const STRING_POOL_CHUNK: u16 = 0x0001;
const RESOURCE_MAP_CHUNK: u16 = 0x0180;
const START_ELEMENT_CHUNK: u16 = 0x0102;
const END_ELEMENT_CHUNK: u16 = 0x0103;
const MAX_STRINGS: usize = 200_000;

#[derive(Clone, Debug, PartialEq)]
pub struct AxmlElement {
    pub name: String,
    pub depth: i32,
    pub attributes: HashMap<String, String>,
}

/// The input is not compiled Android XML, or is damaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

type Parsed<T> = std::result::Result<T, Malformed>;

// Attribute names can be stripped from the string pool; the resource id still identifies them.
fn known_attribute(resource_id: u32) -> Option<&'static str> {
    Some(match resource_id {
        0x0101_0001 => "label",
        0x0101_0003 => "name",
        0x0101_020c => "minSdkVersion",
        0x0101_021b => "versionCode",
        0x0101_021c => "versionName",
        0x0101_0270 => "targetSdkVersion",
        _ => return None,
    })
}

fn slice(data: &[u8], offset: usize, length: usize) -> Parsed<&[u8]> {
    offset.checked_add(length).and_then(|end| data.get(offset..end)).ok_or(Malformed)
}

fn byte(data: &[u8], offset: usize) -> Parsed<u8> {
    data.get(offset).copied().ok_or(Malformed)
}

fn u16_at(data: &[u8], offset: usize) -> Parsed<u16> {
    Ok(u16::from_le_bytes(slice(data, offset, 2)?.try_into().map_err(|_| Malformed)?))
}

fn u32_at(data: &[u8], offset: usize) -> Parsed<u32> {
    Ok(u32::from_le_bytes(slice(data, offset, 4)?.try_into().map_err(|_| Malformed)?))
}

/// Sizes and offsets must fit a signed 32-bit number.
fn length_at(data: &[u8], offset: usize) -> Parsed<usize> {
    i32::try_from(u32_at(data, offset)?).map(|n| n as usize).map_err(|_| Malformed)
}

/// Every element in document order.
pub fn parse(data: &[u8]) -> Parsed<Vec<AxmlElement>> {
    if data.len() < 8 || u16_at(data, 0)? != XML_CHUNK {
        return Err(Malformed);
    }
    let mut elements = Vec::new();
    let mut strings: Vec<String> = Vec::new();
    let mut resource_ids: Vec<u32> = Vec::new();
    let mut depth = 0;
    let mut position = usize::from(u16_at(data, 2)?);

    while position + 8 <= data.len() {
        let kind = u16_at(data, position)?;
        let header_size = usize::from(u16_at(data, position + 2)?);
        let size = length_at(data, position + 4)?;
        if size < 8 || header_size < 8 || header_size > size || position + size > data.len() {
            return Err(Malformed);
        }
        let chunk = slice(data, position, size)?;

        match kind {
            STRING_POOL_CHUNK => strings = read_string_pool(chunk)?,
            RESOURCE_MAP_CHUNK => {
                resource_ids =
                    (0..(size - header_size) / 4).map(|i| u32_at(chunk, header_size + i * 4)).collect::<Parsed<_>>()?;
            }
            START_ELEMENT_CHUNK => {
                depth += 1;
                elements.push(read_element(chunk, header_size, &strings, &resource_ids, depth)?);
            }
            END_ELEMENT_CHUNK => depth -= 1,
            _ => {}
        }
        position += size;
    }
    Ok(elements)
}

fn lookup(strings: &[String], index: u32) -> String {
    strings.get(index as usize).cloned().unwrap_or_default()
}

fn read_element(
    chunk: &[u8],
    header_size: usize,
    strings: &[String],
    resource_ids: &[u32],
    depth: i32,
) -> Parsed<AxmlElement> {
    let body = chunk.get(header_size..).ok_or(Malformed)?;
    let name = lookup(strings, u32_at(body, 4)?);
    let start = usize::from(u16_at(body, 8)?);
    let size = usize::from(u16_at(body, 10)?);
    let count = usize::from(u16_at(body, 12)?);
    let mut attributes = HashMap::new();

    for index in 0..count {
        let attribute = slice(body, start + index * size, 20)?;
        let name_index = u32_at(attribute, 4)?;
        let key = resource_ids
            .get(name_index as usize)
            .and_then(|&id| known_attribute(id))
            .map_or_else(|| lookup(strings, name_index), str::to_string);

        let raw = u32_at(attribute, 8)?;
        let data_type = byte(attribute, 15)?;
        let value = u32_at(attribute, 16)?;
        let text = if raw != u32::MAX {
            lookup(strings, raw)
        } else {
            match data_type {
                0x03 => lookup(strings, value),                                // string
                0x12 => if value != 0 { "true" } else { "false" }.to_string(), // boolean
                0x01 | 0x02 => format!("@0x{value:08x}"),                      // resource reference
                _ => (value as i32).to_string(),
            }
        };
        attributes.insert(key, text);
    }
    Ok(AxmlElement { name, depth, attributes })
}

fn read_string_pool(chunk: &[u8]) -> Parsed<Vec<String>> {
    let header_size = usize::from(u16_at(chunk, 2)?);
    let count = length_at(chunk, 8)?;
    if count > MAX_STRINGS {
        return Err(Malformed);
    }
    let utf8 = u32_at(chunk, 16)? & 0x100 != 0;
    let strings_start = length_at(chunk, 20)?;

    (0..count)
        .map(|index| {
            let mut offset = strings_start.checked_add(length_at(chunk, header_size + index * 4)?).ok_or(Malformed)?;
            if utf8 {
                // UTF-16 length, then UTF-8 length, each one or two bytes.
                offset += if byte(chunk, offset)? & 0x80 != 0 { 2 } else { 1 };
                let mut length = usize::from(byte(chunk, offset)?);
                offset += 1;
                if length & 0x80 != 0 {
                    length = ((length & 0x7f) << 8) | usize::from(byte(chunk, offset)?);
                    offset += 1;
                }
                Ok(String::from_utf8_lossy(slice(chunk, offset, length)?).into_owned())
            } else {
                let mut length = usize::from(u16_at(chunk, offset)?);
                offset += 2;
                if length & 0x8000 != 0 {
                    length = ((length & 0x7fff) << 16) | usize::from(u16_at(chunk, offset)?);
                    offset += 2;
                }
                let bytes = slice(chunk, offset, length.checked_mul(2).ok_or(Malformed)?)?;
                let units: Vec<u16> = bytes.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
                Ok(String::from_utf16_lossy(&units))
            }
        })
        .collect()
}
