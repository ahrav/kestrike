//! The rule scan keeps each recorded event's source location for diagnostics.

mod config;
mod index;
mod modules;
mod resolve;

pub(super) use resolve::{Corpus, Report};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, atomic::AtomicBool};

use proc_macro2::Span;

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    line: usize,
    column: usize,
}

impl From<Span> for Place {
    fn from(span: Span) -> Self {
        let pos = span.start();
        Self {
            line: pos.line,
            column: pos.column.saturating_add(1),
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}:{}", self.line, self.column)
    }
}

struct Site {
    place: Place,
    owner: usize,
    inline: String,
    impl_owner: Option<Vec<String>>,
}

enum Value {
    Text(String),
    Constant(Vec<String>),
    Parameter(usize, usize),
    Unbound(String, Option<usize>),
    Branches(Arc<[Self]>),
    Binding(Arc<Bound>),
    Diverges,
    Unknown(&'static str),
}

struct Bound {
    value: Value,
    changed: AtomicBool,
}

struct Function {
    name: String,
    site: Site,
    visible: bool,
    method: bool,
    associated: bool,
    arity: usize,
    min_arity: usize,
    local: bool,
    changed: bool,
    returns: Vec<(Site, Value)>,
}

struct Call {
    path: Vec<String>,
    args: Vec<Value>,
    min_arity: usize,
    generic: bool,
    method: bool,
    local: Option<usize>,
    shadowed: bool,
}

enum Event {
    Sink(Value),
    Const {
        name: String,
        value: Option<String>,
        local: bool,
        string_type: bool,
    },
    Call(Call),
    Reference(Vec<String>, Option<usize>),
    PathImport {
        name: String,
        block: Option<(Place, Place)>,
    },
    HistoryName(String),
    Text(String),
    Opaque {
        name: String,
        words: BTreeSet<String>,
        constants: BTreeSet<String>,
        sink: bool,
        module: bool,
        item: bool,
        block: Option<(Place, Place)>,
    },
    Error(String),
}

#[derive(Default)]
struct Owner {
    candidate: Option<String>,
    words: BTreeMap<String, usize>,
}

struct File {
    path: String,
    found: Vec<(Site, Event)>,
    owners: Vec<Owner>,
    functions: Vec<Function>,
    modules: Vec<modules::Declaration>,
}

pub(super) fn read() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut paths = Vec::new();
    crate::oracle::guard_tests::sources(&root, &root, &mut paths);
    paths.retain(|(path, _)| !path.ends_with("/tests.rs") && !path.contains("/tests/"));
    paths.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    paths
}
