//! The records of a deployment that the descriptor's writer reads: one deployment record, which
//! names the deployment, says whether it serves customers, states its revision, the release's
//! id and three further members where it has them, and lists its hosts; and one host record for
//! each listed host, with the digest the host reports and the digests it can start.
//!
//! SITE-FORM: a site file is one of two forms, each line ended by a line feed. A deployment
//! record:
//!
//! ```text
//! deployment-record=1
//! deployment=<name>
//! customers=<word>
//! revision=<the commit's full name>
//! release-id=<number>
//! configuration-sha256=<digest>
//! policy=<number>
//! color-order=<color>,<color>
//! host=<name>
//! ```
//!
//! The four lines from `release-id=` to `color-order=` are each optional and stand in this
//! order; one `host=` line or more closes the record, and no host stands twice. A host record:
//!
//! ```text
//! host-record=1
//! deployment=<name>
//! host=<name>
//! reported=<digest> state=<fresh or stale>
//! startable=<digest>
//! ran=<digest>
//! ```
//!
//! The `reported=` line is optional; no, one or several `startable=` lines follow it, and then
//! no, one or several `ran=` lines, the builds that have run on the host. No digest stands
//! twice among a record's `startable=` lines, and none twice among its `ran=` lines. A name is
//! one or more ASCII letters, digits, `-`, `_` and `.`. A number is `0` or digits that open
//! with no `0`: the id below 2^64, the policy below 2^32 and a color below 2^16, and a color
//! stands once in its order.
//!
//! A `ran=` line is read and selects nothing: a build that a host neither reports nor can
//! start has no entry in a release's list on its history alone.

use super::bound::{named, revision, spelled};

/// A member of a record that the descriptor states with its source: the value as the record
/// spells it and the line that states it, counted from 1.
pub(super) type Member<'s> = Option<(&'s str, usize)>;

/// A deployment record.
pub(super) struct Deployment<'s> {
    pub(super) name: &'s str,
    /// The word behind `customers=`; `none` for a deployment that serves no customer.
    pub(super) customers: &'s str,
    pub(super) revision: &'s str,
    pub(super) id: Member<'s>,
    pub(super) configuration: Member<'s>,
    pub(super) policy: Member<'s>,
    pub(super) colors: Member<'s>,
    /// The hosts the record lists, in its order.
    pub(super) roster: Vec<&'s str>,
}

/// A host record.
pub(super) struct Host<'s> {
    pub(super) deployment: &'s str,
    pub(super) name: &'s str,
    /// The digest the host reports, whether the record calls the report stale, and the line.
    pub(super) reported: Option<(&'s str, bool, usize)>,
    /// Each digest the host can start, with its line.
    pub(super) startable: Vec<(&'s str, usize)>,
}

/// A site file of either form.
pub(super) enum Site<'s> {
    Deployment(Deployment<'s>),
    Host(Host<'s>),
}

/// The number `field` spells: `0`, or digits that open with no `0`, within `T`.
fn number<T: std::str::FromStr>(field: &str) -> Option<T> {
    let spelled = field == "0" || !field.starts_with('0');
    let digits = !field.is_empty() && field.bytes().all(|byte| byte.is_ascii_digit());
    (spelled && digits).then(|| field.parse().ok())?
}

/// Whether `order` names one color or more, each below 2^16 and once.
fn colors(order: &str) -> bool {
    let mut seen = Vec::new();
    order.split(',').all(|color| {
        let color = number::<u16>(color);
        let fresh = color.is_some_and(|color| !seen.contains(&color));
        seen.extend(color);
        fresh
    })
}

/// The lines of a site file behind its form line, taken in their order by their keys.
struct Lines<'s> {
    lines: std::iter::Peekable<std::iter::Enumerate<std::str::SplitTerminator<'s, char>>>,
}

impl<'s> Lines<'s> {
    /// The value and the number of the next line where the line opens with `key`, which is
    /// then taken; none for another line and at the text's end.
    fn keyed(&mut self, key: &str) -> Option<(&'s str, usize)> {
        let (at, line) = self.lines.peek()?;
        let value = line.strip_prefix(key)?;
        let number = at + 1;
        self.lines.next();
        Some((value, number))
    }

    /// The value of the next line, which the form owes under `key` with a value `valued` takes.
    fn owed(&mut self, key: &str, valued: impl Fn(&str) -> bool) -> Result<&'s str, String> {
        let number = self.lines.peek().map(|(at, _)| at + 1);
        match self.keyed(key) {
            Some((value, _)) if valued(value) => Ok(value),
            _ => Err(misplaced(number)),
        }
    }

    /// The optional member under `key`, with a value `valued` takes.
    fn member(&mut self, key: &str, valued: impl Fn(&str) -> bool) -> Result<Member<'s>, String> {
        match self.keyed(key) {
            Some((value, number)) if !valued(value) => Err(misplaced(Some(number))),
            member => Ok(member),
        }
    }
}

