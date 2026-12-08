//! The walk judges one site's disassembly: it decodes each instruction, follows every path through
//! the extent's forward branches with its own machine, and notes for each instruction the input
//! bytes its data and its acts depend on, and each role an act gives it.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use super::a64::{self, a64};
use super::machine::{Act, Machine, refused, utf8};
use super::x86::{self, x86};
use super::{
    A64_CALL_ARGS, A64_CLOBBERED, Dependency, End, FULL, NONE, X86_CALL_ARGS, X86_CLOBBERED,
    describe, immediate, memory, register, split_operands, union,
};
use crate::classes::compiled;
use crate::json::{Integer, Object, Value};
use crate::scan_barriers::hex;
use crate::text::Text;

/// A walk ends with a refusal once more than `PATHS` paths have ended.
pub const PATHS: usize = 4096;

static LINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\A[\s\x1c-\x1f]*([0-9a-f]+):[\s\x1c-\x1f]+([a-z][a-z0-9.]*)[\s\x1c-\x1f]*(.*?)[\s\x1c-\x1f]*\z",
    )
});
static ADDRESSED: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A[\s\x1c-\x1f]*[0-9a-f]+:[\s\x1c-\x1f]"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\s\x1c-\x1f]<(.+)>[\s\x1c-\x1f]*\z"));
static OFFSET: LazyLock<Regex> = LazyLock::new(|| compiled(r"\+0x[0-9a-f]+\z"));
static A64_COMMENT: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\s\x1c-\x1f]*//.*\z"));
static X86_COMMENT: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\s\x1c-\x1f]*#.*\z"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Move {
    Conditional,
    Jump,
    Return,
}

struct Instruction {
    address: i128,
    mnemonic: String,
    text: Text,
    operands: Vec<Text>,
    callee: Option<String>,
    target: Option<i128>,
}

/// A trap ends its path as a return does.
fn transfer(arch: &str, mnemonic: &str) -> Option<Move> {
    if arch == "x86-64" {
        if x86::BRANCH.is_match(mnemonic) {
            return Some(Move::Conditional);
        }
        return match mnemonic {
            "jmp" => Some(Move::Jump),
            "ret" => Some(Move::Return),
            _ if x86::TRAPS.contains(&mnemonic) => Some(Move::Return),
            _ => None,
        };
    }
    if a64::ALWAYS.contains(&mnemonic) {
        return Some(Move::Jump);
    }
    if mnemonic.starts_with("b.") || matches!(mnemonic, "cbz" | "cbnz" | "tbz" | "tbnz") {
        return Some(Move::Conditional);
    }
    match mnemonic {
        "b" | "br" => Some(Move::Jump),
        "ret" => Some(Move::Return),
        _ if a64::TRAPS.contains(&mnemonic) => Some(Move::Return),
        _ => None,
    }
}

fn parse(arch: &str, text: &Text) -> Result<Vec<Instruction>, End> {
    let mut program = Vec::new();
    for line in text.splitlines() {
        let line = utf8(&line)?;
        let Some(found) = LINE.captures(line) else {
            if ADDRESSED.is_match(line) || utf8(&Text::from(line).strip())? == "..." {
                return Err(refused(format!(
                    "an undecoded instruction {}",
                    super::immediate::quoted_operand(&Text::from(line).strip())
                )));
            }
            continue;
        };
        let (digits, mnemonic, rest) = (&found[1], &found[2], &found[3]);
        let named = NAMED.captures(rest);
        let callee = named
            .as_ref()
            .map(|named| named[1].to_owned())
            .filter(|name| !OFFSET.is_match(name));
        let unnamed = NAMED.replace_all(rest, "");
        let comment = if arch == "aarch64" {
            &A64_COMMENT
        } else {
            &X86_COMMENT
        };
        let rest = comment.replace_all(&unnamed, "").into_owned();
        let operands = split_operands(&Text::from(rest.as_str()));
        let target = match (&named, operands.last()) {
            (Some(_), Some(last)) => immediate(last)?,
            _ => None,
        };
        let moves = matches!(
            transfer(arch, mnemonic),
            Some(Move::Conditional | Move::Jump)
        ) || matches!(mnemonic, "bl" | "call");
        if moves
            && named.is_none()
            && let Some(last) = operands.last()
            && immediate(last)?.is_some()
        {
            return Err(refused(format!(
                "a transfer at 0x{digits} to {last}, which names no symbol"
            )));
        }
        let address = u128::from_str_radix(digits, 16)
            .ok()
            .and_then(|address| i128::try_from(address).ok())
            .ok_or_else(End::range)?;
        program.push(Instruction {
            address,
            mnemonic: mnemonic.to_owned(),
            text: Text::from(format!("{mnemonic} {rest}")).strip(),
            operands,
            callee,
            target,
        });
    }
    Ok(program)
}

