use std::path::Path;

use super::check::{checked, judged};
use super::mangled::{Path as Named, paths};
use crate::paths::tests::Scratch;
use crate::scan_barriers::test_support::{Planted, RET, Shape, elf};
use crate::scan_barriers::{Function, functions, sections};

const CELL: &str =
    "_RNvNtNtNtNtNtNtCsftlCBzWs8ej_8kestrike7storage6device4spdk14hardware_tests4cell6ledger4read";
const CYCLE: &str =
    "_RNvMs_NtNtNtNtCsftlCBzWs8ej_8kestrike7storage6volume4warm11cycle_testsNtB4_8Captured4line";
const PRODUCT: &str = "_RNvNtNtCsftlCBzWs8ej_8kestrike7storage6volume6attach";
const BINARY: &str = "_RNvCs1a2b3c4d5e6_16kestrike_measure4main";
const LIBTEST: &str = "_RNvNtCs9xYz1234abc_4test7console17run_tests_console";
const CASES: &str = "_RNvNtNtNtCsftlCBzWs8ej_8kestrike7storage6volume10read_tests11a_read_hits";
const TESTS: &str = "_RNvNtNtCsftlCBzWs8ej_8kestrike5index5tests6probed";
const GENERIC: &str = "_RINvNtCslpfLnFkgLmC_4core3ptr13drop_in_placeNtNtNtCsftlCBzWs8ej_8kestrike5index11write_tests5PlainEB10_";
const LEGACY: &str = "_ZN8kestrike5index5tests6probed17h0123456789abcdefE";
const FUZZER: &str = "_RNvCsabcdefghij_13libfuzzer_sys10initialize";

fn table(entries: &[(&str, bool)]) -> Vec<Function> {
    let planted: Vec<Planted> = (entries.iter())
        .map(|(name, _)| Planted::new(name, &[RET]))
        .collect();
    let mut image = elf(&planted, Shape::default());
    let symbols = 64 + 4 * entries.len();
    for (at, (_, defined)) in entries.iter().enumerate() {
        if !defined {
            let index = symbols + 24 * (at + 1) + 6;
            image[index..index + 2].copy_from_slice(&0u16.to_le_bytes());
        }
    }
    let headers = sections(&image, &[183]).expect("the planted image has sections");
    functions(&image, &headers).expect("the planted image has a symbol table")
}

fn refused(entries: &[(&str, bool)]) -> Vec<String> {
    judged(&table(entries))
}

fn named(crate_name: &str, segments: &[(char, &str)]) -> Named {
    Named {
        crate_name: crate_name.to_owned(),
        segments: (segments.iter())
            .map(|(tag, name)| (*tag, (*name).to_owned()))
            .collect(),
    }
}

#[test]
fn a_v0_name_reads_as_its_crate_and_its_tagged_segments() {
    let read = paths(CELL).expect("the cell's name reads");
    let segments = [
        ('t', "storage"),
        ('t', "device"),
        ('t', "spdk"),
        ('t', "hardware_tests"),
        ('t', "cell"),
        ('t', "ledger"),
        ('v', "read"),
    ];
    assert_eq!(read, [named("kestrike", &segments)]);
    let cycle = paths(CYCLE).expect("the cycle's name reads");
    let module = [
        ('t', "storage"),
        ('t', "volume"),
        ('t', "warm"),
        ('t', "cycle_tests"),
    ];
    let mut method = module.to_vec();
    method.extend([('i', ""), ('v', "line")]);
    let mut captured = module.to_vec();
    captured.push(('t', "Captured"));
    assert_eq!(
        cycle,
        [named("kestrike", &method), named("kestrike", &captured)],
        "the impl's self type is a path of its own, read through its backref"
    );
    let generic = paths(GENERIC).expect("the generic name reads");
    let plain = [('t', "index"), ('t', "write_tests"), ('t', "Plain")];
    assert_eq!(
        generic[0],
        named("core", &[('t', "ptr"), ('v', "drop_in_place")])
    );
    assert_eq!(generic[1], named("kestrike", &plain));
    let legacy = paths(LEGACY).expect("the legacy name reads");
    let parts = [
        ('t', "index"),
        ('t', "tests"),
        ('t', "probed"),
        ('t', "h0123456789abcdef"),
    ];
    assert_eq!(legacy, [named("kestrike", &parts)]);
    let closure = "_RNvNCNvNtCseRusUqf3t16_3std9panicking12default_hook011FIRST_PANIC";
    let inner = [
        ('t', "panicking"),
        ('v', "default_hook"),
        ('C', ""),
        ('v', "FIRST_PANIC"),
    ];
    assert_eq!(
        paths(closure),
        Some(vec![named("std", &inner)]),
        "a length of 0 is the one digit 0, so a closure's empty name ends ahead of the next length"
    );
}

#[test]
fn a_cut_or_unknown_name_reads_as_none() {
    for name in [
        "_RNvNtCsftlCBzWs8ej_8kestrike7stora",
        "_RNvB9_4read",
        "_RZ",
        "_ZN8kestrike5index",
        "_ZN99kestrike",
        "main",
    ] {
        assert_eq!(paths(name), None, "{name}");
    }
}

