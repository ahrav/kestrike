//! `split` removes the final `composition` member of a workload file's text and decodes its four values and its optional `young_keys`.

use crate::measure::reader::{self, Value};

pub const MEMBER: &str = "composition";
pub const RETIRED_UNITS_MAX: u64 = u32::MAX as u64;
pub const ATTACH_BUDGET_MIN: u64 = 1 << 28;
pub const ATTACH_BUDGET_MAX: u64 = 1 << 32;
const SHARE_DIGITS_MAX: usize = 9;
const KEYS: [&str; 4] = [
    "retired_units",
    "invalidate_share",
    "replace_share",
    "attach_budget_bytes",
];
pub const YOUNG_KEYS: &str = "young_keys";
pub const YOUNG_KEYS_MAX: u64 = 1 << 32;

/// A share is a numerator over a power of ten.
pub type Share = (u64, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub retired_units: u64,
    pub invalidate_share: Share,
    pub replace_share: Share,
    pub attach_budget_bytes: u64,
}

pub struct Split {
    pub plain: String,
    pub member: Member,
    /// `young_keys` holds `composition.young_keys`. A file without the key yields `None`.
    pub young_keys: Option<u64>,
}

fn refused(key: &str, what: &str) -> String {
    format!("{MEMBER}.{key}: {what}")
}

fn share(key: &str, value: &Value) -> Result<Share, String> {
    let digits = match value {
        Value::Integer(0) => Some(""),
        Value::Decimal(token) => token.strip_prefix("0."),
        _ => None,
    };
    let plain = |digits: &&str| {
        digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    let Some(digits) = digits.filter(plain) else {
        let form = "is not a decimal from 0 to below 1 in 0 to 9 digits";
        return Err(refused(key, form));
    };
    let numerator = digits
        .bytes()
        .fold(0, |sum, digit| sum * 10 + u64::from(digit - b'0'));
    Ok((numerator, 10u64.pow(digits.len() as u32)))
}

fn member(value: &Value) -> Result<(Member, Option<u64>), String> {
    let Value::Object(members) = value else {
        return Err(format!("{MEMBER}: is not an object"));
    };
    let known = |key: &str| KEYS.contains(&key) || key == YOUNG_KEYS;
    if let Some((key, _)) = members.iter().find(|(key, _)| !known(key)) {
        return Err(refused(key, "the key is unknown"));
    }
    let young_keys = match members.iter().find(|(name, _)| name == YOUNG_KEYS) {
        None => None,
        Some((_, Value::Integer(keys))) if (1..=YOUNG_KEYS_MAX).contains(keys) => Some(*keys),
        Some(_) => {
            let range = format!("is not an integer from 1 to {YOUNG_KEYS_MAX}");
            return Err(refused(YOUNG_KEYS, &range));
        }
    };
    let named = |key: &str| {
        let found = members.iter().find(|(name, _)| name == key);
        found
            .map(|(_, value)| value)
            .ok_or_else(|| refused(key, "the key is missing"))
    };
    let [retired, invalidate, replace, budget] = [
        named(KEYS[0])?,
        named(KEYS[1])?,
        named(KEYS[2])?,
        named(KEYS[3])?,
    ];
    let retired_units = match retired {
        Value::Integer(units) if (1..=RETIRED_UNITS_MAX).contains(units) => *units,
        _ => {
            let range = format!("is not an integer from 1 to {RETIRED_UNITS_MAX}");
            return Err(refused(KEYS[0], &range));
        }
    };
    let (invalidate_share, replace_share) = (share(KEYS[1], invalidate)?, share(KEYS[2], replace)?);
    let scaled = |share: Share, other: Share| u128::from(share.0) * u128::from(other.1);
    let whole = u128::from(invalidate_share.1) * u128::from(replace_share.1);
    if scaled(invalidate_share, replace_share) + scaled(replace_share, invalidate_share) > whole {
        return Err(refused(
            KEYS[2],
            "sums with invalidate_share to more than 1",
        ));
    }
    let admitted = |bytes: &u64| {
        (ATTACH_BUDGET_MIN..=ATTACH_BUDGET_MAX).contains(bytes) && bytes.is_power_of_two()
    };
    let attach_budget_bytes = match budget {
        Value::Integer(bytes) if admitted(bytes) => *bytes,
        _ => {
            let range =
                format!("is not a power of two from {ATTACH_BUDGET_MIN} to {ATTACH_BUDGET_MAX}");
            return Err(refused(KEYS[3], &range));
        }
    };
    let member = Member {
        retired_units,
        invalidate_share,
        replace_share,
        attach_budget_bytes,
    };
    Ok((member, young_keys))
}

/// `back` trims trailing JSON whitespace from `bytes[..at]` and returns the start index of a matching `word` suffix, or `None`.
fn back(bytes: &[u8], at: usize, word: &[u8]) -> Option<usize> {
    let space = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r');
    let ahead = bytes[..at].iter().rposition(|byte| !space(byte))? + 1;
    bytes[..ahead].ends_with(word).then(|| ahead - word.len())
}

/// `cut` returns the byte range from the comma preceding the final `composition` member through its closing brace, inclusive. The backward scan relies on the rightmost `{` opening the `composition` value.
fn cut(text: &str) -> Option<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let root = back(bytes, bytes.len(), b"}")?;
    let close = back(bytes, root, b"}")?;
    let open = bytes[..close].iter().rposition(|&byte| byte == b'{')?;
    let colon = back(bytes, open, b":")?;
    let key = back(bytes, colon, format!("\"{MEMBER}\"").as_bytes())?;
    let comma = back(bytes, key, b",")?;
    Some(comma..close + 1)
}

/// `split` removes the final `composition` member and returns the remaining JSON text and the decoded `Member`.
pub fn split(bytes: &[u8]) -> Result<Split, String> {
    let root = reader::parse(bytes).map_err(|fault| fault.to_string())?;
    let Value::Object(mut members) = root else {
        return Err("is not an object".to_owned());
    };
    let Some(at) = members.iter().position(|(key, _)| key == MEMBER) else {
        return Err(format!("{MEMBER}: the key is missing"));
    };
    if at + 1 != members.len() {
        return Err(format!("{MEMBER}: the member is not the file's last"));
    }
    let (_, last) = members.remove(at);
    let (member, young_keys) = member(&last)?;
    let unplain = || format!("{MEMBER}: its text is not a plain last member");
    let text = std::str::from_utf8(bytes).map_err(|_| unplain())?;
    let range = cut(text).ok_or_else(unplain)?;
    let plain = format!("{}{}", &text[..range.start], &text[range.end..]);
    match reader::parse(plain.as_bytes()) {
        Ok(Value::Object(left)) if left == members => Ok(Split {
            plain,
            member,
            young_keys,
        }),
        _ => Err(unplain()),
    }
}

#[cfg(test)]
#[path = "member_tests.rs"]
mod tests;
