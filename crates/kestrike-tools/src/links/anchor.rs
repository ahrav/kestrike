use std::path::Path;

use super::check::{Asker, End};
use crate::json::Object;
use crate::text::Text;

#[derive(Default)]
pub(super) struct Across {}

pub(super) fn anchor(
    _asker: &mut Asker<'_>,
    _across: &mut Across,
    _root: &Path,
    _label: &Text,
    _anchor: &Object,
    _refusals: &mut Vec<Text>,
) -> Result<(), End> {
    Ok(())
}
