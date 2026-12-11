//! The rule scan keeps each recorded event's source location for diagnostics.

use super::modules;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, atomic::AtomicBool};

use proc_macro2::Span;

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    pub(super) line: usize,
    pub(super) column: usize,
}

impl From<Span> for Place {
    fn from(span: Span) -> Self {
        span.start().into()
    }
}

impl From<proc_macro2::LineColumn> for Place {
    fn from(pos: proc_macro2::LineColumn) -> Self {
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

pub(super) struct Site {
    pub(super) place: Place,
    pub(super) owner: usize,
    pub(super) inline: String,
    pub(super) impl_owner: Option<Vec<String>>,
}

pub(super) enum Value {
    Text(String),
    Constant(Box<ConstantRead>),
    Parameter(usize, usize),
    Unbound(String, Option<usize>),
    Branches(Arc<[Self]>),
    Binding(Arc<Bound>),
    Diverges,
    Unknown(&'static str),
}

pub(super) struct ConstantRead {
    pub(super) path: Vec<String>,
    pub(super) site: Site,
    pub(super) binding: Option<Arc<Bound>>,
}

pub(super) struct Bound {
    pub(super) value: Value,
    pub(super) changed: AtomicBool,
    pub(super) declaration: Option<(Place, Place)>,
}

pub(super) struct Function {
    pub(super) name: String,
    pub(super) site: Site,
    pub(super) visible: bool,
    pub(super) method: bool,
    pub(super) associated: bool,
    pub(super) arity: usize,
    pub(super) min_arity: usize,
    pub(super) local: bool,
    pub(super) block: Option<(Place, Place)>,
    pub(super) changed: bool,
    pub(super) returns: Vec<(Site, Value)>,
}

pub(super) struct Call {
    pub(super) path: Vec<String>,
    pub(super) args: Vec<Value>,
    pub(super) min_arity: usize,
    pub(super) generic: bool,
    pub(super) method: bool,
    pub(super) local: Option<usize>,
    pub(super) shadowed: bool,
}

pub(super) enum Event {
    Sink(Value),
    Const {
        name: String,
        value: Option<String>,
        local: bool,
        string_type: bool,
        conditional: bool,
    },
    Call(Call),
    Reference(Vec<String>, Option<usize>),
    PathImport {
        name: String,
        source: Option<Vec<String>>,
        block: Option<(Place, Place)>,
        type_only: bool,
        conditional: bool,
        quoted: Option<String>,
    },
    HistoryName(String),
    Text(String),
    Opaque {
        name: String,
        words: BTreeSet<String>,
        constants: BTreeSet<String>,
        qualifiers: BTreeSet<String>,
        sink: bool,
        module: bool,
        item: bool,
        definition: bool,
        block: Option<(Place, Place)>,
    },
    MacroInvocation {
        name: String,
        block: Option<(Place, Place)>,
    },
    TypeDeclaration(String),
    Error(String),
}

#[derive(Default)]
pub(super) struct Owner {
    pub(super) candidate: Option<String>,
    pub(super) words: BTreeMap<String, usize>,
}

pub(super) struct File {
    pub(super) path: String,
    pub(super) includes_root_body: bool,
    pub(super) found: Vec<(Site, Event)>,
    pub(super) owners: Vec<Owner>,
    pub(super) functions: Vec<Function>,
    pub(super) modules: Vec<modules::Declaration>,
}
