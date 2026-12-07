//! Register widths are byte counts. Aliases share a canonical name so a write through one spelling can be seen through another.

use std::collections::BTreeMap;
use std::sync::LazyLock;

pub use crate::scan_barriers::EM_AARCH64;

pub const CREDITED: u8 = 0;
pub const OFF: u8 = 1;
pub const REFUSED: u8 = 2;
pub const EM_X86_64: u16 = 62;
pub const MACHINES: [(u16, &str); 2] = [(EM_X86_64, "x86-64"), (EM_AARCH64, "aarch64")];

pub static X86_ALIASES: LazyLock<BTreeMap<String, (String, i128)>> = LazyLock::new(|| {
    let mut names = BTreeMap::new();
    for (name, low) in [
        ("rax", "al"),
        ("rbx", "bl"),
        ("rcx", "cl"),
        ("rdx", "dl"),
        ("rsi", "sil"),
        ("rdi", "dil"),
        ("rbp", "bpl"),
        ("rsp", "spl"),
    ] {
        for (alias, width) in [
            (name.into(), 8),
            (format!("e{}", &name[1..]), 4),
            (name[1..].into(), 2),
            (low.into(), 1),
        ] {
            names.insert(alias, (name.into(), width));
        }
    }
    for n in 8..16 {
        for (suffix, width) in [("", 8), ("d", 4), ("w", 2), ("b", 1)] {
            names.insert(format!("r{n}{suffix}"), (format!("r{n}"), width));
        }
    }
    for n in 0..16 {
        names.insert(format!("xmm{n}"), (format!("xmm{n}"), 16));
    }
    names
});

pub const X86_ARGS: [&str; 2] = ["rdi", "rsi"];
pub const X86_CALL_ARGS: [&str; 6] = ["rdi", "rsi", "rdx", "rcx", "r8", "r9"];
pub const X86_CLOBBERED: [&str; 25] = [
    "rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11", "xmm0", "xmm1", "xmm2", "xmm3",
    "xmm4", "xmm5", "xmm6", "xmm7", "xmm8", "xmm9", "xmm10", "xmm11", "xmm12", "xmm13", "xmm14",
    "xmm15",
];
pub const A64_ARGS: [&str; 2] = ["x0", "x1"];
pub const A64_CALL_ARGS: [&str; 8] = ["x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7"];
/// For these vector registers a call preserves bytes 0 through 7. Dependencies in bytes 8 through 15 may be clobbered.
pub const A64_HALF_KEPT: [&str; 8] = ["v8", "v9", "v10", "v11", "v12", "v13", "v14", "v15"];
pub const A64_CLOBBERED: [&str; 44] = [
    "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14",
    "x15", "x16", "x17", "x18", "x30", "v0", "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v16",
    "v17", "v18", "v19", "v20", "v21", "v22", "v23", "v24", "v25", "v26", "v27", "v28", "v29",
    "v30", "v31",
];
pub const A64_WIDTH: [(&str, i128); 8] = [
    ("x", 8),
    ("w", 4),
    ("q", 16),
    ("d", 8),
    ("s", 4),
    ("h", 2),
    ("b", 1),
    ("v", 16),
];
