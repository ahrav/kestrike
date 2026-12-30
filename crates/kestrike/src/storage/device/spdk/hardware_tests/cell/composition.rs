//! The member `composition` that ends a workload file of a full volume.

use super::json::{self, Field, Value};

pub(crate) const MEMBER: &str = "composition";
pub(crate) const YOUNG_KEYS: &str = "young_keys";
const YOUNG_KEYS_MAX: u64 = 1 << 32;
const RETIRED_UNITS_MAX: u64 = u32::MAX as u64;
const ATTACH_BUDGET_MIN: u64 = 1 << 28;
const ATTACH_BUDGET_MAX: u64 = 1 << 32;
pub(crate) const SHARE_DIGITS_MAX: usize = 9;

/// A share is a numerator over a power of ten.
pub(crate) type Share = (u64, u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) retired_units: u64,
    pub(crate) invalidate_share: Share,
    pub(crate) replace_share: Share,
    pub(crate) attach_budget: usize,
    /// The measuring cell's watermark reserves `spare_slots` for a fill phase in addition to one free slot.
    pub(crate) spare_slots: usize,
}

fn portion(field: &Field<'_>) -> Result<Share, String> {
    let digits = match field.value() {
        Value::Integer(0) => Some(""),
        Value::Decimal(token) => token.strip_prefix("0."),
        _ => None,
    };
    let plain = |digits: &&str| {
        digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    match digits.filter(plain) {
        Some(digits) => {
            let numerator = digits
                .bytes()
                .fold(0, |sum, digit| sum * 10 + u64::from(digit - b'0'));
            Ok((numerator, 10u64.pow(digits.len() as u32)))
        }
        None => Err(field.refuse("is not a decimal from 0 to below 1 in 0 to 9 digits")),
    }
}

fn member(field: &Field<'_>) -> Result<(Member, Option<u64>), String> {
    let required = [
        "retired_units",
        "invalidate_share",
        "replace_share",
        "attach_budget_bytes",
    ];
    let ([retired, invalidate, replace, budget], [young]) =
        field.members_with(required, [YOUNG_KEYS])?;
    let young = young.map(|young| young.integer(1, YOUNG_KEYS_MAX));
    let young = young.transpose()?;
    let retired_units = retired.integer(1, RETIRED_UNITS_MAX)?;
    let (invalidate_share, replace_share) = (portion(&invalidate)?, portion(&replace)?);
    let scaled = |share: Share, other: Share| u128::from(share.0) * u128::from(other.1);
    let whole = u128::from(invalidate_share.1) * u128::from(replace_share.1);
    if scaled(invalidate_share, replace_share) + scaled(replace_share, invalidate_share) > whole {
        return Err(replace.refuse("sums with invalidate_share to more than 1"));
    }
    let admitted = |bytes: &u64| {
        (ATTACH_BUDGET_MIN..=ATTACH_BUDGET_MAX).contains(bytes) && bytes.is_power_of_two()
    };
    let attach_budget = match budget.value() {
        Value::Integer(bytes) if admitted(bytes) => usize::try_from(*bytes).ok(),
        _ => None,
    };
    let attach_budget = attach_budget.ok_or_else(|| {
        budget.refuse(&format!(
            "is not a power of two from {ATTACH_BUDGET_MIN} to {ATTACH_BUDGET_MAX}"
        ))
    })?;
    let member = Member {
        retired_units,
        invalidate_share,
        replace_share,
        attach_budget,
        spare_slots: 0,
    };
    Ok((member, young))
}

struct Back<'t> {
    bytes: &'t [u8],
    at: usize,
}

impl Back<'_> {
    fn text(&mut self, word: &[u8]) -> Option<()> {
        while self.at > 0 && matches!(self.bytes[self.at - 1], b' ' | b'\t' | b'\n' | b'\r') {
            self.at -= 1;
        }
        self.bytes[..self.at].ends_with(word).then(|| {
            self.at -= word.len();
        })
    }
}

/// `cut` returns the byte range from the comma preceding the final `composition` member through its closing brace, inclusive. The backward scan relies on the rightmost `{` opening the `composition` value.
fn cut(text: &str) -> Option<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let mut back = Back {
        bytes,
        at: bytes.len(),
    };
    back.text(b"}")?;
    back.text(b"}")?;
    let end = back.at + 1;
    back.at = bytes[..back.at].iter().rposition(|&byte| byte == b'{')?;
    back.text(b":")?;
    back.text(format!("\"{MEMBER}\"").as_bytes())?;
    back.text(b",")?;
    Some(back.at..end)
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the composed measure, a module of the test build, alone reads `young` and `rest`"
    )
)]
pub(crate) struct Split {
    pub(crate) plain: String,
    pub(crate) member: Member,
    /// `young` holds `composition.young_keys`. A file without the key yields `None`.
    pub(crate) young: Option<u64>,
    pub(crate) rest: Value,
}

/// `split` removes the final `composition` member and returns the remaining JSON text, the decoded `Member`, and the parsed value of the remaining text.
pub(crate) fn split(bytes: &[u8]) -> Result<Split, String> {
    let root = json::parse(bytes)?;
    let Value::Object(mut members) = root else {
        return Err("is not an object".to_owned());
    };
    let Some(at) = members.iter().position(|(key, _)| key == MEMBER) else {
        return Err(format!("{MEMBER}: the key is missing"));
    };
    if at + 1 != members.len() {
        return Err(format!("{MEMBER}: the member is not the file's last"));
    }
    let last = Value::Object(members.split_off(at));
    let [field] = Field::root(&last).members([MEMBER])?;
    let (member, young) = member(&field)?;
    let rest = Value::Object(members);
    let unplain = || format!("{MEMBER}: its text is not a plain last member");
    let text = std::str::from_utf8(bytes).map_err(|_| unplain())?;
    let range = cut(text).ok_or_else(unplain)?;
    let plain = format!("{}{}", &text[..range.start], &text[range.end..]);
    match json::parse(plain.as_bytes()) {
        Ok(left) if left == rest => Ok(Split {
            plain,
            member,
            young,
            rest,
        }),
        _ => Err(unplain()),
    }
}

pub(crate) fn played(bytes: &[u8]) -> Result<Option<String>, String> {
    let composed = match json::parse(bytes) {
        Ok(Value::Object(members)) => members.iter().any(|(key, _)| key == MEMBER),
        _ => false,
    };
    if !composed {
        return Ok(None);
    }
    let Split { plain, member, .. } = split(bytes)?;
    let shares = [
        ("invalidate_share", member.invalidate_share),
        ("replace_share", member.replace_share),
    ];
    match shares.iter().find(|(_, share)| share.0 > 0) {
        Some((key, _)) => Err(format!(
            "{MEMBER}.{key}: is above 0, and a run of the product's owner plays no invalidation and no replace"
        )),
        None => Ok(Some(plain)),
    }
}
