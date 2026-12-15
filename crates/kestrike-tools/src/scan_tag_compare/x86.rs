//! The x86-64 decoder applies one Intel-syntax instruction to a [`Machine`] and appends each
//! branch, select and address dependency it acts on.

use std::sync::LazyLock;

use regex::Regex;

use super::machine::{Act, Acts, Machine, item, op, ops_text, raised, refused, repeat, slice};
use super::{
    Class, Dependency, End, Location, Mask, NONE, X86_CALL_ARGS, X86_CLOBBERED, immediate, locate,
    masked, signed, union,
};
use crate::classes::compiled;
use crate::text::{Text, text};

pub(super) const CC: &str =
    "(o|no|b|nb|ae|nae|c|nc|e|z|ne|nz|be|nbe|a|na|s|ns|p|np|pe|po|l|nl|ge|nge|le|nle|g|ng)";
pub(super) static BRANCH: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\Aj{CC}\z")));
static SELECT: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A(?:set|cmov){CC}\z")));

const MOVES: [&str; 11] = [
    "mov", "movzx", "movsx", "movsxd", "movq", "movd", "movdqu", "movdqa", "movups", "movaps",
    "lddqu",
];
const BITWISE: [&str; 13] = [
    "xor", "or", "and", "not", "pxor", "por", "pand", "pandn", "xorps", "orps", "andps", "andnps",
    "pcmpeqb",
];
const SPREAD: [&str; 25] = [
    "add",
    "sub",
    "adc",
    "sbb",
    "neg",
    "inc",
    "dec",
    "imul",
    "shl",
    "shr",
    "sar",
    "rol",
    "ror",
    "bswap",
    "popcnt",
    "lzcnt",
    "tzcnt",
    "bsf",
    "bsr",
    "pmovmskb",
    "pshufb",
    "psrldq",
    "pslldq",
    "punpcklqdq",
    "punpckhqdq",
];
const FLAGS_ONLY: [&str; 3] = ["cmp", "test", "ptest"];
const OVERWRITE: [&str; 3] = ["popcnt", "lzcnt", "tzcnt"];
/// An operand combined with itself gives constant bytes: zero for each but `pcmpeqb`, which gives
/// all ones.
const ZERO_IDIOMS: [&str; 7] = ["xor", "sub", "pxor", "xorps", "pcmpeqb", "pandn", "andnps"];
/// `inc` and `dec` keep CF, a shift by `cl` keeps every flag at a zero count, a rotate writes CF
/// and OF alone, and `bt` writes CF alone.
const PART_FLAGS: [&str; 8] = ["inc", "dec", "shl", "shr", "sar", "rol", "ror", "bt"];
const KEEP_FLAGS: [&str; 17] = [
    "not",
    "bswap",
    "pxor",
    "por",
    "pand",
    "pandn",
    "xorps",
    "orps",
    "andps",
    "andnps",
    "pcmpeqb",
    "pmovmskb",
    "pshufb",
    "psrldq",
    "pslldq",
    "punpcklqdq",
    "punpckhqdq",
];
const NEUTRAL: [&str; 6] = ["nop", "endbr64", "int3", "ud2", "hlt", "ret"];
pub(super) const TRAPS: [&str; 3] = ["ud2", "int3", "hlt"];

fn stack_pointer(machine: &Machine) -> Result<Location, End> {
    machine
        .pointer
        .get("rsp")
        .copied()
        .ok_or_else(|| raised(Class::KeyError, "'rsp'"))
}

fn located(location: Option<Location>) -> Location {
    location.expect("a location moves to a location")
}

