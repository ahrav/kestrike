//! The values of the child's answers and the shape each answer must have.
//!
//! An answer is an object that holds the number `n` of its request and either `ok`, the request's value,
//! or `failed`, the step that did not give one; an answer of `file` that failed also names its `step`.
//! [`reply`] refuses every other member and every other type, so a value reaches its caller only in
//! the shape its request reads. The readers take each answer by value, so a text of the answer moves
//! into the result.

use crate::json::{Integer, Object, Value};
use crate::text::Text;

/// A call of the runner or the judge that gave no value the check reads.
///
/// The text of a raised error is `format(error)`, as the question renders it, which equals
/// `str(error)` when the error's class uses `object.__format__`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// The call raised an `Exception`: its class name and its text, rendered as [`Failed`] states.
    Exception { class: Text, text: Text },
    /// The call raised a `SystemExit`, a class that `except Exception` does not catch: its class name
    /// and its text, rendered as [`Failed`] states.
    Exit { class: Text, text: Text },
    /// The call raised an error whose rendering raised in turn: the class name and the text of that
    /// second error, rendered as [`Failed`] states.
    Rendering { class: Text, text: Text },
    /// The call returned a value of another type than the check reads; `class` names that type.
    Type { class: Text },
    /// When the question raises an exception while reading a `definitions` result, `class` holds the
    /// exception's class name and `text` holds its text, rendered as [`Failed`] states.
    Reading { class: Text, text: Text },
}

/// The runner returns the body of `Next` when the model defines `Next`, or `None` otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definitions {
    pub names: Vec<Text>,
    pub next: Option<Text>,
}

/// One case of the runner's `cases()`: its `coverage` where the case counts for the model, `None`
/// where it does not.
pub type Row = Option<Vec<Text>>;

/// The step of a cited file that failed: the read of its comment-blanked text or the mask of its
/// literals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Half {
    Read,
    Mask,
}

/// A cited Rust file as the judge gives it: its text with comments blanked, and that text with each
/// string and character literal blanked after its first character, the closing delimiter included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub code: Text,
    pub masked: Text,
}

/// An answer whose number matched its request's: the value of `ok`, or the object of `failed` with the
/// `step` member where the answer holds one.
pub(super) enum Reply {
    Ok(Value),
    Failed(Object, Option<Text>),
}

/// Why an answer is refused.
pub(super) enum Refused {
    Shape,
    Number,
    Pair,
}

/// `reply` reads the answer `value` to the request numbered `number`. The number is read first, so an
/// answer of another request is refused as such whatever else it holds.
pub(super) fn reply(value: Value, number: u64) -> Result<Reply, Refused> {
    let Value::Object(mut object) = value else {
        return Err(Refused::Shape);
    };
    match object.get("n") {
        Some(Value::Integer(n)) if *n == Integer::from(number) => {}
        Some(Value::Integer(_)) => return Err(Refused::Number),
        _ => return Err(Refused::Shape),
    }
    let step = match object.remove("step") {
        None => None,
        Some(Value::String(step)) => Some(step),
        Some(_) => return Err(Refused::Shape),
    };
    if object.len() != 2 {
        return Err(Refused::Shape);
    }
    match (object.remove("ok"), object.remove("failed")) {
        (Some(value), None) if step.is_none() => Ok(Reply::Ok(value)),
        (None, Some(Value::Object(failed))) if step.is_none() && is_pair(&failed) => {
            Err(Refused::Pair)
        }
        (None, Some(Value::Object(failed))) => Ok(Reply::Failed(failed, step)),
        _ => Err(Refused::Shape),
    }
}

fn is_pair(failed: &Object) -> bool {
    failed.len() == 1
        && matches!(failed.get("kind"), Some(Value::String(kind)) if kind.to_str() == Some("pair"))
}

/// `raised` reads a failed step: its kind, its class and, for a raised error, its text.
pub(super) fn raised(mut failed: Object) -> Option<Failed> {
    let kind = string(failed.remove("kind")?)?;
    let kind = kind.to_str()?;
    if kind == "type" {
        let [class] = fields(failed, ["class"])?;
        return Some(Failed::Type {
            class: string(class)?,
        });
    }
    let [class, text] = fields(failed, ["class", "text"])?;
    let (class, text) = (string(class)?, string(text)?);
    match kind {
        "exception" => Some(Failed::Exception { class, text }),
        "exit" => Some(Failed::Exit { class, text }),
        "rendering" => Some(Failed::Rendering { class, text }),
        "reading" => Some(Failed::Reading { class, text }),
        _ => None,
    }
}

/// `string` is the text `value` holds.
pub(super) fn string(value: Value) -> Option<Text> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

/// `list` is the items of the array `value`, each read by `item`.
pub(super) fn list<T>(value: Value, item: impl FnMut(Value) -> Option<T>) -> Option<Vec<T>> {
    match value {
        Value::Array(items) => items.into_iter().map(item).collect(),
        _ => None,
    }
}

/// `strings` is the list of texts `value` holds.
pub(super) fn strings(value: Value) -> Option<Vec<Text>> {
    list(value, string)
}

/// `members` is the values of `keys` in the object `value`, which holds those members and no other.
pub(super) fn members<const N: usize>(value: Value, keys: [&str; N]) -> Option<[Value; N]> {
    match value {
        Value::Object(object) => fields(object, keys),
        _ => None,
    }
}

/// `fields` is the values of `keys` in `object`, which holds those members and no other.
pub(super) fn fields<const N: usize>(mut object: Object, keys: [&str; N]) -> Option<[Value; N]> {
    if object.len() != N {
        return None;
    }
    let found = keys.map(|key| object.remove(key));
    if found.iter().any(Option::is_none) {
        return None;
    }
    Some(found.map(|value| value.expect("each member was found")))
}
