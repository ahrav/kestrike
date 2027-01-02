//! The `bound` member of the configuration file: the store table and the directory version that a start is for.
//! A start whose file states the member holds each part to what it read, and ends where one differs or was not
//! read: the three table parts to the `DescribeTable` reply that opened the table ([`Bound::table`]), and the
//! two directory parts to the directory file ([`Bound::directory`]), at the load and at each read of the loop
//! while the run has admitted no directory. A directory of a higher version than the stated one passes: the
//! member states the digest of one version and no listing, so nothing here compares a later version with it.
//!
//! NO-ACCOUNT-NUMBER: no line of an [`Unheld`] prints an account's number, the stated one or the read one.

use std::fmt;
use std::path::Path;

use kestrike::failover::records::Namespace;
use kestrike_aws::Home;
use serde::Deserialize;
use serde_json::Value;

/// The member as the file spells it. Each part is required, and each holds any JSON value, so a part of another
/// form is refused by its name ([`BoundFile::stated`]) and not by its place in the file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BoundFile {
    table_id: Value,
    table_account: Value,
    table_region: Value,
    directory_version: Value,
    directory_sha256: Value,
}

/// The member's parts, each in its form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    /// The table's `TableId` as [`table_id`] prints one.
    table_id: String,
    /// Twelve decimal digits.
    account: String,
    /// A region in the form of the file's `region`.
    region: String,
    /// The lowest directory version a start admits.
    version: u64,
    /// The SHA-256 of the directory file's bytes at `version`, 64 lowercase hexadecimal digits.
    sha256: String,
}

/// A store exchange that states where the provider says its table stands.
pub trait Homed {
    /// The region and the account of the opened table's own name at the provider, `None` where the open read
    /// none.
    fn home(&self) -> Option<Home>;
}

/// A `TableId` as a run prints it: 32 lowercase hexadecimal digits in groups of 8, 4, 4, 4 and 12.
pub(crate) fn table_id(instance: Namespace) -> String {
    let id = u128::from_be_bytes(instance.bytes());
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        id >> 96,
        (id >> 80) & 0xffff,
        (id >> 64) & 0xffff,
        (id >> 48) & 0xffff,
        id & 0xffff_ffff_ffff
    )
}

fn printed_id(text: &str) -> bool {
    text.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        && text
            .bytes()
            .all(|byte| matches!(byte, b'-' | b'0'..=b'9' | b'a'..=b'f'))
}

/// The string `value` holds where it has the form `form` accepts.
fn text(value: &Value, form: fn(&str) -> bool) -> Option<&str> {
    value.as_str().filter(|text| form(text))
}

impl BoundFile {
    /// The parts in their forms.
    ///
    /// # Errors
    ///
    /// The name of the first part, in the member's order, whose value is outside its form: a `TableId` in the
    /// printed form, an account of twelve decimal digits, a region in the form of the file's `region`, a
    /// version that is an unsigned integer of 64 bits, as a directory file's is, and a digest of 64 lowercase
    /// hexadecimal digits.
    pub(crate) fn stated(&self) -> Result<Bound, &'static str> {
        let account =
            |text: &str| text.len() == 12 && text.bytes().all(|byte| byte.is_ascii_digit());
        let region = |text: &str| kestrike_aws::Config::new(kestrike_aws::DYNAMODB, text).is_some();
        let digest = |text: &str| crate::file::key(text).is_some();
        let table_id = text(&self.table_id, printed_id).ok_or("bound.table_id")?;
        let account = text(&self.table_account, account).ok_or("bound.table_account")?;
        let region = text(&self.table_region, region).ok_or("bound.table_region")?;
        let version = (self.directory_version.as_u64()).ok_or("bound.directory_version")?;
        let sha256 = text(&self.directory_sha256, digest).ok_or("bound.directory_sha256")?;
        Ok(Bound {
            table_id: table_id.to_owned(),
            account: account.to_owned(),
            region: region.to_owned(),
            version,
            sha256: sha256.to_owned(),
        })
    }
}

