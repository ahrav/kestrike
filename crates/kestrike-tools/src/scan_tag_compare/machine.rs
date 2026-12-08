//! An extent walk's machine maps each register byte, stack byte and the flags to the input bytes
//! they depend on, and each register that holds an address to its location.
//!
//! The list helpers follow the interpreter's list rules: a slice clamps to the list, a negative
//! index counts from the list's end, and an out-of-bounds index raises `IndexError`. When `count`
//! exceeds [`LONGEST`], `repeat` returns `Err(End::range())`.

use std::collections::BTreeMap;
use std::rc::Rc;

use super::{
    A64_ARGS, A64_HALF_KEPT, Class, Dependency, End, Location, NONE, TAG_LEN, X86_ARGS, immediate,
    lane, locate, register, signed, union,
};
use crate::classes::compiled;
use crate::text::{Text, text};
use regex::Regex;
use std::sync::LazyLock;

pub(super) const LONGEST: i128 = 1 << 16;

pub(super) fn refused(sentence: impl Into<Text>) -> End {
    End::Refused(sentence.into())
}

pub(super) fn raised(class: Class, statement: impl Into<String>) -> End {
    End::Raised {
        class,
        statement: statement.into(),
    }
}

pub(super) fn out_of_range() -> End {
    raised(Class::IndexError, "list index out of range")
}

pub(super) fn not_found() -> End {
    raised(Class::ValueError, "substring not found")
}

pub(super) fn sum(left: i128, right: i128) -> Result<i128, End> {
    left.checked_add(right).ok_or_else(End::range)
}

/// Negative bounds count from `len`. Both endpoints clamp to `0..=len`; a stop before the start
/// yields an empty range at the start.
pub(super) fn bounds(len: usize, start: i128, stop: i128) -> (usize, usize) {
    let whole = len as i128;
    let clamp = |at: i128| {
        let at = if at < 0 {
            (at + whole).max(0)
        } else {
            at.min(whole)
        };
        at as usize
    };
    let (first, last) = (clamp(start), clamp(stop));
    (first, last.max(first))
}

pub(super) fn slice(list: &[Dependency], start: i128, stop: i128) -> Vec<Dependency> {
    let (first, last) = bounds(list.len(), start, stop);
    list[first..last].to_vec()
}

pub(super) fn item<T: Copy>(list: &[T], at: i128) -> Result<T, End> {
    let at = if at < 0 { at + list.len() as i128 } else { at };
    usize::try_from(at)
        .ok()
        .and_then(|at| list.get(at))
        .copied()
        .ok_or_else(out_of_range)
}

pub(super) fn repeat(value: Dependency, count: i128) -> Result<Vec<Dependency>, End> {
    if count > LONGEST {
        return Err(End::range());
    }
    if count < i128::from(i64::MIN) {
        return Err(raised(
            Class::OverflowError,
            "cannot fit 'int' into an index-sized integer",
        ));
    }
    Ok(vec![value; usize::try_from(count).unwrap_or(0)])
}

pub(super) fn padded(values: &[Dependency], width: i128) -> Vec<Dependency> {
    let mut out = values.to_vec();
    out.extend([NONE; TAG_LEN]);
    let (_, last) = bounds(out.len(), 0, width);
    out.truncate(last);
    out
}

pub(super) fn utf8(text: &Text) -> Result<&str, End> {
    text.to_str()
        .ok_or_else(|| refused("a disassembly that holds a lone surrogate"))
}

static SIZE_WORDS: [(&str, i128); 5] = [
    ("xmmword", 16),
    ("qword", 8),
    ("dword", 4),
    ("word", 2),
    ("byte", 1),
];
static TERM: LazyLock<Regex> = LazyLock::new(|| compiled(r"([+-]?)[\s\x1c-\x1f]*([^+-]+)"));

