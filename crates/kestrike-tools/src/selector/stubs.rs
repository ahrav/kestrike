#![allow(unused_variables, clippy::too_many_arguments)]
use super::{Error, Identities, Listing, Reported, Summary};
use crate::json::{Integer, Object, Value};
use crate::text::Text;
use std::collections::BTreeSet;
use std::path::Path;
pub fn load_inventory(inventory: &Path, registry: &Path, catalog: &Path) -> Result<Value, Error> {
    todo!()
}
pub fn cited_tests(record: &Value) -> Vec<Text> {
    todo!()
}
    inventory: &Value,
    module: &Text,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    todo!()
}
    inventory: &Value,
    crates: &[Text],
    targets: &[Text],
    listing: &Listing,
    ignored: &Listing,
    entry: Option<&Value>,
    arch: Option<&str>,
) -> Result<(Object, Identities), Reported> {
    todo!()
}
    inventory: &Value,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    todo!()
}
    inventory: &Value,
    listing: &Listing,
    ignored: &Listing,
    selection: &[Text],
) -> Result<(Object, Identities), Reported> {
    todo!()
}
    inventory: &Value,
    cfg: &str,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    todo!()
}
    inventory: &Value,
    lane: &Text,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    todo!()
}
    report: Object,
    identities: &Identities,
    summaries: &[(String, Summary)],
    exit: &Integer,
    unfiltered: bool,
) -> Result<Object, Reported> {
    todo!()
}
    todo!()
}
    summaries: &[(String, Summary)],
    module: &Text,
    report: &Object,
) -> Result<Vec<(String, Summary)>, Reported> {
    todo!()
}
    text: &Text,
    seeds: &Integer,
    report: Object,
    identities: &Identities,
    exit: &Integer,
) -> Result<Object, Reported> {
    todo!()
}
pub fn judge_rows(
    top: &Path,
    declared: &Value,
    text: &Text,
    summaries: &[(String, Summary)],
) -> Result<Vec<Value>, Error> {
    todo!()
}
pub fn libtest_lane(top: &Path, declared: &Value) -> Result<bool, Error> {
    todo!()
}
pub fn custom_harnesses(top: &Path, krate: &Text) -> Result<BTreeSet<Text>, Error> {
    todo!()
}
