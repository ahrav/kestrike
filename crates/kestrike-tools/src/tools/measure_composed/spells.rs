//! `spells` reads the `drive_seconds` member of a cell record, finds each phase's slow spells and reports whether every slow second of a spell shows that the drive was slow.

use std::fmt::Write as _;

use crate::measure::reader::{self, Value};
use crate::measure::tape::quoted;

pub const MEMBER: &str = "drive_seconds";
const SPELL_SECONDS: usize = 3;
const APART_SECONDS: usize = 30;
const WRITES_OUT: u64 = 4;
const GAPS_US: u64 = 100_000;

#[derive(Clone, Copy)]
struct Second {
    writes_out_least: Option<u64>,
    write_at_drive_us: Option<u64>,
    poll_gaps_us: Option<u64>,
    written_bytes: u64,
}

fn second(value: &Value) -> Option<Second> {
    let Value::Array(members) = value else {
        return None;
    };
    let [least, at_drive, gaps, Value::Integer(bytes), counts @ ..] = members.as_slice() else {
        return None;
    };
    let stated = |value: &Value| match value {
        Value::Null => Some(None),
        Value::Integer(number) => Some(Some(*number)),
        _ => None,
    };
    if !matches!(counts.len(), 0 | 5) || !counts.iter().all(|count| stated(count).is_some()) {
        return None;
    }
    Some(Second {
        writes_out_least: stated(least)?,
        write_at_drive_us: stated(at_drive)?,
        poll_gaps_us: stated(gaps)?,
        written_bytes: *bytes,
    })
}

fn lower_median(mut values: Vec<u64>) -> Option<u64> {
    values.sort_unstable();
    values.get(values.len().saturating_sub(1) / 2).copied()
}

fn slow(second: &Second, median: u64) -> bool {
    let ended = second.written_bytes > 0 || second.write_at_drive_us.is_some();
    let out = second.writes_out_least.is_some_and(|least| least > 0);
    (ended || out) && u128::from(second.written_bytes) * 5 < u128::from(median) * 4
}

/// `lacking` lists unmet slow-drive criteria: `writes_out_least` ≥ 4, `write_at_drive_us` ≥ 1.5 times the phase's lower median write time, and `poll_gaps_us` < 100,000. A missing measurement or median fails the corresponding criterion.
fn lacking(second: &Second, median_us: Option<u64>) -> Vec<&'static str> {
    let late = |at_drive: u64, median: u64| u128::from(at_drive) * 2 >= u128::from(median) * 3;
    let shows = [
        (
            "writes_out_least",
            second
                .writes_out_least
                .is_some_and(|least| least >= WRITES_OUT),
        ),
        (
            "write_at_drive_us",
            (second.write_at_drive_us.zip(median_us)).is_some_and(|(us, median)| late(us, median)),
        ),
        (
            "poll_gaps_us",
            second.poll_gaps_us.is_some_and(|gaps| gaps < GAPS_US),
        ),
    ];
    (shows.iter().filter(|(_, shown)| !shown))
        .map(|(name, _)| *name)
        .collect()
}

fn grouped(seconds: &[Second], median: u64) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (at, second) in seconds.iter().enumerate() {
        if !slow(second, median) {
            continue;
        }
        match groups.last_mut() {
            Some(group)
                if group
                    .last()
                    .is_some_and(|last| at - last - 1 <= APART_SECONDS) =>
            {
                group.push(at);
            }
            _ => groups.push(vec![at]),
        }
    }
    groups.retain(|group| group.len() >= SPELL_SECONDS);
    groups
}

fn word(shown: bool) -> &'static str {
    match shown {
        true => "shown",
        false => "unshown",
    }
}

fn number(stated: Option<u64>) -> String {
    stated.map_or("null".to_owned(), |number| number.to_string())
}

fn phased((serial, phase): (&str, &str), seconds: &[Second], text: &mut String) -> usize {
    let bytes = seconds.iter().map(|second| second.written_bytes).collect();
    let Some(median) = lower_median(bytes) else {
        return 0;
    };
    let timed = seconds.iter().filter_map(|second| second.write_at_drive_us);
    let median_us = lower_median(timed.collect());
    let spells = grouped(seconds, median);
    for spell in &spells {
        let lacks: Vec<_> = (spell.iter())
            .map(|&at| lacking(&seconds[at], median_us))
            .collect();
        let (first, last) = (spell[0], spell[spell.len() - 1]);
        let shown = word(lacks.iter().all(Vec::is_empty));
        let _ = writeln!(
            text,
            "SPELL serial={serial} phase={phase} first={first} last={last} slow_seconds={} median_second_bytes={median} median_write_us={} {shown}",
            spell.len(),
            number(median_us),
        );
        for (&at, lacks) in spell.iter().zip(&lacks) {
            let second = &seconds[at];
            let _ = write!(
                text,
                "SECOND phase={phase} second={at} written_bytes={} writes_out_least={} write_at_drive_us={} poll_gaps_us={} {}",
                second.written_bytes,
                number(second.writes_out_least),
                number(second.write_at_drive_us),
                number(second.poll_gaps_us),
                word(lacks.is_empty()),
            );
            for name in lacks {
                let _ = write!(text, " {name}");
            }
            text.push('\n');
        }
    }
    spells.len()
}

fn serial(members: &[(String, Value)]) -> Option<String> {
    let member = |members: &[(String, Value)], key: &str| {
        let found = members.iter().find(|(name, _)| name == key);
        found.map(|(_, value)| value.clone())
    };
    match member(members, "full") {
        None => Some("null".to_owned()),
        Some(Value::Object(full)) => match member(&full, "drive")? {
            Value::Object(drive) => match member(&drive, "serial")? {
                Value::Text(serial) => Some(quoted(&serial)),
                _ => None,
            },
            _ => None,
        },
        Some(_) => None,
    }
}

pub fn spells(record: &[u8]) -> Result<String, String> {
    let record = reader::parse(record).map_err(|fault| format!("the record: {fault}"))?;
    let Value::Object(members) = &record else {
        return Err("the record is no JSON object".to_owned());
    };
    let stated = members.iter().find(|(name, _)| name == MEMBER);
    let Some((_, Value::Object(phases))) = stated else {
        return Err(format!(
            "the record: the member {MEMBER} is missing or of another form"
        ));
    };
    let serial = serial(members).ok_or("the record: the member full is of another form")?;
    let (mut text, mut count) = (String::new(), 0usize);
    for (phase, listed) in phases {
        let Value::Array(listed) = listed else {
            return Err(format!("the record: {MEMBER}.{phase} is no list"));
        };
        let mut seconds = Vec::with_capacity(listed.len());
        for (at, value) in listed.iter().enumerate() {
            let read = second(value).ok_or_else(|| {
                format!("the record: {MEMBER}.{phase}: second {at} is of another form")
            })?;
            seconds.push(read);
        }
        count += phased((&serial, phase), &seconds, &mut text);
    }
    Ok(format!("SPELLS {count}\n{text}"))
}

#[cfg(test)]
#[path = "spells_tests.rs"]
mod tests;
