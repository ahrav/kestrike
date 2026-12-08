//! The exit codes by which a rule reads a lane's run as interrupted.

use crate::json::{Integer, Value};
use crate::python;

/// The exit codes of an interrupted run: 124 from `timeout`, and 130 and 143 from a process that
/// `SIGINT` or `SIGTERM` ended.
const INTERRUPTED: [u64; 3] = [124, 130, 143];

/// `interrupted` holds where `exit` equals one of [`INTERRUPTED`] by [`python::equal`], so the
/// float `124.0` is interrupted as the integer is.
pub(super) fn interrupted(exit: &Value) -> bool {
    INTERRUPTED
        .iter()
        .any(|code| python::equal(exit, &Value::Integer(Integer::from(*code))))
}