/// The refusal of the line `number`, or of the text's end where there is no such line.
fn misplaced(number: Option<usize>) -> String {
    match number {
        Some(number) => format!("line {number} is no line of a site file in its place"),
        None => "the file ends ahead of a line its form owes".to_owned(),
    }
}

/// The site file `text` (SITE-FORM).
///
/// # Errors
///
/// The sentence of the first fault of the file's form, with its line counted from 1.
pub(super) fn read(text: &str) -> Result<Site<'_>, String> {
    if !text.is_empty() && !text.ends_with('\n') {
        let last = text.lines().count();
        return Err(format!("line {last} is not ended by a line feed"));
    }
    let mut lines = Lines {
        lines: text.split_terminator('\n').enumerate().peekable(),
    };
    let digest = |value: &str| spelled(value).is_some();
    let form = lines.lines.next().map(|(_, line)| line);
    let site = if form == Some("deployment-record=1") {
        let name = lines.owed("deployment=", named)?;
        let customers = lines.owed("customers=", named)?;
        let revision = lines.owed("revision=", revision)?;
        let id = lines.member("release-id=", |value| number::<u64>(value).is_some())?;
        let configuration = lines.member("configuration-sha256=", digest)?;
        let policy = lines.member("policy=", |value| number::<u32>(value).is_some())?;
        let colors = lines.member("color-order=", colors)?;
        let mut roster = vec![lines.owed("host=", named)?];
        while let Some((host, number)) = lines.keyed("host=") {
            if !named(host) || roster.contains(&host) {
                return Err(misplaced(Some(number)));
            }
            roster.push(host);
        }
        Site::Deployment(Deployment {
            name,
            customers,
            revision,
            id,
            configuration,
            policy,
            colors,
            roster,
        })
    } else if form == Some("host-record=1") {
        let deployment = lines.owed("deployment=", named)?;
        let name = lines.owed("host=", named)?;
        let reported = match lines.keyed("reported=") {
            None => None,
            Some((stated, number)) => {
                let read = stated.split_once(" state=").and_then(|(digest, state)| {
                    let stale = match state {
                        "fresh" => false,
                        "stale" => true,
                        _ => return None,
                    };
                    Some((spelled(digest)?, stale, number))
                });
                Some(read.ok_or_else(|| misplaced(Some(number)))?)
            }
        };
        let mut lists = [Vec::new(), Vec::new()];
        for (list, key) in lists.iter_mut().zip(["startable=", "ran="]) {
            while let Some((stated, number)) = lines.keyed(key) {
                let fresh = !list.iter().any(|(held, _)| *held == stated);
                if !digest(stated) || !fresh {
                    return Err(misplaced(Some(number)));
                }
                list.push((stated, number));
            }
        }
        let [startable, _] = lists;
        Site::Host(Host {
            deployment,
            name,
            reported,
            startable,
        })
    } else {
        return Err(misplaced(Some(1)));
    };
    match lines.lines.peek() {
        None => Ok(site),
        Some((at, _)) => Err(misplaced(Some(at + 1))),
    }
}