/// The machine of one path; [`Machine::fork`] gives the next path a copy whose registers, stack
/// and locations change apart from this one's.
#[derive(Clone)]
pub(super) struct Machine {
    pub(super) arch: &'static str,
    pub(super) regs: BTreeMap<String, Vec<Dependency>>,
    pub(super) flags: Dependency,
    pub(super) mixed: bool,
    pub(super) stack: BTreeMap<i128, Dependency>,
    pub(super) pointer: BTreeMap<String, Location>,
    callees: Rc<[(Text, usize)]>,
}

/// The location a memory operand names, the input bytes its address depends on, and a pre-indexed
/// writeback as the base register and its new location.
pub(super) type Address = (Location, Dependency, Option<(String, Location)>);

impl Machine {
    /// `callees` holds each declared callee with its argument count, in the declaration's order.
    pub(super) fn new(arch: &'static str, callees: Rc<[(Text, usize)]>) -> Self {
        let mut pointer = BTreeMap::new();
        let (args, sp) = if arch == "x86-64" {
            (X86_ARGS, "rsp")
        } else {
            (A64_ARGS, "sp")
        };
        for (input, name) in args.into_iter().enumerate() {
            pointer.insert(name.to_owned(), Location::Argument { input, offset: 0 });
        }
        pointer.insert(sp.to_owned(), Location::Stack(0));
        Self {
            arch,
            regs: BTreeMap::new(),
            flags: NONE,
            mixed: false,
            stack: BTreeMap::new(),
            pointer,
            callees,
        }
    }

    pub(super) fn fork(&self) -> Self {
        self.clone()
    }

    pub(super) fn condition(&self) -> Result<Dependency, End> {
        if self.mixed {
            return Err(refused(
                "a condition on flags an instruction updated in part",
            ));
        }
        Ok(self.flags)
    }

    pub(super) fn reg(&self, operand: &Text) -> Result<Option<String>, End> {
        Ok(register(self.arch, operand)?.map(|(name, _)| name))
    }

    pub(super) fn tracked(&self, operand: &Text) -> Result<bool, End> {
        Ok(self
            .reg(operand)?
            .is_some_and(|name| self.pointer.contains_key(&name)))
    }

    fn held(&self, name: &str) -> Vec<Dependency> {
        self.regs
            .get(name)
            .filter(|values| !values.is_empty())
            .cloned()
            .unwrap_or_else(|| vec![NONE; TAG_LEN])
    }

    pub(super) fn read(&self, operand: &Text) -> Result<Vec<Dependency>, End> {
        match register(self.arch, operand)? {
            None => repeat(NONE, 8),
            Some((name, width)) if name == "zero" => repeat(NONE, width),
            Some((name, width)) => {
                let values = self.held(&name);
                Ok(match lane(operand)? {
                    Some((start, size)) => slice(&values, start, sum(start, size)?),
                    None => slice(&values, 0, width),
                })
            }
        }
    }

    pub(super) fn read_name(&self, name: &str) -> Result<Vec<Dependency>, End> {
        self.read(&Text::from(name))
    }

    pub(super) fn write(&mut self, operand: &Text, values: &[Dependency]) -> Result<(), End> {
        let Some((name, width)) = register(self.arch, operand)? else {
            return Err(refused(format!(
                "an unmodeled destination {}",
                super::immediate::quoted_operand(operand)
            )));
        };
        if name == "zero" {
            return Ok(());
        }
        let old = self.held(&name);
        let new = match lane(operand)? {
            Some((start, size)) => {
                let mut out = slice(&old, 0, start);
                out.extend(padded(values, size));
                out.extend(slice(&old, sum(start, size)?, i128::MAX));
                out
            }
            None => {
                let mut out = padded(values, width);
                if self.arch == "x86-64" && width < 4 {
                    out.extend(slice(&old, width, i128::MAX));
                } else {
                    out.extend(repeat(NONE, 16 - width)?);
                }
                out
            }
        };
        if new.len() as i128 > LONGEST {
            return Err(End::range());
        }
        self.regs.insert(name.clone(), new);
        self.pointer.remove(&name);
        Ok(())
    }

    pub(super) fn write_name(&mut self, name: &str, values: &[Dependency]) -> Result<(), End> {
        self.write(&Text::from(name), values)
    }