#[test]
fn the_cell_the_cycle_module_and_a_product_function_pass_beside_main() {
    let passing = [
        ("main", true),
        (CELL, true),
        (CYCLE, true),
        (PRODUCT, true),
        (BINARY, true),
        ("bcmp", false),
        ("memcmp", false),
        (LIBTEST, false),
    ];
    assert_eq!(refused(&passing), Vec::<String>::new());
    assert_eq!(
        refused(&[("main", true), (BINARY, true)]),
        Vec::<String>::new()
    );
}

#[test]
fn each_test_or_fuzzer_function_the_table_defines_is_refused_by_name() {
    let rows = [
        (LIBTEST, "libtest's crate test"),
        ("bcmp", "libFuzzer's interceptor"),
        ("memcmp", "libFuzzer's interceptor"),
        ("__sanitizer_weak_hook_memcmp", "libFuzzer's interceptor"),
        ("LLVMFuzzerTestOneInput", "libFuzzer's interceptor"),
        ("_ZN6fuzzer6Fuzzer4LoopEv", "libFuzzer's namespace fuzzer"),
        ("_ZNK6fuzzer4Unit4sizeEv", "libFuzzer's namespace fuzzer"),
        (FUZZER, "the crate libfuzzer_sys"),
        (CASES, "a path through a test module"),
        (TESTS, "a path through a test module"),
        (GENERIC, "a path through a test module"),
        (LEGACY, "a path through a test module"),
        (
            "_RNvNtCsftlCBzWs8ej_8kestrike7stora",
            "a Rust name the check cannot read",
        ),
    ];
    for (name, why) in rows {
        let planted = [("main", true), (PRODUCT, true), (name, true)];
        assert_eq!(refused(&planted), [format!("{name}: {why}")], "{name}");
    }
    let cell_cases = "_RNvNtNtNtNtNtNtCsftlCBzWs8ej_8kestrike7storage6device4spdk14hardware_tests4cell13binding_tests4read";
    let planted = [("main", true), (PRODUCT, true), (cell_cases, true)];
    assert_eq!(
        refused(&planted),
        [format!("{cell_cases}: a path through a test module")],
        "a case module inside the cell is refused"
    );
    let other = "_RNvNtNtCsftlCBzWs8ej_8kestrike5other14hardware_tests4read";
    let planted = [("main", true), (PRODUCT, true), (other, true)];
    assert_eq!(
        refused(&planted).len(),
        1,
        "hardware_tests passes under spdk alone"
    );
    let foreign = "_RNvNtCsabcdefghij_5serde5tests4read";
    assert_eq!(
        refused(&[("main", true), (PRODUCT, true), (foreign, true)]),
        Vec::<String>::new(),
        "another crate's test module is outside the check"
    );
}

#[test]
fn a_table_with_no_main_or_no_function_of_the_crate_is_refused() {
    assert_eq!(
        refused(&[(PRODUCT, true), ("main", false)]),
        ["main: the table defines no function main"]
    );
    assert_eq!(
        refused(&[("main", true), (PRODUCT, false), (FUZZER, false)]),
        ["kestrike: the table defines no function of the crate"]
    );
    let crate_only = "_RNvCsftlCBzWs8ej_8kestrike4main";
    assert_eq!(
        refused(&[("main", true), (crate_only, true)]),
        Vec::<String>::new()
    );
    assert_eq!(
        refused(&[("start", true)]),
        [
            "main: the table defines no function main",
            "kestrike: the table defines no function of the crate",
        ]
    );
}

fn planted(scratch: &Scratch, entries: &[(&str, bool)]) -> std::path::PathBuf {
    let names: Vec<Planted> = (entries.iter())
        .map(|(name, _)| Planted::new(name, &[RET]))
        .collect();
    let path = scratch.0.join("binary");
    std::fs::write(&path, elf(&names, Shape::default())).unwrap();
    path
}

#[test]
fn checked_prints_the_digest_of_the_bytes_it_read_with_its_verdict() {
    let scratch = Scratch::new("measure-symbols");
    let path = planted(&scratch, &[("main", true), (PRODUCT, true)]);
    let digest = crate::python::hexdigest(&std::fs::read(&path).unwrap());
    assert_eq!(checked(&path), Ok((format!("{digest}  passed\n"), true)));
    let path = planted(
        &scratch,
        &[("main", true), (PRODUCT, true), (LIBTEST, true)],
    );
    let digest = crate::python::hexdigest(&std::fs::read(&path).unwrap());
    let line = format!("{digest}  refused {LIBTEST}: libtest's crate test\n");
    assert_eq!(checked(&path), Ok((line, false)));
    let text = scratch.0.join("text");
    std::fs::write(&text, "not an image\n").unwrap();
    let shown = text.display();
    assert_eq!(checked(&text), Err(format!("{shown}: not an ELF file")));
    let other = Shape {
        machine: 40,
        ..Shape::default()
    };
    std::fs::write(&text, elf(&[Planted::new("main", &[RET])], other)).unwrap();
    assert_eq!(
        checked(&text),
        Err(format!("{shown}: machine 40, not one of [183, 62]"))
    );
    let shown = scratch.0.display();
    assert_eq!(
        checked(&scratch.0),
        Err(format!("{shown}: not a regular file"))
    );
    let fifo = scratch.0.join("fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let shown = fifo.display();
    assert_eq!(
        checked(&fifo),
        Err(format!("{shown}: not a regular file")),
        "the open of a FIFO with no writer returns at once"
    );
    let missing = Path::new("/proc/self/fd/a-name-no-entry-holds");
    assert!(checked(missing).is_err());
}
