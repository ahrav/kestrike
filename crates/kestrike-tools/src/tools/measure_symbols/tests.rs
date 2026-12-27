use std::path::Path;

use super::check::{checked, judged};
use super::mangled::{Path as Named, paths};
use super::table::defined;
use crate::paths::tests::Scratch;
use crate::scan_barriers::sections;
use crate::scan_barriers::test_support::{Planted, RET, Shape, elf};

const CELL: &str =
    "_RNvNtNtNtNtNtNtCsftlCBzWs8ej_8kestrike7storage6device4spdk14hardware_tests4cell6ledger4read";
const CYCLE: &str =
    "_RNvMs_NtNtNtNtCsftlCBzWs8ej_8kestrike7storage6volume4warm11cycle_testsNtB4_8Captured4line";
const PRODUCT: &str = "_RNvNtNtCsftlCBzWs8ej_8kestrike7storage6volume6attach";
const BINARY: &str = "_RNvCs1a2b3c4d5e6_16kestrike_measure4main";
const LIBTEST: &str = "_RNvNtCs9xYz1234abc_4test7console17run_tests_console";
const CASES: &str = "_RNvNtNtNtCsftlCBzWs8ej_8kestrike7storage6volume10read_tests11a_read_hits";
const TESTS: &str = "_RNvNtNtCsftlCBzWs8ej_8kestrike5index5tests6probed";
const GENERIC: &str = "_RINvNtCslpfLnFkgLmC_4core3ptr13drop_in_placeNtNtNtCsftlCBzWs8ej_8kestrike5index11write_tests5PlainEBM_";
const LEGACY: &str = "_ZN8kestrike5index5tests6probed17h0123456789abcdefE";
const FUZZER: &str = "_RNvCsabcdefghij_13libfuzzer_sys10initialize";
const TRAIT_IMPL: &str =
    "_RNvXs_NtCsftlCBzWs8ej_8kestrike5indexNtB4_5PlainNtNtB4_5tests5Probe5probe";
const DYN_BOUND: &str = "_RINvNtCslpfLnFkgLmC_4core3ptr13drop_in_placeDNtNtNtCsftlCBzWs8ej_8kestrike5index5tests5ProbeEL_E";
const VALUE: &str = "_RNvNtNtCsftlCBzWs8ej_8kestrike5index4warm9run_tests";

fn image(entries: &[(&str, bool)]) -> Vec<u8> {
    let planted: Vec<Planted> = (entries.iter())
        .map(|(name, _)| Planted::new(name, &[RET]))
        .collect();
    let mut image = elf(&planted, Shape::default());
    for (at, (_, defined)) in entries.iter().enumerate() {
        if !defined {
            patch(&mut image, entries.len(), at, 6, &0u16.to_le_bytes());
        }
    }
    image
}

/// `at` indexes the planted functions of one word each, and `offset` counts bytes from the start of
/// that function's symbol row, which `elf` writes behind the words and the table's null row.
fn patch(image: &mut [u8], count: usize, at: usize, offset: usize, bytes: &[u8]) {
    let row = 64 + 4 * count + 24 * (at + 1) + offset;
    image[row..row + bytes.len()].copy_from_slice(bytes);
}

fn judged_image(image: &[u8]) -> Vec<String> {
    let headers = sections(image, &[183]).expect("the planted image has sections");
    let rows = defined(image, &headers).expect("the planted image has a symbol table");
    (judged(&rows).into_iter())
        .map(|(name, why)| format!("{name}: {why}"))
        .collect()
}

