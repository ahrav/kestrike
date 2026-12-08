#![allow(unused_variables)]
use super::Error;
use crate::json::Value;
use crate::text::Text;
use std::path::Path;
pub fn load_inventory(inventory: &Path, registry: &Path, catalog: &Path) -> Result<Value, Error> {
    todo!()
}
pub fn cited_tests(record: &Value) -> Vec<Text> {
    todo!()
}
