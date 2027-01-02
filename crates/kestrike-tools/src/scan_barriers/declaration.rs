//! Each [`Site`] retains the complete declared object. [`declared`] requires nonempty `site` and
//! `symbol` strings and a valid [`Order`] for each site. Within a declaration, `site` values are
//! unique, as are `symbol` values.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read as _};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::refusal::{Class, End, Fault, Refusal};
use super::words::Order;
use crate::fixtures;
use crate::json::{self, DEPTH_REASON, Object, Value};
use crate::paths::pure_bytes;
use crate::python;
use crate::text::{Text, text};
use crate::verify_receipts::{Link, READ_LIMIT, open_nowait};

/// [`declared`] uses this message for site validation refusals.
pub const DECLARATION_REFUSAL: &str = "the declaration needs sites with unique symbols, unique names and an order of release or acquire";

/// A declared site that [`declared`] admitted: its whole object, its nonempty `site` and `symbol`
/// texts, and its order.
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    object: Object,
    site: Text,
    symbol: Text,
    order: Order,
    least: usize,
}

const MOST: usize = 64;

impl Site {
    /// `object` returns all members in declaration order.
    pub fn object(&self) -> &Object {
        &self.object
    }

    pub fn site(&self) -> &Text {
        &self.site
    }

    pub fn symbol(&self) -> &Text {
        &self.symbol
    }

    pub fn order(&self) -> Order {
        self.order
    }

    pub fn least(&self) -> usize {
        self.least
    }
}

/// `load_declaration` reads the `sites` member from the JSON object at `path` with its empty and `.`
/// components dropped, as Python's `pathlib` reads a path.
///
/// # Errors
///
/// `load_declaration` returns [`End::Refused`] with `unreadable declaration <path>: <statement>` if
/// reading the file fails, UTF-8 decoding fails, the JSON is malformed, or the root is not an object
/// with a `sites` member. The function propagates errors from [`declared`]. JSON nesting beyond
/// [`json::MAX_DEPTH`] causes `load_declaration` to return [`End::Fault`].
/// When metadata identifies a FIFO or device and the close succeeds, `load_declaration` returns
/// [`End::Refused`] with the statement `it is no regular file`.
pub fn load_declaration(path: &Path) -> Result<Vec<Site>, End> {
    loaded(path, fixtures::close)
}

/// `read_declaration` returns the bytes of the declaration at `path` from one open, and refuses
/// a file of more than [`READ_LIMIT`] bytes.
///
/// # Errors
///
/// `read_declaration` returns [`End::Refused`] with `unreadable declaration <path>: <statement>`.
pub fn read_declaration(path: &Path) -> Result<Vec<u8>, End> {
    read(path, fixtures::close)
}

fn unreadable(path: &Path, statement: &dyn std::fmt::Display) -> End {
    End::from(Refusal::new(text!(
        "unreadable declaration ",
        Text::from_os(path.as_os_str()),
        ": ",
        statement.to_string()
    )))
}