    /// A nonempty dependency gives [`Location::Selected`] with no writeback. Otherwise a missing
    /// base location, or an index beside a location other than [`Location::Const`], returns the
    /// untracked-address refusal.
    pub(super) fn address(&self, operand: &Text) -> Result<Address, End> {
        let bytes = operand.as_bytes();
        let open = bytes
            .iter()
            .position(|&b| b == b'[')
            .ok_or_else(not_found)?;
        let close = bytes
            .iter()
            .rposition(|&b| b == b']')
            .ok_or_else(not_found)?;
        let inner = &utf8(operand)?[open + 1..close.max(open + 1)];
        let (mut disp, mut depends, mut index) = (0i128, NONE, false);
        let (pointer, writeback) = if self.arch == "x86-64" {
            let mut base: Option<String> = None;
            let inner = inner.replace(' ', "");
            for found in TERM.captures_iter(&inner) {
                let term = Text::from(&found[2]);
                if immediate(&term)?.is_some() {
                    disp = sum(disp, signed(&term, &found[1] == "-")?)?;
                } else if &found[2] == "rip" {
                    base = Some("rip".into());
                } else if !found[2].contains('*') && base.is_none() && self.tracked(&term)? {
                    base = self.reg(&term)?;
                } else {
                    let mut named = Vec::new();
                    for part in found[2].split('*') {
                        if register(self.arch, &Text::from(part))?.is_some() {
                            named.push(part);
                        }
                    }
                    if named.len() != 1 {
                        return Err(refused(format!(
                            "an address term {} the model does not read",
                            super::immediate::quoted_operand(&term)
                        )));
                    }
                    depends = union(&[depends, union(&self.read_name(named[0])?)]);
                    index = true;
                }
            }
            let pointer = match base.as_deref() {
                Some("rip") => Some(Location::Const),
                other => other.and_then(|name| self.pointer.get(name).copied()),
            };
            (pointer, None)
        } else {
            let parts: Vec<Text> = inner
                .split(',')
                .map(|part| Text::from(part).strip())
                .collect();
            let base = self.reg(&parts[0])?;
            for part in &parts[1..] {
                if let Some(value) = immediate(part)? {
                    disp = value;
                } else {
                    let words = part.split();
                    let first = words.first().ok_or_else(out_of_range)?;
                    if self.reg(first)?.is_some() {
                        depends = union(&[depends, union(&self.read(first)?)]);
                        index = true;
                    }
                }
            }
            let pointer = base
                .as_ref()
                .and_then(|name| self.pointer.get(name).copied());
            if pointer.is_none() {
                depends = union(&[depends, union(&self.read(&parts[0])?)]);
            }
            let writeback = match (&base, pointer) {
                (Some(name), Some(_)) if bytes.ends_with(b"!") => {
                    locate(pointer, disp)?.map(|moved| (name.clone(), moved))
                }
                _ => None,
            };
            (pointer, writeback)
        };
        if depends != NONE {
            return Ok((Location::Selected, depends, None));
        }
        match pointer {
            Some(location) if !index || location == Location::Const => Ok((
                locate(Some(location), disp)?.expect("a location moves to a location"),
                depends,
                writeback,
            )),
            _ => Err(refused(format!(
                "a memory access {} at an address the model does not track",
                super::immediate::quoted_operand(operand)
            ))),
        }
    }

    pub(super) fn load(
        &self,
        location: Location,
        width: i128,
        depends: Dependency,
    ) -> Result<Vec<Dependency>, End> {
        let count = repeat(NONE, width)?.len() as i128;
        match location {
            Location::Const => repeat(NONE, width),
            Location::Selected => repeat(depends, width),
            Location::Argument { input, offset } => (0..count)
                .map(|k| {
                    let at = sum(offset, k)?;
                    Ok(usize::try_from(at)
                        .ok()
                        .and_then(|at| Dependency::byte(input, at))
                        .unwrap_or(NONE))
                })
                .collect(),
            Location::Stack(offset) => (0..count)
                .map(|k| Ok(self.stack.get(&sum(offset, k)?).copied().unwrap_or(NONE)))
                .collect(),
        }
    }