pub(super) fn x86(
    machine: &mut Machine,
    mnemonic: &str,
    ops: &[Text],
    acts: &mut Acts,
    callee: Option<&str>,
) -> Result<(), End> {
    if NEUTRAL.contains(&mnemonic) {
        return Ok(());
    }
    if matches!(mnemonic, "jmp" | "call") {
        let target = if callee.is_none() && immediate(op(ops, 0)?)?.is_none() {
            union(&machine.source(op(ops, 0)?, 8)?)
        } else {
            NONE
        };
        if target != NONE {
            acts.push((Act::Branch, target));
        }
        if mnemonic == "call" || callee.is_some() {
            machine.call(callee, &X86_CALL_ARGS, &X86_CLOBBERED, "rax")?;
        }
        return Ok(());
    }
    if mnemonic == "push" {
        let moved = located(locate(Some(stack_pointer(machine)?), -8)?);
        machine.pointer.insert("rsp".into(), moved);
        let values = machine.stored(op(ops, 0)?, 8)?;
        return machine.store(moved, &values);
    }
    if mnemonic == "pop" {
        let destination = op(ops, 0)?;
        let values = machine.load(stack_pointer(machine)?, 8, NONE)?;
        machine.write(destination, &values)?;
        let moved = located(locate(Some(stack_pointer(machine)?), 8)?);
        machine.pointer.insert("rsp".into(), moved);
        return Ok(());
    }
    if BRANCH.is_match(mnemonic) {
        acts.push((Act::Branch, machine.condition()?));
        return Ok(());
    }
    let empty = Text::new();
    let destination = ops.first().unwrap_or(&empty);
    let width = machine.width(destination, 8)?;
    if SELECT.is_match(mnemonic) {
        acts.push((Act::Select, machine.condition()?));
        let mut moved = Vec::new();
        if ops.len() > 1 {
            moved = machine.read(destination)?;
            moved.extend(machine.source(&ops[1], width)?);
        }
        let value = union(&[union(&moved), machine.flags]);
        return machine.write(destination, &repeat(value, width)?);
    }
    if mnemonic == "lea" {
        let (location, depends, _) = machine.address(op(ops, 1)?)?;
        acts.retain(|(act, _)| *act != Act::Address);
        machine.write(destination, &repeat(depends, width)?)?;
        if depends == NONE && width == 8 {
            let name = machine.reg(destination)?.expect("a written register");
            machine.pointer.insert(name, location);
        }
        return Ok(());
    }
    if MOVES.contains(&mnemonic) {
        return moved(machine, mnemonic, ops, destination, width);
    }
    let values = match mnemonic {
        "pshufd" => {
            let old = machine.source(op(ops, 1)?, 16)?;
            let order = signed(op(ops, 2)?, false)?;
            (0..16)
                .map(|k| item(&old, 4 * ((order >> (2 * (k / 4))) & 3) + k % 4))
                .collect::<Result<Vec<_>, _>>()?
        }
        "psrldq" | "pslldq" => {
            let old = machine.read(destination)?;
            let count = signed(op(ops, 1)?, false)?.min(16);
            if mnemonic == "psrldq" {
                let mut values = slice(&old, count, i128::MAX);
                values.extend(repeat(NONE, count)?);
                values
            } else {
                let mut values = repeat(NONE, count)?;
                values.extend(slice(&old, 0, 16i128.saturating_sub(count)));
                values
            }
        }
        "punpcklqdq" | "punpckhqdq" => {
            let (start, stop) = if mnemonic == "punpcklqdq" {
                (0, 8)
            } else {
                (8, 16)
            };
            let mut values = slice(&machine.read(destination)?, start, stop);
            values.extend(slice(&machine.source(op(ops, 1)?, 16)?, start, stop));
            values
        }
        "pmovmskb" => {
            let bits = machine.source(op(ops, 1)?, 16)?;
            let mut values = vec![union(&slice(&bits, 0, 8)), union(&slice(&bits, 8, 16))];
            values.extend(repeat(NONE, width - 2)?);
            values
        }
        _ => return arithmetic(machine, mnemonic, ops, destination, width),
    };
    machine.write(destination, &values)
}

fn moved(
    machine: &mut Machine,
    mnemonic: &str,
    ops: &[Text],
    destination: &Text,
    width: i128,
) -> Result<(), End> {
    let from = op(ops, 1)?;
    let extends = mnemonic.starts_with("movs");
    let mut size = if extends || mnemonic == "movzx" {
        machine.width(from, width)?
    } else {
        width.min(machine.width(from, width)?)
    };
    if mnemonic == "movq" {
        size = size.min(8);
    }
    if destination.as_bytes().contains(&b'[') {
        let (location, _, _) = machine.address(destination)?;
        let values = slice(&machine.stored(from, size)?, 0, size);
        return machine.store(location, &values);
    }
    let mut values = slice(&machine.source(from, size)?, 0, size);
    if extends {
        let last = item(&values, -1)?;
        values.extend(repeat(last, width - size)?);
    }
    let pointer = machine
        .reg(from)?
        .and_then(|name| machine.pointer.get(&name).copied());
    machine.write(destination, &values)?;
    if let Some(pointer) = pointer
        && width == 8
    {
        let name = machine.reg(destination)?.expect("a written register");
        machine.pointer.insert(name, pointer);
    }
    Ok(())
}

