//! The `bound` member of the configuration file: the store table and the directory version that the file is
//! for. The member is optional, each of its five parts is required, and each part has one form
//! ([`BoundFile::stated`]).

use kestrike::failover::records::Namespace;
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
