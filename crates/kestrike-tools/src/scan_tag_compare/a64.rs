//! The AArch64 decoder applies one instruction to a [`Machine`] and appends each branch, select and
//! address dependency it acts on.

use std::sync::LazyLock;

use regex::Regex;

use super::machine::{
    Act, Acts, LONGEST, Machine, item, op, ops_text, padded, raised, refused, repeat, slice, sum,
    utf8,
};
use super::{
    A64_CALL_ARGS, A64_CLOBBERED, Class, Dependency, End, Mask, NONE, element, immediate, locate,
    masked, memory, register, signed, union,
};
use crate::classes::compiled;
use crate::text::{Text, text};

const BITWISE: [&str; 10] = [
    "and", "orr", "eor", "bic", "orn", "eon", "ands", "bics", "mvn", "cmeq",
];
const SPREAD: [&str; 49] = [
    "add", "sub", "adds", "subs", "neg", "negs", "adc", "adcs", "sbc", "sbcs", "ngc", "ngcs",
    "mul", "madd", "msub", "umulh", "smulh", "lsl", "lsr", "asr", "ror", "ubfx", "sbfx", "ubfiz",
    "sbfiz", "bfi", "bfxil", "extr", "uxtb", "uxth", "sxtb", "sxth", "sxtw", "rev", "rev16",
    "rev32", "rbit", "clz", "cls", "cnt", "addv", "umaxv", "uminv", "uaddlv", "fmov", "dup", "ins",
    "umov", "ext",
];
const CARRY: [&str; 6] = ["adc", "adcs", "sbc", "sbcs", "ngc", "ngcs"];
/// An operand combined with itself gives constant bytes: zero for `eor`, `sub`, `subs`, `bic` and
/// `bics`, all ones for `cmeq`, `eon` and `orn`.
const ZERO_IDIOMS: [&str; 8] = ["eor", "sub", "subs", "bic", "bics", "cmeq", "eon", "orn"];
const FLAGS: [&str; 8] = [
    "adds", "subs", "negs", "adcs", "sbcs", "ngcs", "ands", "bics",
];
const SELECTS: [&str; 10] = [
    "csel", "csinc", "csinv", "csneg", "cset", "csetm", "cinc", "cinv", "cneg", "fcsel",
];
/// The `al` and `nv` conditions hold on every flag state, so these branches always jump.
pub(super) const ALWAYS: [&str; 2] = ["b.al", "b.nv"];
const NEUTRAL: [&str; 13] = [
    "nop", "hint", "bti", "paciasp", "autiasp", "pacibsp", "autibsp", "prfm", "dmb", "dsb", "isb",
    "udf", "brk",
];
pub(super) const TRAPS: [&str; 2] = ["udf", "brk"];
const SHIFTS: [&str; 6] = ["lsl", "lsr", "asr", "ror", "uxt", "sxt"];

static FORM: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A(?:(ld|st)(?:a|l)?x?(r|ur|p|np)(s?)([bhw]?))\z"));
static EXCLUSIVE_STORE: LazyLock<Regex> = LazyLock::new(|| compiled(r"\Ast[al]?x[rp][bhw]?\z"));

fn lowered(operand: &Text) -> Result<String, End> {
    Ok(utf8(&operand.strip())?.to_lowercase())
}

fn always(ops: &[Text]) -> Result<bool, End> {
    Ok(matches!(lowered(op(ops, -1)?)?.as_str(), "al" | "nv"))
}

fn joined(rows: &[Vec<Dependency>]) -> Dependency {
    union(&rows.iter().map(|row| union(row)).collect::<Vec<_>>())
}

fn last_word(operand: &Text) -> Result<Text, End> {
    operand
        .split()
        .pop()
        .ok_or_else(super::machine::out_of_range)
}

fn none_subscript() -> End {
    raised(Class::TypeError, "'NoneType' object is not subscriptable")
}