fn refused(entries: &[(&str, bool)]) -> Vec<String> {
    judged_image(&image(entries))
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
    assert_eq!(
        generic[2..],
        [named("kestrike", &[])],
        "the instantiating crate, a backref to the crate root, is the last path"
    );
    let legacy = paths(LEGACY).expect("the legacy name reads");
    let parts = [('t', "index"), ('t', "tests"), ('v', "probed")];
    assert_eq!(
        legacy,
        [named("kestrike", &parts)],
        "the hash ends the path and the component ahead of it names the item"
    );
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
        "_ZN8kestrike5index6probedE",
        "_ZN8kestrike5index6probed17g0123456789abcdefE",
        "_ZN17h0123456789abcdefE",
        "_RNvC1a1bX",
        "_RINvNtCslpfLnFkgLmC_4core3ptr13drop_in_placeNtNtNtCsftlCBzWs8ej_8kestrike5index11write_tests5PlainEB10_",
        "main",
    ] {
        assert_eq!(paths(name), None, "{name}");
    }
    assert!(
        paths("_RNvC1a1b.llvm.12").is_some(),
        "a suffix opens with `.`"
    );
    assert!(paths("_RNvC1a1b$x").is_some(), "a suffix opens with `$`");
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
    let suffixed = "_ZN8kestrike7storage6volume6attach17h0123456789abcdefE.llvm.7";
    assert_eq!(
        refused(&[("main", true), (suffixed, true)]),
        Vec::<String>::new(),
        "a legacy product function behind a suffix is a function of the crate"
    );
    let allowed = "_RINvNtCseRusUqf3t16_3std3env10remove_varReECsftlCBzWs8ej_8kestrike";
    assert_eq!(
        refused(&[("main", true), (PRODUCT, true), (allowed, true)]),
        Vec::<String>::new(),
        "a generic function the crate instantiates"
    );
    assert_eq!(
        refused(&[("main", true), (VALUE, true)]),
        Vec::<String>::new(),
        "a function named as a test module is named, in the value namespace, is a function of the crate"
    );
    for function in [
        "_ZN8kestrike5index9run_tests17h0123456789abcdefE",
        "_ZN8kestrike5index9run_tests17h0123456789abcdefE.llvm.7",
        "_ZN8kestrike5index5tests17h0123456789abcdefE",
    ] {
        assert_eq!(
            refused(&[("main", true), (function, true)]),
            Vec::<String>::new(),
            "a legacy function named as a test module is named is a function of the crate: {function}"
        );
    }
}