/// The input bytes an instruction's first register operand, or the flags a compare sets, depend
/// on over every path, the bytes its acts depend on, and the roles those acts give it.
struct Note {
    data: Dependency,
    depends: Dependency,
    roles: BTreeSet<String>,
}

fn string(text: impl Into<Text>) -> Value {
    Value::String(text.into())
}

pub(super) fn judge_extent(
    arch: &'static str,
    text: &Text,
    callees: &Rc<[(Text, usize)]>,
) -> Result<Object, End> {
    if text.to_str().is_none() {
        return Err(refused("a disassembly that holds a lone surrogate"));
    }
    let program = parse(arch, text)?;
    if program.is_empty() {
        return Err(refused("the extent holds no instruction"));
    }
    let at: BTreeMap<i128, usize> = program
        .iter()
        .enumerate()
        .map(|(index, instruction)| (instruction.address, index))
        .collect();
    let mut notes: Vec<Note> = program
        .iter()
        .map(|_| Note {
            data: NONE,
            depends: NONE,
            roles: BTreeSet::new(),
        })
        .collect();
    let (mut calls, mut decisions) = (BTreeSet::new(), BTreeSet::new());
    let (mut undecided, mut paths) = (0usize, 0usize);
    let mut pending = vec![(Machine::new(arch, Rc::clone(callees)), 0usize, 0usize)];
    while let Some((mut machine, start, mut decided)) = pending.pop() {
        let mut index = Some(start);
        while let Some(now) = index {
            let instruction = program
                .get(now)
                .ok_or_else(|| refused("a path runs past the end of the extent"))?;
            let address = instruction.address;
            let moves = transfer(arch, &instruction.mnemonic);
            let transfers = matches!(moves, Some(Move::Conditional | Move::Jump));
            let inside = transfers && instruction.callee.is_none() && instruction.target.is_some();
            if transfers && instruction.target.is_none() {
                return Err(refused(format!(
                    "an indirect transfer at {}, whose target the walk does not follow",
                    hex(address)
                )));
            }
            let target = instruction.target.unwrap_or_default();
            if inside && !at.contains_key(&target) {
                return Err(refused(format!(
                    "a branch at {} to {}, which no instruction of the extent starts",
                    hex(address),
                    hex(target)
                )));
            }
            if inside && target <= address {
                return Err(refused(format!(
                    "a backward branch at {}, a loop the walk does not model",
                    hex(address)
                )));
            }
            if inside && at[&target] <= now {
                return Err(refused(format!(
                    "a branch at {} to {}, which an earlier row of the listing starts",
                    hex(address),
                    hex(target)
                )));
            }
            if let Some(callee) = &instruction.callee
                && (matches!(instruction.mnemonic.as_str(), "bl" | "call") || moves.is_some())
            {
                calls.insert(callee.clone());
            }
            let mut acts = Vec::new();
            for operand in &instruction.operands {
                if memory(arch, operand) && instruction.mnemonic != "nop" {
                    let (_, depends, _) = machine.address(operand)?;
                    if depends != NONE {
                        acts.push((Act::Address, depends));
                    }
                }
            }
            let tail = if moves == Some(Move::Conditional) {
                instruction.callee.as_deref()
            } else {
                None
            };
            let given = if inside || tail.is_some() {
                None
            } else {
                instruction.callee.as_deref()
            };
            let (mnemonic, operands) = (instruction.mnemonic.as_str(), &instruction.operands);
            if arch == "x86-64" {
                x86(&mut machine, mnemonic, operands, &mut acts, given)?;
            } else {
                a64(&mut machine, mnemonic, operands, &mut acts, given)?;
            }
            let note = &mut notes[now];
            if let Some(first) = operands.first()
                && register(arch, first)?.is_some()
            {
                note.data = union(&[note.data, union(&machine.read(first)?)]);
            } else if matches!(mnemonic, "cmp" | "cmn" | "tst" | "test" | "ptest") {
                note.data = union(&[note.data, machine.flags]);
            }
            for (act, depends) in acts {
                if depends == NONE {
                    continue;
                }
                note.depends = union(&[note.depends, depends]);
                let role = if depends != FULL {
                    let acted = match act {
                        Act::Branch => "a branch",
                        Act::Select => "a conditional select",
                        Act::Address => "a memory address",
                    };
                    format!("falsifier: {acted} on a partial comparison")
                } else if act == Act::Branch {
                    decided += 1;
                    decisions.insert(now);
                    if decided == 1 {
                        "decision".to_owned()
                    } else {
                        "falsifier: a second decision branch".to_owned()
                    }
                } else if act == Act::Select {
                    "decision value".to_owned()
                } else {
                    "falsifier: a memory address selected by the comparison".to_owned()
                };
                note.roles.insert(role);
            }
            index = match moves {
                Some(Move::Conditional) => {
                    if inside {
                        pending.push((machine.fork(), at[&target], decided));
                    } else if let Some(tail) = tail {
                        let mut taken = machine.fork();
                        if arch == "x86-64" {
                            taken.call(Some(tail), &X86_CALL_ARGS, &X86_CLOBBERED, "rax")?;
                        } else {
                            taken.call(Some(tail), &A64_CALL_ARGS, &A64_CLOBBERED, "x0")?;
                        }
                        paths += 1;
                        undecided += usize::from(decided == 0);
                    }
                    Some(now + 1)
                }
                Some(Move::Jump) => inside.then(|| at[&target]),
                Some(Move::Return) => None,
                None => Some(now + 1),
            };
        }
        paths += 1;
        undecided += usize::from(decided == 0);
        if paths > PATHS {
            return Err(refused(format!(
                "more than {PATHS} paths through the extent"
            )));
        }
    }
    Ok(judged(
        &program, &notes, calls, &decisions, paths, undecided,
    ))
}