fn kind(machine: &Machine, destination: &Text) -> Result<char, End> {
    machine
        .reg(destination)?
        .and_then(|name| name.chars().next())
        .ok_or_else(none_subscript)
}

fn tiled(row: &[Dependency], count: i128) -> Result<Vec<Dependency>, End> {
    if count <= 0 {
        return Ok(Vec::new());
    }
    if (row.len() as i128).saturating_mul(count) > LONGEST {
        return Err(End::range());
    }
    let count = usize::try_from(count).map_err(|_| End::range())?;
    Ok(row.repeat(count))
}

pub(super) fn a64(
    machine: &mut Machine,
    mnemonic: &str,
    ops: &[Text],
    acts: &mut Acts,
    callee: Option<&str>,
) -> Result<(), End> {
    let lane_move = |at: &Text| at.as_bytes().contains(&b'[');
    let mut base = mnemonic.split('.').next().unwrap_or_default();
    if base == "mov" && ops.iter().any(lane_move) {
        base = if lane_move(&ops[0]) { "ins" } else { "umov" };
    }
    if base == "b" && mnemonic.contains('.') && !ALWAYS.contains(&mnemonic) {
        acts.push((Act::Branch, machine.condition()?));
        return Ok(());
    }
    if base == "b" {
        if callee.is_some() {
            machine.call(callee, &A64_CALL_ARGS, &A64_CLOBBERED, "x0")?;
        }
        return Ok(());
    }
    match base {
        "cbz" | "cbnz" => {
            acts.push((Act::Branch, union(&machine.read(op(ops, 0)?)?)));
            return Ok(());
        }
        "tbz" | "tbnz" => {
            let values = machine.read(op(ops, 0)?)?;
            let bit = signed(op(ops, 1)?, false)?;
            acts.push((Act::Branch, item(&values, bit.div_euclid(8))?));
            return Ok(());
        }
        "ret" => {
            if let Some(through) = ops.first()
                && machine.reg(through)?.as_deref() != Some("x30")
            {
                return Err(refused(text!(
                    "a return through ",
                    through,
                    ", an indirect transfer the walk does not follow"
                )));
            }
            return Ok(());
        }
        _ if NEUTRAL.contains(&base) => return Ok(()),
        "br" | "blr" | "bl" => {
            let target = if base == "bl" {
                NONE
            } else {
                union(&machine.read(op(ops, 0)?)?)
            };
            if target != NONE {
                acts.push((Act::Branch, target));
            }
            if base != "br" {
                let called = if base == "bl" { callee } else { None };
                machine.call(called, &A64_CALL_ARGS, &A64_CLOBBERED, "x0")?;
            }
            return Ok(());
        }
        _ if base.starts_with("ld") || base.starts_with("st") => {
            return memory_access(machine, base, ops);
        }
        "ccmp" | "ccmn" => {
            let mut read = machine.read(op(ops, 0)?)?;
            read.extend(machine.source(op(ops, 1)?, 8)?);
            let compared = union(&read);
            if always(ops)? {
                machine.flags = compared;
                return Ok(());
            }
            acts.push((Act::Select, machine.condition()?));
            machine.flags = union(&[machine.flags, compared]);
            return Ok(());
        }
        _ => {}
    }
    let destination = op(ops, 0)?;
    let width = machine.width(destination, 8)?;
    if SELECTS.contains(&base) {
        let always = always(ops)?;
        if !always {
            acts.push((Act::Select, machine.condition()?));
        }
        let moved = if always {
            vec![machine.read(op(ops, 1)?)?]
        } else {
            let mut moved = Vec::new();
            for operand in &ops[1..] {
                if register(machine.arch, operand)?.is_some() {
                    moved.push(machine.read(operand)?);
                }
            }
            moved
        };
        let flags = if always { NONE } else { machine.flags };
        let value = union(&[joined(&moved), flags]);
        return machine.write(destination, &repeat(value, width)?);
    }
    if matches!(base, "cmp" | "cmn" | "tst") {
        let same = base == "cmp" && ops.len() == 2 && ops[0] == ops[1];
        let mut tested = machine.read(destination)?;
        if base == "tst"
            && let Some(constant) = immediate(op(ops, 1)?)?
        {
            tested = masked(&tested, Mask::Immediate(constant), 0);
        }
        machine.flags = if same {
            NONE
        } else {
            union(&[union(&tested), union(&machine.source(op(ops, 1)?, 8)?)])
        };
        return Ok(());
    }
    if matches!(base, "adr" | "adrp") {
        machine.write(destination, &repeat(NONE, width)?)?;
        let name = machine.reg(destination)?.expect("a written register");
        machine.pointer.insert(name, super::Location::Const);
        return Ok(());
    }
    if base == "movk" {
        let mut values = machine.read(destination)?;
        let at = if ops.len() > 2 {
            signed(&last_word(&ops[2])?, false)?.div_euclid(8)
        } else {
            0
        };
        let (first, last) = super::machine::bounds(values.len(), at, sum(at, 2)?);
        values.splice(first..last, [NONE, NONE]);
        return machine.write(destination, &values);
    }
    if matches!(base, "mov" | "movz" | "movn") {
        let moved = ops.len() > 1 && register(machine.arch, &ops[1])?.is_some();
        let pointer = if moved {
            machine
                .reg(&ops[1])?
                .and_then(|name| machine.pointer.get(&name).copied())
        } else {
            None
        };
        let values = if moved {
            slice(&machine.read(&ops[1])?, 0, width)
        } else {
            repeat(NONE, width)?
        };
        machine.write(destination, &values)?;
        if let Some(pointer) = pointer
            && width == 8
        {
            let name = machine.reg(destination)?.expect("a written register");
            machine.pointer.insert(name, pointer);
        }
        return Ok(());
    }
    computed(machine, base, mnemonic, ops, destination, width)
}