    pub(super) fn store(&mut self, location: Location, values: &[Dependency]) -> Result<(), End> {
        match location {
            Location::Stack(offset) => {
                for (k, value) in values.iter().enumerate() {
                    self.stack.insert(sum(offset, k as i128)?, *value);
                }
                Ok(())
            }
            Location::Argument { .. } => Err(refused(
                "a store through an argument pointer, which the model does not follow",
            )),
            Location::Const if union(values) != NONE => {
                Err(refused("a store of input bytes outside the stack"))
            }
            Location::Const | Location::Selected => Ok(()),
        }
    }

    pub(super) fn source(&self, operand: &Text, width: i128) -> Result<Vec<Dependency>, End> {
        if operand.as_bytes().contains(&b'[') {
            let (location, depends, _) = self.address(operand)?;
            return self.load(location, width, depends);
        }
        if register(self.arch, operand)?.is_none() {
            if immediate(operand)?.is_none() {
                return Err(refused(format!(
                    "an unmodeled operand {}",
                    super::immediate::quoted_operand(operand)
                )));
            }
            return repeat(NONE, width);
        }
        self.read(operand)
    }

    pub(super) fn stored(&self, operand: &Text, width: i128) -> Result<Vec<Dependency>, End> {
        if self.tracked(operand)? {
            return Err(refused(text!(
                "a store of ",
                operand,
                ", a tracked pointer the model does not follow through memory"
            )));
        }
        self.source(operand, width)
    }

    pub(super) fn width(&self, operand: &Text, default: i128) -> Result<i128, End> {
        if let Some((_, width)) = register(self.arch, operand)? {
            return Ok(width);
        }
        Ok(SIZE_WORDS
            .iter()
            .find(|(word, _)| operand.as_bytes().starts_with(word.as_bytes()))
            .map_or(default, |(_, size)| *size))
    }

    pub(super) fn call(
        &mut self,
        callee: Option<&str>,
        arguments: &[&str],
        clobbered: &[&str],
        result: &str,
    ) -> Result<(), End> {
        let called = Text::from(callee.unwrap_or(""));
        let found = self.callees.iter().find(|(known, _)| {
            (callee.is_some() && called == *known) || called.starts_with(&text!(known, "::<"))
        });
        let Some((_, count)) = found else {
            return Err(refused(text!(
                "a call to ",
                callee.unwrap_or("an indirect target"),
                ", whose argument count the declaration does not name"
            )));
        };
        let taken = &arguments[..(*count).min(arguments.len())];
        if taken.iter().any(|name| self.pointer.contains_key(*name)) {
            return Err(refused(text!(
                "a call to ",
                callee.unwrap_or("None"),
                " through a pointer the model does not follow into the callee"
            )));
        }
        let mut depends = NONE;
        for name in taken {
            depends = union(&[depends, union(&self.read_name(name)?)]);
        }
        for name in clobbered {
            self.regs.remove(*name);
            self.pointer.remove(*name);
        }
        if self.arch == "aarch64" {
            for name in A64_HALF_KEPT {
                if let Some(values) = self.regs.get_mut(name) {
                    values.truncate(8);
                    values.extend([NONE; 8]);
                }
            }
        }
        let mut values = vec![depends; 8];
        values.extend([NONE; 8]);
        self.regs.insert(result.to_owned(), values);
        self.flags = NONE;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Address,
    Branch,
    Select,
}

pub(super) type Acts = Vec<(Act, Dependency)>;

pub(super) fn ops_text(ops: &[Text]) -> Text {
    Text::join(", ", ops)
}

pub(super) fn op(ops: &[Text], at: i128) -> Result<&Text, End> {
    let at = if at < 0 { at + ops.len() as i128 } else { at };
    usize::try_from(at)
        .ok()
        .and_then(|at| ops.get(at))
        .ok_or_else(out_of_range)
}