fn judged(
    program: &[Instruction],
    notes: &[Note],
    calls: BTreeSet<String>,
    decisions: &BTreeSet<usize>,
    paths: usize,
    undecided: usize,
) -> Object {
    let mut extent = Vec::new();
    let mut roles = Vec::new();
    for (instruction, note) in program.iter().zip(notes) {
        let mut entry = Object::new();
        entry.insert("address", string(hex(instruction.address)));
        entry.insert("instruction", Value::String(instruction.text.clone()));
        if note.data != NONE {
            entry.insert("data", string(describe(note.data)));
        }
        if note.depends != NONE {
            entry.insert("depends", string(describe(note.depends)));
        }
        let role = (!note.roles.is_empty())
            .then(|| note.roles.iter().cloned().collect::<Vec<_>>().join("; "));
        if let Some(role) = &role {
            entry.insert("role", string(role.as_str()));
        }
        roles.push(role);
        extent.push(entry);
    }
    let falsifiers: Vec<usize> = (0..extent.len())
        .filter(|&at| {
            roles[at]
                .as_ref()
                .is_some_and(|role| role.contains("falsifier"))
        })
        .collect();
    let (verdict, reason) = if let Some(&first) = falsifiers.first() {
        let reason = format!(
            "{} falsifiers, first {} at {} ({})",
            falsifiers.len(),
            program[first].text,
            hex(program[first].address),
            roles[first].as_deref().unwrap_or_default()
        );
        ("flagged", string(reason))
    } else if undecided > 0 {
        let reason = format!(
            "{undecided} of {paths} paths reach no conditional branch on every byte of both inputs"
        );
        ("flagged", string(reason))
    } else {
        ("pass", Value::Null)
    };
    let named: BTreeSet<&str> = falsifiers
        .iter()
        .filter_map(|&at| roles[at].as_deref())
        .flat_map(|role| role.split("; "))
        .filter(|role| role.starts_with("falsifier"))
        .collect();
    let decision = decisions
        .iter()
        .map(|&at| string(hex(program[at].address)))
        .collect();
    let mut judged = Object::new();
    judged.insert("verdict", string(verdict));
    judged.insert("reason", reason);
    judged.insert(
        "extent",
        Value::Array(extent.into_iter().map(Value::Object).collect()),
    );
    judged.insert(
        "calls",
        Value::Array(calls.into_iter().map(string).collect()),
    );
    judged.insert("paths", Value::Integer(Integer::from(paths)));
    judged.insert("decision", Value::Array(decision));
    judged.insert(
        "falsifiers",
        Value::Array(named.into_iter().map(string).collect()),
    );
    judged
}
