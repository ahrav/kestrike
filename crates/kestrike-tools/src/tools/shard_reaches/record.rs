//! Projects the shard identity and reach from the stored layout. The digest covers the raw value.

use super::{Lines, Stop};
use crate::python::hexdigest;

/// The CLI emits padded standard base64. Unused bits in its last digit are zero.
fn bytes(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim_end_matches('=');
    if text.is_empty() || !text.len().is_multiple_of(4) || text.len() - digits.len() > 2 {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut pending, mut bits) = (0u16, 0);
    for ch in digits.bytes() {
        let digit = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        pending = (pending << 6) | u16::from(digit);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((pending >> bits) as u8);
            pending &= (1 << bits) - 1;
        }
    }
    (pending == 0).then_some(bytes)
}

/// The layout supplies the shared default or carries the byte itself, including an illegal byte.
#[derive(Clone, Copy)]
pub(super) enum Reach {
    ByFormat,
    Single(&'static str),
    Unknown(u8),
}

fn reach(value: &[u8], format: Option<u16>, key: &str) -> Result<Reach, Stop> {
    let wrong_length = || Stop(9, format!("wrong length: {key} ({} bytes)", value.len()));
    let format = format.ok_or_else(wrong_length)?;
    if !value.starts_with(b"SHRD") {
        return Err(Stop(7, format!("bad magic: {key}")));
    }
    let len = match format {
        2 | 5 => 259,
        3 | 6 => 267,
        4 | 7 => 313,
        _ => return Err(Stop(8, format!("unknown format {format}: {key}"))),
    };
    if value.len() != len {
        return Err(wrong_length());
    }
    Ok(if matches!(format, 4 | 7) {
        match value[267] {
            1 => Reach::Single("instance"),
            2 => Reach::Single("attached"),
            byte => Reach::Unknown(byte),
        }
    } else {
        Reach::ByFormat
    })
}

/// A readable reach and a refusal can coexist: the stated byte survives a key/value mismatch.
pub(super) fn row(
    key: &str,
    value: Option<&str>,
    out: &mut Lines<'_>,
) -> (Option<Reach>, Option<Stop>) {
    let decoded = value.and_then(bytes);
    let raw = decoded.as_deref().unwrap_or_default();
    let format = raw.get(4..6).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let shard = raw
        .get(6..10)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let key = key.escape_debug().to_string();
    let reading = match &decoded {
        None => Err(Stop(6, format!("no value bytes: {key}"))),
        Some(_) => reach(raw, format, &key),
    };
    let (word, source) = match reading {
        Ok(Reach::ByFormat) => ("shared", "by the format"),
        Ok(Reach::Single(word)) => (word, "stated"),
        Ok(Reach::Unknown(_)) => ("?", "stated"),
        Err(_) => ("?", "?"),
    };
    let number = shard.map_or_else(|| "?".into(), |id| id.to_string());
    let version = format.map_or_else(|| "?".into(), |v| v.to_string());
    let digest = decoded.as_deref().map_or_else(|| "?".into(), hexdigest);
    out.line(format_args!(
        "key={key} shard={number} format={version} reach={word} source={source} sha256={digest}"
    ));
    let reach = reading.as_ref().ok().copied();
    let fault = match reading {
        Err(fault) => Some(fault),
        Ok(Reach::Unknown(byte)) => Some(Stop(11, format!("unknown reach {byte}: {key}"))),
        Ok(_) if shard == Some(0) || key.strip_prefix("shard#") != Some(&number) => Some(Stop(
            10,
            format!("key/shard mismatch: {key} names shard {number} in its value"),
        )),
        Ok(_) => None,
    };
    (reach, fault)
}
