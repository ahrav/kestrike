//! The text form of an LLVM instrumentation profile: header lines that open with `:`, then one
//! record a function, with blank lines and lines that open with `#` skipped. A record is the
//! function's name, its shape hash, the count of its counters and each counter, and, where a line
//! that reads as a number follows, its value data: the count of kinds and, for each kind, its id, the
//! count of its sites and, for each site, the count of its values and each value as `VALUE:COUNT`.
//! A value of kind 0 is the name of a function an indirect call reached.

/// The kind of value data whose values are function names.
pub const CALL_TARGETS: u32 = 0;

/// The value data of one kind: its id and, for each site, each value with its count.
pub type Kind = (u32, Vec<Vec<(String, u64)>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub hash: u64,
    pub counters: Vec<u64>,
    pub kinds: Vec<Kind>,
}

impl Record {
    /// `count` returns the sum of the counters, capped at `u64::MAX`.
    pub fn count(&self) -> u64 {
        self.counters
            .iter()
            .fold(0, |sum, counter| sum.saturating_add(*counter))
    }

    /// `add` adds the counters of `other` by position and its value counts by value within each
    /// site, each sum capped at `u64::MAX`.
    ///
    /// # Errors
    ///
    /// The two records differ in the count of their counters, kinds or sites, or in a kind's id.
    pub fn add(&mut self, other: &Self) -> Result<(), String> {
        let shaped = |record: &Self| -> Vec<(u32, usize)> {
            let kinds = record.kinds.iter();
            kinds.map(|(id, sites)| (*id, sites.len())).collect()
        };
        if self.counters.len() != other.counters.len() || shaped(self) != shaped(other) {
            return Err(format!(
                "two records of {} with the hash {} differ in their counters or value sites",
                self.name, self.hash
            ));
        }
        for (sum, counter) in self.counters.iter_mut().zip(&other.counters) {
            *sum = sum.saturating_add(*counter);
        }
        for ((_, sites), (_, added)) in self.kinds.iter_mut().zip(&other.kinds) {
            for (site, values) in sites.iter_mut().zip(added) {
                for (value, count) in values {
                    match site.iter_mut().find(|(held, _)| held == value) {
                        Some((_, sum)) => *sum = sum.saturating_add(*count),
                        None => site.push((value.clone(), *count)),
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub header: Vec<String>,
    pub records: Vec<Record>,
}

/// `number` reads `line` as ASCII decimal digits that fit `T`; `what` and `of` name the field and
/// the function in the error.
fn number<T: std::str::FromStr>(line: Option<&str>, what: &str, of: &str) -> Result<T, String> {
    line.filter(|line| !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|line| line.parse().ok())
        .ok_or_else(|| match line {
            Some(line) => format!("the record of {of} holds {line:?} where {what} stands"),
            None => format!("the profile ends inside the record of {of}, ahead of {what}"),
        })
}

/// `parse` reads a profile's text.
///
/// # Errors
///
/// A field that is no run of ASCII digits that fits its type, a value line without a `:`, a record
/// the text ends inside, and a record with a bitmap, which opens with `$`.
pub fn parse(text: &str) -> Result<Profile, String> {
    let mut lines = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .peekable();
    let mut profile = Profile::default();
    while let Some(line) = lines.next_if(|line| line.starts_with(':')) {
        profile.header.push(line.to_owned());
    }
    while let Some(name) = lines.next() {
        let hash = number(lines.next(), "the hash", name)?;
        let counted: usize = number(lines.next(), "the count of counters", name)?;
        let mut counters = Vec::new();
        for _ in 0..counted {
            counters.push(number(lines.next(), "a counter", name)?);
        }
        if lines.peek().is_some_and(|line| line.starts_with('$')) {
            return Err(format!("the record of {name} holds a bitmap"));
        }
        let mut kinds = Vec::new();
        let numbered = |line: &&str| line.bytes().all(|byte| byte.is_ascii_digit());
        if let Some(line) = lines.next_if(numbered) {
            for _ in 0..number::<usize>(Some(line), "the count of kinds", name)? {
                let id = number(lines.next(), "a kind's id", name)?;
                let mut sites = Vec::new();
                for _ in 0..number::<usize>(lines.next(), "the count of sites", name)? {
                    let mut values = Vec::new();
                    for _ in 0..number::<usize>(lines.next(), "the count of values", name)? {
                        let (value, count) = lines
                            .next()
                            .and_then(|line| line.rsplit_once(':'))
                            .ok_or_else(|| format!("the record of {name} lacks a value line"))?;
                        values.push((value.to_owned(), number(Some(count), "a count", name)?));
                    }
                    sites.push(values);
                }
                kinds.push((id, sites));
            }
        }
        profile.records.push(Record {
            name: name.to_owned(),
            hash,
            counters,
            kinds,
        });
    }
    Ok(profile)
}

/// `written` writes `profile` in the form [`parse`] reads.
pub fn written(profile: &Profile) -> String {
    let mut text = String::new();
    let mut line = |piece: &dyn std::fmt::Display| text.push_str(&format!("{piece}\n"));
    profile.header.iter().for_each(|header| line(header));
    for record in &profile.records {
        line(&record.name);
        line(&record.hash);
        line(&record.counters.len());
        record.counters.iter().for_each(|counter| line(counter));
        if !record.kinds.is_empty() {
            line(&record.kinds.len());
        }
        for (id, sites) in &record.kinds {
            line(id);
            line(&sites.len());
            for values in sites {
                line(&values.len());
                for (value, count) in values {
                    line(&format!("{value}:{count}"));
                }
            }
        }
        line(&"");
    }
    text
}