/// `loaded` opens the file once and reads at most `READ_LIMIT + 1` bytes through that
/// descriptor. `loaded` calls `close` even if the read fails. If the close fails, `loaded` returns
/// [`End::Refused`] with the close error.
pub(super) fn loaded(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Vec<Site>, End> {
    declared_in(path, &read(path, close)?)
}

fn read(path: &Path, close: impl FnOnce(File) -> io::Result<()>) -> Result<Vec<u8>, End> {
    let unreadable = |statement: &dyn std::fmt::Display| unreadable(path, statement);
    let pure = PathBuf::from(OsString::from_vec(pure_bytes(path.as_os_str().as_bytes())));
    let file = open_nowait(&pure, Link::Followed).map_err(|error| unreadable(&error))?;
    let mut bytes = Vec::new();
    let read = file.metadata().and_then(|status| {
        if status.is_file() || status.is_dir() {
            let mut within = (&file).take(READ_LIMIT + 1);
            within.read_to_end(&mut bytes).map(drop)
        } else {
            Err(io::Error::other("it is no regular file"))
        }
    });
    close(file).map_err(|error| unreadable(&error))?;
    read.map_err(|error| unreadable(&error))?;
    if bytes.len() as u64 > READ_LIMIT {
        return Err(unreadable(&format_args!(
            "it holds more than {READ_LIMIT} bytes"
        )));
    }
    Ok(bytes)
}

/// `declared_in` returns the sites [`load_declaration`] returns for a file of `bytes` at `path`.
///
/// # Errors
///
/// `declared_in` returns the same decoding, parsing, and validation errors as
/// [`load_declaration`] for the same `path` and `bytes`.
pub fn declared_in(path: &Path, bytes: &[u8]) -> Result<Vec<Site>, End> {
    let shown = Text::from_os(path.as_os_str());
    let unreadable = |statement: &dyn std::fmt::Display| unreadable(path, statement);
    let content = std::str::from_utf8(bytes).map_err(|error| unreadable(&error))?;
    let declaration = json::parse(content).map_err(|error| {
        if error.reason() == DEPTH_REASON {
            End::from(Fault::new(
                Class::RecursionError,
                text!(
                    "the declaration ",
                    shown.repr(),
                    " nests deeper than ",
                    json::MAX_DEPTH,
                    " levels"
                ),
            ))
        } else {
            unreadable(&error)
        }
    })?;
    let Value::Object(declaration) = declaration else {
        return Err(unreadable(&format_args!(
            "the declaration is a {}, not an object",
            python::type_name(&declaration)
        )));
    };
    let sites = declaration
        .get("sites")
        .ok_or_else(|| unreadable(&"the declaration holds no member sites"))?;
    declared(sites)
}

fn named<'a>(site: &'a Object, key: &str) -> Option<&'a Text> {
    match site.get(key) {
        Some(Value::String(text)) if !text.is_empty() => Some(text),
        _ => None,
    }
}

/// `declared` checks sites in array order. `sites` nests within [`json::MAX_DEPTH`] levels, since
/// `declared` copies each admitted object by recursion over its levels.
///
/// # Errors
///
/// `declared` returns [`End::Refused`] with [`DECLARATION_REFUSAL`] if `sites` is empty or has a type
/// other than array. The same refusal applies if a site is not an object, either `symbol` or `site` is
/// missing or is not a nonempty string, or `order` is missing, null, a boolean, a number, or a string
/// other than `release` or `acquire`. Where its names and its order stand, a site whose `least` is not written as
/// an integer from 1 to 64 is refused by its name: `3.0` is not. After validating the entries, `declared` returns
/// [`DECLARATION_REFUSAL`]
/// if two sites share a `symbol` or a `site`. `declared` returns [`End::Fault`] if the first
/// failing entry has nonempty strings for both `symbol` and `site` and an array or object for `order`.
pub fn declared(sites: &Value) -> Result<Vec<Site>, End> {
    let refused = || End::from(Refusal::new(DECLARATION_REFUSAL));
    let Value::Array(items) = sites else {
        return Err(refused());
    };
    if items.is_empty() {
        return Err(refused());
    }
    let mut found = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(object) = item else {
            return Err(refused());
        };
        let (Some(symbol), Some(site)) = (named(object, "symbol"), named(object, "site")) else {
            return Err(refused());
        };
        let order = match object.get("order") {
            Some(Value::String(name)) => Order::named(name),
            Some(kind @ (Value::Array(_) | Value::Object(_))) => {
                return Err(End::from(Fault::new(
                    Class::TypeError,
                    text!(
                        "the order of the declared site ",
                        site.repr(),
                        " is a ",
                        python::type_name(kind),
                        ", which names no order"
                    ),
                )));
            }
            _ => None,
        };
        let Some(order) = order else {
            return Err(refused());
        };
        let least = match object.get("least") {
            None => Some(1),
            Some(Value::Integer(asked)) => {
                (1..=MOST).find(|count| json::Integer::from(*count) == *asked)
            }
            Some(_) => None,
        };
        let Some(least) = least else {
            return Err(End::from(Refusal::new(text!(
                "the declared site ",
                site.repr(),
                format!(" asks a count `least` that is not written as an integer from 1 to {MOST}")
            ))));
        };
        found.push(Site {
            object: object.clone(),
            site: site.clone(),
            symbol: symbol.clone(),
            order,
            least,
        });
    }
    let symbols: HashSet<&Text> = found.iter().map(|site| &site.symbol).collect();
    let names: HashSet<&Text> = found.iter().map(|site| &site.site).collect();
    if symbols.len() != found.len() || names.len() != found.len() {
        return Err(refused());
    }
    Ok(found)
}