#[test]
fn each_test_or_fuzzer_function_the_table_defines_is_refused_by_name() {
    let rows = [
        (LIBTEST, "libtest's crate test"),
        ("bcmp", "libFuzzer's interceptor"),
        ("memcmp", "libFuzzer's interceptor"),
        ("__sanitizer_weak_hook_memcmp", "libFuzzer's interceptor"),
        ("LLVMFuzzerTestOneInput", "libFuzzer's interceptor"),
        ("LLVMFuzzerInitialize", "libFuzzer's interceptor"),
        ("LLVMFuzzerCustomMutator", "libFuzzer's interceptor"),
        ("LLVMFuzzerRunDriver", "libFuzzer's interceptor"),
        ("_ZN6fuzzer6Fuzzer4LoopEv", "libFuzzer's namespace fuzzer"),
        ("_ZNK6fuzzer4Unit4sizeEv", "libFuzzer's namespace fuzzer"),
        (FUZZER, "the crate libfuzzer_sys"),
        (
            "_RINvNtCslpfLnFkgLmC_4core3ptr13drop_in_placeNtCsabcdefghij_13libfuzzer_sys4UnitE",
            "the crate libfuzzer_sys",
        ),
        (
            "_RINvNtCseRusUqf3t16_3std3env10remove_varReECsabcdefghij_13libfuzzer_sys",
            "the crate libfuzzer_sys",
        ),
        (CASES, "a path through a test module"),
        (TESTS, "a path through a test module"),
        (GENERIC, "a path through a test module"),
        (LEGACY, "a path through a test module"),
        (
            "_ZN8kestrike5index9run_tests5probe17h0123456789abcdefE",
            "a path through a test module",
        ),
        (
            "_ZN8kestrike5index9run_tests5probe17h0123456789abcdefE.llvm.7",
            "a path through a test module",
        ),
        (
            "_ZN8kestrike5index5tests6probed17h0123456789abcdefE.llvm.123",
            "a path through a test module",
        ),
        (
            "_ZN8kestrike5index5tests6probed17h0123456789abcdefE.llvm.12.llvm.34",
            "a path through a test module",
        ),
        (
            "_ZN66_$LT$kestrike..index..tests..Plain$u20$as$u20$core..fmt..Debug$GT$3fmt17h0123456789abcdefE",
            "a Rust name the check cannot read",
        ),
        (
            "_ZN4core3ptr56drop_in_place$LT$kestrike..index..write_tests..Plain$GT$17h0123456789abcdefE",
            "a Rust name the check cannot read",
        ),
        (
            "_RNvNtNtCsftlCBzWs8ej_8kestrike5indexu10__tests_9ua4read",
            "a Rust name the check cannot read",
        ),
        (
            "_RINvNtCseRusUqf3t16_3std3env10remove_varReECsgewfOhy2sRj_4test",
            "libtest's crate test",
        ),
        (
            "_ZZN6fuzzer6Fuzzer6RunOneEPKhmbPNS_9InputInfoEbPbENKUljE_clEj",
            "libFuzzer's namespace fuzzer",
        ),
        ("_ZNV6fuzzer4Unit4sizeEv", "libFuzzer's namespace fuzzer"),
        ("_ZNKR6fuzzer4Unit4sizeEv", "libFuzzer's namespace fuzzer"),
        (
            "_ZThn8_N6fuzzer4Unit4sizeEv",
            "libFuzzer's namespace fuzzer",
        ),
        (
            "_ZTv0_n24_N6fuzzer4Unit4sizeEv",
            "libFuzzer's namespace fuzzer",
        ),
        (
            "_ZTchn8_h8_N6fuzzer4Unit5cloneEv",
            "libFuzzer's namespace fuzzer",
        ),
        (
            "_ZTcv0_n24_v0_n32_N6fuzzer4Unit5cloneEv",
            "libFuzzer's namespace fuzzer",
        ),
        ("_ZNO6fuzzer4Unit4sizeEv", "libFuzzer's namespace fuzzer"),
        ("_ZNKO6fuzzer4Unit4sizeEv", "libFuzzer's namespace fuzzer"),
        ("_ZTWN6fuzzer5stateE", "libFuzzer's namespace fuzzer"),
        ("_ZTHN6fuzzer5stateE", "libFuzzer's namespace fuzzer"),
        (TRAIT_IMPL, "a path through a test module"),
        (DYN_BOUND, "a path through a test module"),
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
    for lookalike in [
        "_RNvNtNtNtCsftlCBzWs8ej_8kestrike5index4spdk14hardware_tests4read",
        "_RNvNtNtNtCsftlCBzWs8ej_8kestrike5index4warm11cycle_tests4read",
        "_RNvNtNtCsftlCBzWs8ej_16kestrike_measure4spdk14hardware_tests4read",
        "_RNvNtNtNtNtCsftlCBzWs8ej_16kestrike_measure7storage6device4spdk14hardware_tests4read",
        "_ZN8kestrike5index4spdk14hardware_tests4read17h0123456789abcdefE",
    ] {
        let planted = [("main", true), (PRODUCT, true), (lookalike, true)];
        assert_eq!(
            refused(&planted),
            [format!("{lookalike}: a path through a test module")],
            "a kept module's name under another path of the library or in the binary's crate is refused"
        );
    }
    let foreign = "_RNvNtCsabcdefghij_5serde5tests4read";
    assert_eq!(
        refused(&[("main", true), (PRODUCT, true), (foreign, true)]),
        Vec::<String>::new(),
        "another crate's test module is outside the check"
    );
    for other in [
        "_ZZ4mainE5inner",
        "_ZTWN7fuzzers5stateE",
        "_ZN7fuzzers4Unit4sizeEv",
        "_ZN8kestrike5index5tests6probedE.llvm.1",
    ] {
        assert_eq!(
            refused(&[("main", true), (PRODUCT, true), (other, true)]),
            Vec::<String>::new(),
            "{other} is neither of libFuzzer's scope nor a Rust name"
        );
    }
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
    let instantiated = "_RINvNtCseRusUqf3t16_3std3env10remove_varReECsftlCBzWs8ej_8kestrike";
    let argument =
        "_RINvNtCslpfLnFkgLmC_4core3ptr13drop_in_placeNtNtCsftlCBzWs8ej_8kestrike5index5PlainE";
    for foreign in [instantiated, argument] {
        assert_eq!(
            refused(&[("main", true), (foreign, true)]),
            ["kestrike: the table defines no function of the crate"],
            "{foreign}: another crate's generic function that names the crate is no function of it"
        );
    }
    let hashed_suffix = "_ZN8kestrike4workEv.17h0123456789abcdefE.llvm.1";
    assert_eq!(
        refused(&[("main", true), (hashed_suffix, true)]),
        [
            format!("{hashed_suffix}: a Rust name the check cannot read"),
            "kestrike: the table defines no function of the crate".to_owned(),
        ],
        "a legacy reading whose components end ahead of its hash is no function of the crate"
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
    let path = scratch.0.join("binary");
    std::fs::write(&path, image(entries)).unwrap();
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
    let path = planted(
        &scratch,
        &[("main", true), (PRODUCT, true), (LIBTEST, false)],
    );
    let digest = crate::python::hexdigest(&std::fs::read(&path).unwrap());
    assert_eq!(
        checked(&path),
        Ok((format!("{digest}  passed\n"), true)),
        "a libtest symbol that the table leaves undefined"
    );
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

#[test]
fn an_indirect_function_meets_the_name_rules_and_proves_no_main() {
    let entries = [("main", true), (PRODUCT, true), (LIBTEST, true)];
    let mut indirect = image(&entries);
    patch(&mut indirect, entries.len(), 2, 4, &[0x1A]);
    assert_eq!(
        judged_image(&indirect),
        [format!("{LIBTEST}: libtest's crate test")],
        "an STT_GNU_IFUNC row of global binding meets the name rules"
    );
    let entries = [("main", true), (PRODUCT, true), ("memcmp", true)];
    let mut indirect = image(&entries);
    patch(&mut indirect, entries.len(), 2, 4, &[0x1A]);
    assert_eq!(judged_image(&indirect), ["memcmp: libFuzzer's interceptor"]);
    patch(&mut indirect, entries.len(), 2, 6, &0u16.to_le_bytes());
    assert_eq!(
        judged_image(&indirect),
        Vec::<String>::new(),
        "an undefined indirect memcmp"
    );
    let mut indirect = image(&entries[..2]);
    patch(&mut indirect, 2, 0, 4, &[0x1A]);
    assert_eq!(
        judged_image(&indirect),
        ["main: the table defines no function main"]
    );
}

#[test]
fn an_untyped_label_meets_the_name_rules_and_proves_no_main() {
    let entries = [
        ("main", true),
        (PRODUCT, true),
        ("LLVMFuzzerTestOneInput", true),
        ("$x", true),
    ];
    let mut labelled = image(&entries);
    patch(&mut labelled, entries.len(), 2, 4, &[0x10]);
    patch(&mut labelled, entries.len(), 3, 4, &[0x00]);
    assert_eq!(
        judged_image(&labelled),
        ["LLVMFuzzerTestOneInput: libFuzzer's interceptor"],
        "an STT_NOTYPE row meets the name rules"
    );
    let mut labelled = image(&entries[..2]);
    patch(&mut labelled, 2, 0, 4, &[0x10]);
    assert_eq!(
        judged_image(&labelled),
        ["main: the table defines no function main"]
    );
}

/// `header` returns the file offset of the byte `offset` of the section header `index`.
fn header(image: &[u8], index: usize, offset: usize) -> usize {
    let shoff = u64::from_le_bytes(image[40..48].try_into().unwrap());
    usize::try_from(shoff).unwrap() + 64 * index + offset
}

#[test]
fn a_symbol_table_that_links_no_string_table_or_ends_inside_a_row_ends_the_read() {
    let entries = [("main", true), (PRODUCT, true)];
    let mut linked = image(&entries);
    let at = header(&linked, 2, 40);
    linked[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
    let headers = sections(&linked, &[183]).expect("the planted image has sections");
    assert_eq!(
        defined(&linked, &headers).err(),
        Some("the symbol table names no string table".to_owned()),
        "a link to the text section"
    );
    let mut cut = image(&entries);
    let at = header(&cut, 2, 32);
    let size = u64::from_le_bytes(cut[at..at + 8].try_into().unwrap());
    cut[at..at + 8].copy_from_slice(&(size - 1).to_le_bytes());
    let headers = sections(&cut, &[183]).expect("the planted image has sections");
    assert_eq!(
        defined(&cut, &headers).err(),
        Some("the symbol table ends inside a row".to_owned()),
        "a table one byte short of its last row"
    );
}

#[test]
fn a_symbol_table_whose_entry_size_is_not_a_row_s_ends_the_read() {
    let entries = [("main", true), (PRODUCT, true)];
    let whole = image(&entries);
    let at = header(&whole, 2, 56);
    assert_eq!(whole[at..at + 8], 24u64.to_le_bytes());
    for size in [0u64, 12, 36, 72] {
        let mut sized = whole.clone();
        sized[at..at + 8].copy_from_slice(&size.to_le_bytes());
        let headers = sections(&sized, &[183]).expect("the planted image has sections");
        assert_eq!(
            defined(&sized, &headers).err(),
            Some(format!("the symbol table's entry size is {size}, not 24")),
            "an entry size of {size}"
        );
    }
    assert_eq!(judged_image(&whole), Vec::<String>::new());
}

/// `bound` writes `binding` into the symbol row of the planted function `at`, whose type stays
/// `STT_FUNC`.
fn bound(image: &mut [u8], count: usize, at: usize, binding: u8) {
    patch(image, count, at, 4, &[binding << 4 | 2]);
}

#[test]
fn a_table_whose_functions_of_the_crate_are_all_global_or_weak_is_refused() {
    let entries = [("main", true), (PRODUCT, true), (BINARY, true)];
    let count = entries.len();
    for binding in [1, 2] {
        let mut stripped = image(&entries);
        for at in 0..count {
            bound(&mut stripped, count, at, binding);
        }
        assert_eq!(
            judged_image(&stripped),
            ["kestrike: the table defines no local function of the crate"],
            "binding {binding}"
        );
        let mut kept = stripped.clone();
        bound(&mut kept, count, 2, 0);
        assert_eq!(
            judged_image(&kept),
            Vec::<String>::new(),
            "one local function of the crate beside a global main: binding {binding}"
        );
        let mut foreign = stripped;
        bound(&mut foreign, count, 0, 0);
        assert_eq!(
            judged_image(&foreign),
            ["kestrike: the table defines no local function of the crate"],
            "a local main is no function of the crate: binding {binding}"
        );
    }
    let undefined = [("main", true), (PRODUCT, false)];
    assert_eq!(
        refused(&undefined),
        ["kestrike: the table defines no function of the crate"],
        "a table with no function of the crate keeps its one refusal"
    );
}

#[test]
fn a_function_row_in_a_section_that_holds_no_code_proves_no_main() {
    for index in [2u16, 3] {
        let entries = [("main", true), (PRODUCT, true)];
        let mut placed = image(&entries);
        patch(&mut placed, entries.len(), 0, 6, &index.to_le_bytes());
        assert_eq!(
            judged_image(&placed),
            ["main: the table defines no function main".to_owned()],
            "main in section {index}, the symbol or the string table"
        );
    }
    let planted = [Planted::new("main", &[RET]), Planted::new(PRODUCT, &[RET])];
    let data = elf(
        &planted,
        Shape {
            flags: 0,
            ..Shape::default()
        },
    );
    assert_eq!(
        judged_image(&data),
        [
            "main: the table defines no function main".to_owned(),
            "kestrike: the table defines no function of the crate".to_owned()
        ],
        "functions in a section that is not executable"
    );
}

#[test]
fn an_undefined_row_whose_name_runs_past_its_table_ends_the_read() {
    let entries = [("main", true), (PRODUCT, true), ("bcmp", false)];
    let mut cut = image(&entries);
    patch(&mut cut, entries.len(), 2, 0, &0x00FF_FFFFu32.to_le_bytes());
    let headers = sections(&cut, &[183]).unwrap();
    assert_eq!(
        defined(&cut, &headers).err(),
        Some("a symbol name runs past its string table".to_owned())
    );
}

#[test]
fn refusals_that_hold_more_bytes_than_the_image_end_the_check() {
    let scratch = Scratch::new("measure-symbols-refusals");
    let mut entries = vec![("bcmp", true), (PRODUCT, true), ("main", true)];
    entries.extend(std::iter::repeat_n(("x", true), 998));
    let mut repeated = image(&entries);
    for at in 3..entries.len() {
        patch(&mut repeated, entries.len(), at, 0, &1u32.to_le_bytes());
    }
    let path = scratch.0.join("repeated");
    std::fs::write(&path, &repeated).unwrap();
    let shown = path.display();
    assert_eq!(
        checked(&path),
        Err(format!(
            "{shown}: the refusals hold more bytes than the file"
        )),
        "999 refusals of one short name"
    );
    let entries = [("bcmp", true), (PRODUCT, true), ("main", true)];
    let within = image(&entries);
    std::fs::write(&path, &within).unwrap();
    let digest = crate::python::hexdigest(&within);
    assert_eq!(
        checked(&path),
        Ok((
            format!("{digest}  refused bcmp: libFuzzer's interceptor\n"),
            false
        ))
    );
}

#[test]
fn a_row_whose_section_index_names_no_header_proves_no_main_and_meets_the_name_rules() {
    for index in [4u16, 0xFF00, 0xFFF1, 0xFFFF] {
        let entries = [("main", true), (PRODUCT, true), (LIBTEST, true)];
        let mut placed = image(&entries);
        patch(&mut placed, entries.len(), 0, 6, &index.to_le_bytes());
        patch(&mut placed, entries.len(), 2, 6, &index.to_le_bytes());
        assert_eq!(
            judged_image(&placed),
            [
                format!("{LIBTEST}: libtest's crate test"),
                "main: the table defines no function main".to_owned(),
            ],
            "index {index:#x} of an image of four headers"
        );
        let mut placed = image(&entries[..2]);
        patch(&mut placed, 2, 1, 6, &index.to_le_bytes());
        assert_eq!(
            judged_image(&placed),
            ["kestrike: the table defines no function of the crate"],
            "index {index:#x} of an image of four headers"
        );
    }
}

#[test]
fn names_that_hold_more_bytes_than_the_image_end_the_read() {
    let scratch = Scratch::new("measure-symbols-names");
    let long = "a".repeat(10_000);
    let mut entries = vec![(long.as_str(), true), (PRODUCT, true)];
    entries.extend(std::iter::repeat_n(("main", true), 998));
    let mut repeated = image(&entries);
    for at in 2..entries.len() {
        patch(&mut repeated, entries.len(), at, 0, &1u32.to_le_bytes());
    }
    assert!(10_000 * 998 > repeated.len());
    let path = scratch.0.join("repeated");
    std::fs::write(&path, &repeated).unwrap();
    let shown = path.display();
    assert_eq!(
        checked(&path),
        Err(format!(
            "{shown}: the function names hold more bytes than the file"
        )),
        "998 rows name one name of 10,000 bytes in an image of fewer bytes"
    );
    let mut entries = vec![(PRODUCT, true)];
    entries.extend(std::iter::repeat_n(("main", true), 10));
    let mut within = image(&entries);
    for at in 1..entries.len() {
        patch(&mut within, entries.len(), at, 0, &1u32.to_le_bytes());
    }
    assert!(PRODUCT.len() * 11 < within.len());
    let path = scratch.0.join("within");
    std::fs::write(&path, &within).unwrap();
    let digest = crate::python::hexdigest(&within);
    assert_eq!(
        checked(&path),
        Ok((
            format!("{digest}  refused main: the table defines no function main\n"),
            false
        )),
        "eleven rows of one name fit the image, and none of them is main"
    );
}

fn base62(value: usize) -> String {
    if value == 0 {
        return "_".to_owned();
    }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let (mut left, mut text) = (value - 1, Vec::new());
    loop {
        text.push(digits[left % 62]);
        left /= 62;
        if left == 0 {
            break;
        }
    }
    text.reverse();
    format!("{}_", String::from_utf8(text).unwrap())
}

#[test]
fn a_legacy_name_past_its_component_or_byte_bound_reads_as_none() {
    let hash = "17h0123456789abcdefE";
    let parts = |count: usize| format!("_ZN8kestrike{}{hash}", "1a".repeat(count - 2));
    let within = paths(&parts(500)).expect("500 components, the crate and the hash among them");
    assert_eq!(within[0].segments.len(), 498);
    assert_eq!(paths(&parts(501)), None, "501 components");
    assert_eq!(paths(&parts(100_000)), None);
    let text = |bytes: usize| {
        let middle = bytes - 8 - 17;
        format!("_ZN8kestrike{middle}{}{hash}", "a".repeat(middle))
    };
    let read = paths(&text(1 << 20)).expect("1 MiB of component text");
    assert_eq!(read[0].segments.len(), 1);
    assert_eq!(paths(&text((1 << 20) + 1)), None, "a byte past 1 MiB");
    let planted = parts(501);
    assert_eq!(
        refused(&[("main", true), (PRODUCT, true), (planted.as_str(), true)]),
        [format!("{planted}: a Rust name the check cannot read")],
        "a legacy name past the bound is refused"
    );
}

#[test]
fn a_name_nested_past_the_bound_reads_as_none_and_a_name_within_it_reads() {
    let nested = |levels: usize| format!("_R{}C1a{}", "Nv".repeat(levels), "1b".repeat(levels));
    let within = paths(&nested(499)).expect("499 levels and the crate root read");
    assert_eq!(within[0].segments.len(), 499);
    assert_eq!(paths(&nested(500)), None, "501 nested entries");
    assert_eq!(paths(&nested(600)), None);
    assert_eq!(
        paths(&nested(100_000)),
        None,
        "the bound ends the walk ahead of the stack's end"
    );
    let scratch = Scratch::new("measure-symbols-nested");
    let deep = nested(600);
    let path = scratch.0.join("nested");
    let planted = image(&[("main", true), (PRODUCT, true), (deep.as_str(), true)]);
    std::fs::write(&path, &planted).unwrap();
    let digest = crate::python::hexdigest(&planted);
    assert_eq!(
        checked(&path),
        Ok((
            format!("{digest}  refused {deep}: a Rust name the check cannot read\n"),
            false
        )),
        "the over-nested name's refusal stands behind the image's digest"
    );
    let tuples = |levels: usize| format!("_RIC1a{}a{}E", "T".repeat(levels), "E".repeat(levels));
    assert!(
        paths(&tuples(400)).is_some(),
        "tuple types nest as paths do"
    );
    assert_eq!(paths(&tuples(100_000)), None);
}

#[test]
fn a_name_whose_backrefs_double_past_the_step_budget_reads_as_none() {
    let doubled = |levels: usize| {
        let mut text = "IC1aTaE".to_owned();
        let mut previous = 4;
        for _ in 0..levels {
            let at = text.len();
            let back = base62(previous);
            text.push_str(&format!("TB{back}B{back}E"));
            previous = at;
        }
        format!("_R{text}E")
    };
    assert!(paths(&doubled(1)).is_some(), "one doubling reads");
    assert!(
        paths(&doubled(10)).is_some(),
        "ten doublings stay inside the budget"
    );
    assert_eq!(
        paths(&doubled(20)),
        None,
        "twenty doublings pass the budget"
    );
    assert_eq!(paths(&doubled(60)), None);
}

#[test]
fn a_name_whose_backrefs_copy_a_long_identifier_past_the_byte_budget_reads_as_none() {
    let copied = |reads: usize| {
        format!(
            "_RINvC1a70000{}{}E",
            "b".repeat(70_000),
            "B0_".repeat(reads)
        )
    };
    assert!(
        paths(&copied(10)).is_some(),
        "eleven copies of a long identifier"
    );
    assert_eq!(
        paths(&copied(20)),
        None,
        "twenty-one copies of 70,000 bytes pass the budget of copied bytes"
    );
}

/// The `usize` constant opens at byte 9 of the text behind `_R`, and each `KB8_` reads its digits again.
#[test]
fn a_name_whose_backrefs_read_a_long_constant_past_the_byte_budget_reads_as_none() {
    let reread = |reads: usize| {
        format!(
            "_RINvC1a1fKj{}_{}E",
            "0".repeat(70_000),
            format!("KB{}", base62(9)).repeat(reads)
        )
    };
    assert!(
        paths(&reread(10)).is_some(),
        "eleven reads of a long constant"
    );
    assert_eq!(
        paths(&reread(20)),
        None,
        "twenty-one reads of 70,000 digits pass the budget of read bytes"
    );
}

/// The crate root opens at byte 3 of the text behind `_R`, and each `B2_` reads its zero-padded
/// disambiguator again.
#[test]
fn a_name_whose_backrefs_read_a_long_disambiguator_past_the_byte_budget_reads_as_none() {
    let reread = |reads: usize| {
        format!(
            "_RINvCs{}_1a1f{}E",
            "0".repeat(70_000),
            format!("B{}", base62(3)).repeat(reads)
        )
    };
    assert!(
        paths(&reread(10)).is_some(),
        "eleven reads of a long disambiguator"
    );
    assert_eq!(
        paths(&reread(20)),
        None,
        "twenty-one reads of 70,000 digits pass the budget of read bytes"
    );
}

/// The generic type opens at byte 8 of the text behind `_R`, and each `B7_` reads its lifetimes again.
#[test]
fn a_name_whose_backrefs_read_a_long_lifetime_list_past_the_byte_budget_reads_as_none() {
    let reread = |reads: usize| {
        format!(
            "_RINvC1a1fINvC1b1g{}E{}E",
            "L_".repeat(70_000),
            format!("B{}", base62(8)).repeat(reads)
        )
    };
    assert!(
        paths(&reread(10)).is_some(),
        "eleven reads of a long lifetime list"
    );
    assert_eq!(
        paths(&reread(20)),
        None,
        "twenty-one reads of 70,000 lifetimes pass the budget of read bytes"
    );
}