/// The first part that a start read other than stated, or did not read, with the place it read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unheld {
    part: Part,
    /// The table by its word and endpoint, or the directory file by its path.
    place: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    TableId {
        stated: String,
        read: String,
    },
    /// The reply held no `TableArn` of the form that names an account and a region.
    Homeless,
    Account,
    Region {
        stated: String,
        read: String,
    },
    Version {
        stated: u64,
        read: u64,
    },
    Sha256 {
        stated: String,
        read: String,
        version: u64,
    },
}

impl Bound {
    /// Holds the three table parts to an opened table: its `TableId`, `instance`, and the `home` its reply
    /// named. `place` names the table in the refusal.
    ///
    /// # Errors
    ///
    /// The first part that differs, in the member's order; a reply that named no home fails at the account:
    /// what was not read is not equal.
    pub(crate) fn table(
        &self,
        instance: Namespace,
        home: Option<&Home>,
        place: String,
    ) -> Result<(), Unheld> {
        let read = table_id(instance);
        let part = match home {
            _ if read != self.table_id => Part::TableId {
                stated: self.table_id.clone(),
                read,
            },
            None => Part::Homeless,
            Some(home) if home.account != self.account => Part::Account,
            Some(home) if home.region != self.region => Part::Region {
                stated: self.region.clone(),
                read: home.region.clone(),
            },
            Some(_) => return Ok(()),
        };
        Err(Unheld { part, place })
    }

    /// Holds the two directory parts to the directory file at `path`, which reads `version` and whose bytes
    /// have the digest `sha256`.
    ///
    /// # Errors
    ///
    /// A version below the stated one, or the stated version with another digest.
    pub(crate) fn directory(&self, path: &Path, version: u64, sha256: &str) -> Result<(), Unheld> {
        let part = if version < self.version {
            Part::Version {
                stated: self.version,
                read: version,
            }
        } else if version == self.version && sha256 != self.sha256 {
            Part::Sha256 {
                stated: self.sha256.clone(),
                read: sha256.to_owned(),
                version,
            }
        } else {
            return Ok(());
        };
        let place = format!("directory file {}", path.display());
        Err(Unheld { part, place })
    }
}

/// The line of a run that held the member: the `TableId`, the region and the lowest directory version, and no
/// account's number.
impl fmt::Display for Bound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            table_id,
            account: _,
            region,
            version,
            sha256: _,
        } = self;
        write!(
            f,
            "this start is bound to TableId {table_id} in region {region}, under the stated account, and to \
             directory version {version} or higher, as `bound` in the file of `--config` states"
        )
    }
}

impl fmt::Display for Unheld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let place = &self.place;
        let unread = "the start read no record and wrote none";
        match &self.part {
            Part::TableId { stated, read } => write!(
                f,
                "configuration field \"bound.table_id\": stated {stated}, {place} reads {read}; {unread}"
            ),
            Part::Homeless => write!(
                f,
                "configuration field \"bound.table_account\": the DescribeTable reply of {place} names no account \
                 and no region in the form arn:<partition>:dynamodb:<region>:<account>:table/<table>; {unread}"
            ),
            Part::Account => write!(
                f,
                "configuration field \"bound.table_account\": the account of {place} differs from the stated one; \
                 {unread}"
            ),
            Part::Region { stated, read } => write!(
                f,
                "configuration field \"bound.table_region\": stated {stated}, {place} reads {read}; {unread}"
            ),
            Part::Version { stated, read } => write!(
                f,
                "configuration field \"bound.directory_version\": stated {stated}, {place} reads {read}"
            ),
            Part::Sha256 {
                stated,
                read,
                version,
            } => write!(
                f,
                "configuration field \"bound.directory_sha256\": stated {stated} for version {version}, {place} \
                 reads {read} at that version"
            ),
        }
    }
}