fn arithmetic(
    machine: &mut Machine,
    mnemonic: &str,
    ops: &[Text],
    destination: &Text,
    width: i128,
) -> Result<(), End> {
    if mnemonic == "imul" && ops.len() == 1 {
        return product(machine, &ops[0]);
    }
    if ZERO_IDIOMS.contains(&mnemonic) && ops.len() == 2 && ops[0] == ops[1] {
        machine.write(destination, &repeat(NONE, width)?)?;
        if matches!(mnemonic, "xor" | "sub") {
            (machine.flags, machine.mixed) = (NONE, false);
        }
        return Ok(());
    }
    let overwrite = OVERWRITE.contains(&mnemonic) || (mnemonic == "imul" && ops.len() == 3);
    let mut left = if overwrite {
        repeat(NONE, width)?
    } else {
        machine.source(destination, width)?
    };
    let right = if ops.len() > 1 {
        machine.source(&ops[1], width)?
    } else {
        repeat(NONE, width)?
    };
    if matches!(mnemonic, "and" | "or" | "test")
        && ops.len() == 2
        && let Some(constant) = immediate(&ops[1])?
    {
        let fixed = if mnemonic == "or" { 0xff } else { 0 };
        left = masked(&left, Mask::Immediate(constant), fixed);
    }
    let both = |left: &[Dependency]| union(&[union(left), union(&right)]);
    if FLAGS_ONLY.contains(&mnemonic) {
        let same = mnemonic == "cmp" && op(ops, 0)? == op(ops, 1)?;
        (machine.flags, machine.mixed) = (if same { NONE } else { both(&left) }, false);
        return Ok(());
    }
    if mnemonic == "bswap" {
        left.reverse();
        return machine.write(destination, &left);
    }
    if mnemonic == "bt" {
        let tested = match immediate(op(ops, 1)?)? {
            Some(bit) => item(&left, bit.rem_euclid(8 * width) / 8)?,
            None => both(&left),
        };
        machine.mixed = machine.mixed || machine.flags != tested;
        machine.flags = tested;
        return Ok(());
    }
    let values: Vec<Dependency> = if BITWISE.contains(&mnemonic) {
        (0..width)
            .map(|k| Ok(union(&[item(&left, k)?, item(&right, k)?])))
            .collect::<Result<_, End>>()?
    } else if SPREAD.contains(&mnemonic) {
        let carry = if matches!(mnemonic, "adc" | "sbb") {
            machine.condition()?
        } else {
            NONE
        };
        let mut values = repeat(union(&[both(&left), carry]), width)?;
        if OVERWRITE.contains(&mnemonic) {
            values.truncate(1);
            values.extend(repeat(NONE, width - 1)?);
        }
        values
    } else {
        return Err(refused(text!(
            "an unmodeled instruction ",
            mnemonic,
            " ",
            ops_text(ops)
        )));
    };
    let pointer = machine
        .reg(destination)?
        .and_then(|name| machine.pointer.get(&name).copied());
    let combined = union(&values);
    if PART_FLAGS.contains(&mnemonic) {
        machine.mixed = machine.mixed || machine.flags != combined;
        machine.flags = combined;
    } else if !KEEP_FLAGS.contains(&mnemonic) {
        (machine.flags, machine.mixed) = (combined, false);
    }
    if destination.as_bytes().contains(&b'[') {
        let (location, _, _) = machine.address(destination)?;
        machine.store(location, &values)?;
    } else {
        machine.write(destination, &values)?;
    }
    if let Some(pointer) = pointer
        && matches!(mnemonic, "add" | "sub")
        && immediate(op(ops, 1)?)?.is_some()
        && width == 8
    {
        let moved = locate(Some(pointer), signed(&ops[1], mnemonic == "sub")?)?;
        let name = machine.reg(destination)?.expect("a written register");
        machine.pointer.insert(name, located(moved));
    }
    Ok(())
}

/// One-operand `imul` writes the product to `ax` for a 1-byte factor, and to `dx:ax`, `edx:eax`
/// or `rdx:rax` for a 2-, 4- or 8-byte factor; a factor of another width raises `KeyError`.
fn product(machine: &mut Machine, factor: &Text) -> Result<(), End> {
    let size = machine.width(factor, 8)?;
    let mut read = slice(&machine.read_name("rax")?, 0, size);
    read.extend(machine.source(factor, size)?);
    let product = union(&read);
    let size_key = || raised(Class::KeyError, size.to_string());
    let low = match size {
        1 | 2 => "ax",
        4 => "eax",
        8 => "rax",
        _ => return Err(size_key()),
    };
    machine.write_name(low, &repeat(product, size.max(2))?)?;
    if size > 1 {
        let high = match size {
            2 => "dx",
            4 => "edx",
            _ => "rdx",
        };
        machine.write_name(high, &repeat(product, size)?)?;
    }
    (machine.flags, machine.mixed) = (product, false);
    Ok(())
}