fn computed(
    machine: &mut Machine,
    base: &str,
    mnemonic: &str,
    ops: &[Text],
    destination: &Text,
    width: i128,
) -> Result<(), End> {
    if matches!(base, "add" | "sub")
        && ops.len() == 3
        && machine.tracked(&ops[1])?
        && immediate(&ops[2])?.is_some()
        && width == 8
    {
        let from = machine.reg(&ops[1])?.expect("a tracked register");
        let pointer = machine.pointer[&from];
        machine.write(destination, &repeat(NONE, width)?)?;
        let moved = locate(Some(pointer), signed(&ops[2], base == "sub")?)?;
        let name = machine.reg(destination)?.expect("a written register");
        machine
            .pointer
            .insert(name, moved.expect("a location moves to a location"));
        return Ok(());
    }
    if ZERO_IDIOMS.contains(&base) && ops.len() == 3 && ops[1] == ops[2] {
        machine.write(destination, &repeat(NONE, width)?)?;
        if FLAGS.contains(&base) {
            machine.flags = NONE;
        }
        return Ok(());
    }
    let mut sources = Vec::new();
    for operand in &ops[1..] {
        if register(machine.arch, operand)?.is_some() {
            sources.push(machine.read(operand)?);
        }
    }
    if matches!(base, "and" | "ands" | "orr")
        && ops.len() == 3
        && let Some(constant) = immediate(&ops[2])?
        && kind(machine, destination)? == 'x'
    {
        let fixed = if base == "orr" { 0xff } else { 0 };
        sources = vec![masked(
            item_row(&sources, 0)?,
            Mask::Immediate(constant),
            fixed,
        )];
    }
    let vector = kind(machine, destination)? == 'v';
    if matches!(base, "rev" | "rev16" | "rev32" | "rev64" | "rbit") {
        let old = padded(item_row(&sources, 0)?, width);
        let size = if vector { element(destination) } else { 1 };
        let group = match base {
            "rev16" => 2,
            "rev32" => 4,
            "rev64" => 8,
            _ if vector => 1,
            _ => old.len() as i128,
        };
        let values = (0..old.len() as i128)
            .map(|k| {
                let within = k % group;
                item(
                    &old,
                    k - within + (group / size - 1 - within / size) * size + k % size,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        return machine.write(destination, &values);
    }
    if matches!(base, "fmov" | "umov" | "ins") {
        let first = sources.first().map_or(&[][..], Vec::as_slice);
        return machine.write(destination, &padded(first, width));
    }
    if base == "dup" {
        let size = element(destination);
        let low = padded(item_row(&sources, 0)?, size);
        return machine.write(destination, &tiled(&low, width / size)?);
    }
    if base == "extr" {
        let mut joined = padded(item_row(&sources, 1)?, width);
        joined.extend(padded(item_row(&sources, 0)?, width));
        let lsb = signed(op(ops, 3)?, false)?;
        let mut values = Vec::new();
        for k in 0..width {
            let at = sum(lsb, k.checked_mul(8).ok_or_else(End::range)?)?;
            values.push(union(&[
                item(&joined, at.div_euclid(8))?,
                item(&joined, sum(at, 7)?.div_euclid(8))?,
            ]));
        }
        return machine.write(destination, &values);
    }
    if matches!(base, "bfi" | "bfxil") {
        sources.push(machine.read(destination)?);
    }
    let constant = if matches!(base, "orr" | "bic") && ops.len() > 1 {
        immediate(&ops[1])?
    } else {
        None
    };
    if let Some(constant) = constant {
        let size = element(destination);
        let shift = if ops.len() > 2 {
            signed(&last_word(&ops[2])?, false)?
        } else {
            0
        };
        if shift < 0 {
            return Err(raised(Class::ValueError, "negative shift count"));
        }
        let bits = 8 * size;
        let pattern = if shift >= bits {
            0
        } else {
            ((constant as u128) << shift) & ((1u128 << bits) - 1)
        };
        let pattern = &pattern.to_le_bytes()[..size as usize];
        let current = machine.read(destination)?;
        let tiles = width / size;
        if tiles > 0 && size.saturating_mul(tiles) > LONGEST {
            return Err(End::range());
        }
        let tiles = usize::try_from(tiles).unwrap_or(0);
        let fill: Vec<u8> = pattern
            .iter()
            .copied()
            .cycle()
            .take(pattern.len().saturating_mul(tiles).min(current.len()))
            .collect();
        sources = vec![masked(&current, Mask::Pattern(&fill), 0xff)];
    }
    if matches!(base, "clz" | "cls" | "cnt") && !vector {
        let mut values = vec![joined(&sources)];
        values.extend(repeat(NONE, width - 1)?);
        return machine.write(destination, &values);
    }
    if base == "ext" {
        let half = if utf8(destination)?.to_lowercase().ends_with(".8b") {
            8
        } else {
            16
        };
        let mut joined = padded(item_row(&sources, 0)?, half);
        joined.extend(padded(item_row(&sources, 1)?, half));
        let start = signed(op(ops, 3)?, false)?;
        let values = slice(&slice(&joined, start, i128::MAX), 0, half);
        return machine.write(destination, &values);
    }
    let shifted = ops.get(2..).unwrap_or_default().iter().any(|operand| {
        SHIFTS
            .iter()
            .any(|shift| operand.as_bytes().starts_with(shift.as_bytes()))
    }) && immediate(ops.get(1).unwrap_or(&Text::new()))?.is_none();
    if matches!(base, "uxtb" | "uxth" | "sxtb" | "sxth" | "sxtw") {
        let size = match base.as_bytes()[base.len() - 1] {
            b'b' => 1,
            b'h' => 2,
            _ => 4,
        };
        let mut values = padded(item_row(&sources, 0)?, size);
        let fill = if base.starts_with('s') {
            item(&values, -1)?
        } else {
            NONE
        };
        values.extend(repeat(fill, width - size)?);
        return machine.write(destination, &values);
    }
    let values = if (BITWISE.contains(&base) || (base == "cnt" && vector))
        && !shifted
        && !sources.is_empty()
    {
        let rows: Vec<Vec<Dependency>> = sources.iter().map(|row| padded(row, width)).collect();
        let size = if base == "cmeq" {
            element(destination)
        } else {
            1
        };
        let mut values = Vec::new();
        for k in 0..width {
            let start = k - k % size;
            let mut byte = NONE;
            for row in &rows {
                for j in start..start + size {
                    byte = union(&[byte, item(row, j)?]);
                }
            }
            values.push(byte);
        }
        values
    } else if SPREAD.contains(&base) || BITWISE.contains(&base) {
        let carry = if CARRY.contains(&base) {
            machine.condition()?
        } else {
            NONE
        };
        repeat(union(&[joined(&sources), carry]), width)?
    } else {
        return Err(refused(text!(
            "an unmodeled instruction ",
            mnemonic,
            " ",
            ops_text(ops)
        )));
    };
    if FLAGS.contains(&base) {
        machine.flags = union(&values);
    }
    machine.write(destination, &values)
}

fn item_row(rows: &[Vec<Dependency>], at: usize) -> Result<&[Dependency], End> {
    rows.get(at)
        .map(Vec::as_slice)
        .ok_or_else(super::machine::out_of_range)
}

fn memory_access(machine: &mut Machine, base: &str, ops: &[Text]) -> Result<(), End> {
    let at = ops
        .iter()
        .position(|operand| memory(machine.arch, operand))
        .ok_or_else(|| raised(Class::StopIteration, ""))?;
    let (mut registers, operand) = (ops[..at].to_vec(), &ops[at]);
    let post = match ops.get(at + 1) {
        Some(after) => immediate(after)?,
        None => None,
    };
    let (location, depends, writeback) = machine.address(operand)?;
    let Some(form) = FORM.captures(base) else {
        return Err(refused(text!(
            "an unmodeled memory access ",
            base,
            " ",
            ops_text(ops)
        )));
    };
    let extend = &form[3] == "s";
    let size = match &form[4] {
        "b" => 1,
        "h" => 2,
        "w" => 4,
        _ => 0,
    };
    if EXCLUSIVE_STORE.is_match(base) {
        let status = registers
            .first()
            .cloned()
            .ok_or_else(super::machine::out_of_range)?;
        machine.write(&status, &repeat(NONE, 4)?)?;
        registers.remove(0);
    }
    for (index, named) in registers.iter().enumerate() {
        let width = if size == 0 {
            machine.width(named, 8)?
        } else {
            size
        };
        let offset = (index as i128).checked_mul(width).ok_or_else(End::range)?;
        let place = locate(Some(location), offset)?.expect("a location moves to a location");
        if base.starts_with("ld") {
            let mut values = machine.load(place, width, depends)?;
            if extend {
                let last = item(&values, -1)?;
                values.extend(repeat(last, machine.width(named, 8)? - width)?);
            }
            machine.write(named, &values)?;
        } else {
            let values = slice(&machine.stored(named, width)?, 0, width);
            machine.store(place, &values)?;
        }
    }
    let bytes = operand.as_bytes();
    let open = bytes
        .iter()
        .position(|&b| b == b'[')
        .expect("a memory operand holds a bracket");
    let inside = &utf8(operand)?[open + 1..];
    let first = inside.split(',').next().unwrap_or_default();
    let target = machine.reg(&Text::from(first.trim_end_matches([']', '!'])))?;
    if let Some((name, moved)) = writeback {
        machine.pointer.insert(name, moved);
    } else if let Some(post) = post
        && let Some(target) = target
        && let Some(&pointer) = machine.pointer.get(&target)
    {
        let moved = locate(Some(pointer), post)?.expect("a location moves to a location");
        machine.pointer.insert(target, moved);
    }
    Ok(())
}
