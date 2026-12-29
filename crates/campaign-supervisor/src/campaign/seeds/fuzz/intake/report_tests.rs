use super::super::tests::{judged, reported};
use super::*;

const OVERREAD: &str = "AddressSanitizer: heap-buffer-overflow on address 0xfc1f86414499 at pc \
                        0xaaaae43c5624 bp 0xffffffe970d0 sp 0xffffffe970c8";
const READ: &str = "in core::ptr::read_volatile::<u8> /rustc/library/core/src/ptr/mod.rs:2141:9";
const PRINTED: [&str; 3] = [
    "in __sanitizer_print_stack_trace (/worker+0x1b91100) (BuildId: dcb18639)",
    "in fuzzer::PrintStackTrace() /cargo/libfuzzer/FuzzerUtil.cpp:210:38",
    "in fuzzer::Fuzzer::CrashCallback() /cargo/libfuzzer/FuzzerLoop.cpp:231:18",
];
const DRIVER: &str = "in fuzzer::Fuzzer::ExecuteCallback(unsigned char const*, unsigned long) \
                      /cargo/libfuzzer/FuzzerLoop.cpp:619:15";
const STARTED: [&str; 4] = [
    "in main (/worker+0x4f4de0c) (BuildId: dcb18639)",
    "in __libc_start_call_main (/lib64/libc.so.6+0x30554) (BuildId: c5e64e73)",
    "in __libc_start_main@GLIBC_2.17 (/lib64/libc.so.6+0x30638) (BuildId: c5e64e73)",
    "in _start (/worker+0x1af7e2c) (BuildId: dcb18639)",
];

/// libFuzzer prints the test unit's path before the timeout report.
const TIMEOUT: &str = "\
ALARM: working on the last Unit for 11 seconds
       and the timeout value is 10 (use -timeout=N to change)
MS: 0 ; base unit: adc83b19
0x50,0x4c,
PL
artifact_prefix='./'; Test unit written to ./timeout-dd50
Base64: UEw=
==160851== ERROR: libFuzzer: timeout after 11 seconds
/usr/bin/llvm-symbolizer: error: 'linux-vdso.so.1': No such file or directory
    #0 0xaaaaeba31100 in __sanitizer_print_stack_trace (/worker+0x1b91100) (BuildId: dcb18639)
    #1 0xaaaaef377e40 in fuzzer::PrintStackTrace() /cargo/libfuzzer/FuzzerUtil.cpp:210:38
    #2 0xaaaaef35d09c in fuzzer::Fuzzer::AlarmCallback() /cargo/libfuzzer/FuzzerLoop.cpp:304:20
    #3 0xffff8cfca834 in __kernel_rt_sigreturn (linux-vdso.so.1+0x834) (BuildId: b5599a0d)
    #4 0xaaaaebe6939c in core::hint::black_box::<u64> /rustc/library/core/src/hint.rs:492:2
    #5 0xaaaaebe6939c in kestrike::b::hung /src/b.rs:669:21
    #6 0xaaaaebcde114 in kestrike::sim::fuzz::one_input /src/sim/fuzz.rs:313:19

SUMMARY: libFuzzer: timeout
";

fn placed(frames: &[&str]) -> Option<String> {
    place(&reported(OVERREAD, frames))
}

#[test]
fn a_reports_place_is_its_first_frame_outside_the_runtimes() {
    let first = Some("kestrike::a::first".to_owned());
    let second = Some("kestrike::b::second".to_owned());
    let one_input = "in kestrike::sim::fuzz::one_input /src/sim/fuzz.rs:313:19";
    let overread = [READ, "in kestrike::a::first /src/a.rs:606:22", one_input];
    assert_eq!(placed(&overread), first);
    let abort = [
        PRINTED[0],
        PRINTED[1],
        PRINTED[2],
        " (linux-vdso.so.1+0x834) (BuildId: b5599a0d)",
        "in __pthread_kill_implementation (/lib64/libc.so.6+0x8d7b0) (BuildId: c5e64e73)",
        "in gsignal (/lib64/libc.so.6+0x4439c) (BuildId: c5e64e73)",
        "in abort (/lib64/libc.so.6+0x30260) (BuildId: c5e64e73)",
        "in std::sys::pal::unix::abort_internal /rustc/library/std/src/sys/pal/unix/mod.rs:301:14",
        "in std::process::abort /rustc/library/std/src/process.rs:2638:5",
        "in kestrike::b::second /src/b.rs:655:13",
        one_input,
        DRIVER,
    ];
    assert_eq!(place(&reported("libFuzzer: deadly signal", &abort)), second);
    assert_eq!(place(TIMEOUT).as_deref(), Some("kestrike::b::hung"));
    let exit = [
        PRINTED[0],
        PRINTED[1],
        "in fuzzer::Fuzzer::ExitCallback() /cargo/libfuzzer/FuzzerLoop.cpp:248:18",
        "in __run_exit_handlers (/lib64/libc.so.6+0x46b54) (BuildId: c5e64e73)",
        "in exit (/lib64/libc.so.6+0x46c40) (BuildId: c5e64e73)",
        "in _exit (/lib64/libc.so.6+0x46c00) (BuildId: c5e64e73)",
        "in std::sys::exit::exit /rustc/library/std/src/sys/exit.rs:98:17",
        "in std::process::exit /rustc/library/std/src/process.rs:2572:5",
        "in kestrike::b::left /src/b.rs:663:13",
    ];
    let left = place(&reported("libFuzzer: fuzz target exited", &exit));
    assert_eq!(left.as_deref(), Some("kestrike::b::left"));

    for marked in [
        "in kestrike::c::third+0x1c (/worker+0x45a5620)",
        "in kestrike::c::third (/worker+0x45a5620) (BuildId: dcb18639)",
        "in kestrike::c::third::h0123456789abcdef /src/c.rs:9:5",
        "in kestrike::c::third@VERS_1.0+0x1c (/worker+0x45a5620)",
        "in kestrike[5f0d3e8e1e0a8a1b]::c::third /src/c.rs:9:5",
    ] {
        let third = placed(&[READ, marked]);
        assert_eq!(third.as_deref(), Some("kestrike::c::third"), "{marked}");
    }
    for kept in [
        "<[f32] as kestrike::c::Third>::third",
        "<kestrike::i::Ninth as core::ops::drop::Drop>::drop",
        "<u8 as core::convert::From<kestrike::Local>>::from",
        "<T as U>::third",
        "kestrike::g::pair::<u8, (u8, u8)>",
        "kestrike::arena::free",
        "malloc_usable_size",
        "kestrike::c::third::h0123",
    ] {
        let frame = format!("in {kept} /src/c.rs:9:5");
        let place = placed(&[READ, &frame, "in kestrike::a::first /src/a.rs:606:22"]);
        assert_eq!(place.as_deref(), Some(kept));
    }
    let paired = "in kestrike::g::pair::<u8, (u8, u8)> (/worker+0x45a5620) (BuildId: dcb18639)";
    let tuple = placed(&[READ, paired]);
    assert_eq!(tuple.as_deref(), Some("kestrike::g::pair::<u8, (u8, u8)>"));
    let echoed =
        reported(OVERREAD, &overread).replace("MS: 0 ;", "the unit holds ERROR: here\nMS: 0 ;");
    assert_eq!(place(&echoed), first);
    let overflow = Some("AddressSanitizer: heap-buffer-overflow");
    assert_eq!(error_type(&echoed).as_deref(), overflow);
    for runtime in [
        "in <alloc::vec::Vec<u8> as core::ops::drop::Drop>::drop /rustc/library/alloc/src/vec/mod.rs:4222:1",
        "in free (/worker+0x1b893ec) (BuildId: dcb18639)",
        "in malloc (/worker+0x1b89658) (BuildId: dcb18639)",
        "in calloc (/worker+0x1b89858)",
        "in realloc (/worker+0x1b89a58)",
        "in posix_memalign (/worker+0x1b89c58)",
        "in <kestrike::instrument::CountingAlloc as core::alloc::global::GlobalAlloc>::dealloc \
         /src/instrument.rs:240:25",
        "in __rustc::__rust_dealloc /src/instrument.rs:182:16",
        "in alloc::alloc::dealloc_nonnull /rustc/library/alloc/src/alloc.rs:169:14",
        "in MemcmpInterceptorCommon(void*, int (*)(void const*, void const*, unsigned long), void \
         const*, void const*, unsigned long) (/worker+0x1b906a4) (BuildId: dcb18639)",
        "in bcmp (/worker+0x1b90ab0)",
        "in memcmp (/worker+0x1b90a00)",
        "in <u8 as core::slice::cmp::SlicePartialEq<u8>>::equal_same_length \
         /rustc/library/core/src/slice/cmp.rs:157:13",
        "in <[u8] as core::cmp::PartialEq>::eq /rustc/library/core/src/slice/cmp.rs:24:22",
        "in <&[u8] as core::cmp::PartialEq>::eq /rustc/library/core/src/cmp.rs:2143:13",
        "in __asan_memcpy (/worker+0x1b97204)",
        "in core::ptr::copy_nonoverlapping::<u8> /rustc/library/core/src/ptr/mod.rs:554:14",
        "in __interceptor_free (/worker+0x1b893ec)",
        " (/worker+0x45a5620) (BuildId: dcb18639)",
    ] {
        let caller = placed(&[runtime, "in kestrike::a::first /src/a.rs:606:22"]);
        assert_eq!(caller, first, "{runtime}");
    }

    let used = "AddressSanitizer: heap-use-after-free on address 0xfc1f8aa14490";
    let both = reported(used, &overread) + &reported("libFuzzer: deadly signal", &abort);
    assert_eq!(place(&both), second);

    let runtimes: Vec<&str> = PRINTED.iter().chain(&STARTED).copied().collect();
    assert_eq!(placed(&runtimes), None);
    let freed = "\
==160697==ERROR: AddressSanitizer: attempting double-free on 0xfc2f8ba078b0 in thread T0:
    #0 0xaaaacbc793ec in free (/worker+0x1b893ec) (BuildId: dcb18639)
    #1 0xaaaacf0c4370 in main (/worker+0x4f4de0c) (BuildId: dcb18639)

0xfc2f8ba078b0 is located 0 bytes inside of 32-byte region [0xfc2f8ba078b0,0xfc2f8ba078d0)
freed by thread T0 here:
    #0 0xaaaacbc793ec in free (/worker+0x1b893ec) (BuildId: dcb18639)
    #1 0xaaaace691a18 in kestrike::a::first /src/a.rs:597:9
";
    assert_eq!(place(freed), None);
    let unnamed = [" (/worker+0x45a5620)", " (/lib64/libc.so.6+0x8d7b0)"];
    assert_eq!(placed(&unnamed), None);
    let bare = "==160639== ERROR: libFuzzer: deadly signal\nSUMMARY: libFuzzer: deadly signal\n";
    assert_eq!(place(bare), None);
    let unreported =
        "INFO: Seed: 1\n    #0 0xaaaae43c5620 in kestrike::a::first /src/a.rs:606:22\n";
    assert_eq!(place(unreported), None);
    for (number, address, framed) in [
        ("7", "aaaae43c5620", true),
        ("", "aaaae43c5620", false),
        ("7", "", false),
    ] {
        let line = format!("    #{number} 0x{address} in kestrike::a::first /src/a.rs:606:22");
        let output = format!("==160639== ERROR: libFuzzer: deadly signal\n{line}\n");
        assert_eq!(place(&output).is_some(), framed, "{line}");
    }

    for (line, named) in [
        (OVERREAD, "AddressSanitizer: heap-buffer-overflow"),
        (used, "AddressSanitizer: heap-use-after-free"),
        (
            "AddressSanitizer: SEGV on unknown address 0x00000008 (pc 0xaaaaea109470 bp \
             0xffffc4017890 sp 0xffffc4017840 T0)",
            "AddressSanitizer: SEGV",
        ),
        (
            "AddressSanitizer: attempting double-free on 0xfc2f8ba078b0 in thread T0:",
            "AddressSanitizer: attempting double-free",
        ),
        ("libFuzzer: deadly signal", "libFuzzer: deadly signal"),
        (
            "libFuzzer: fuzz target exited",
            "libFuzzer: fuzz target exited",
        ),
        (
            "libFuzzer: out-of-memory (malloc(2147483649))",
            "libFuzzer: out-of-memory",
        ),
        ("Sanitizer: wild-jump at pc", "Sanitizer: wild-jump"),
    ] {
        let named = Some(named.to_owned());
        assert_eq!(error_type(&reported(line, &overread)), named, "{line}");
    }
    let timeout = error_type(TIMEOUT);
    assert_eq!(timeout.as_deref(), Some("libFuzzer: timeout"));
    let last = error_type(&both);
    assert_eq!(last.as_deref(), Some("libFuzzer: deadly signal"));
    assert_eq!(error_type(unreported), None);
    assert_eq!(
        error_type(&reported("0xfc1f86414499 is its first word", &overread)),
        None
    );
}

#[test]
fn a_report_pairs_with_the_line_that_names_its_input() {
    let named = |file: &str, place: &str, error: &str| {
        (file.to_owned(), (place.to_owned(), error.to_owned()))
    };
    let overflow = "AddressSanitizer: heap-buffer-overflow";
    let first = named("crash-b567", "kestrike::a::first", overflow);
    let hung = named("timeout-dd50", "kestrike::b::hung", "libFuzzer: timeout");
    let crash = reported(OVERREAD, &[READ, "in kestrike::a::first /src/a.rs:606:22"]);
    assert_eq!(paired(&crash), [first.clone()].into());
    assert_eq!(paired(TIMEOUT), [hung.clone()].into());
    let both = format!("{TIMEOUT}{crash}");
    assert_eq!(paired(&both), [first.clone(), hung.clone()].into());
    let again = crash.replace("kestrike::a::first", "kestrike::c::third");
    assert_eq!(paired(&format!("{crash}{again}")), [first.clone()].into());

    let (unanswered, _) = TIMEOUT.split_once("==160851== ERROR").unwrap();
    assert_eq!(
        paired(&format!("{unanswered}{crash}")),
        [first.clone()].into()
    );
    let unreported = format!("{TIMEOUT}artifact_prefix='./'; Test unit written to ./crash-0000\n");
    assert_eq!(paired(&unreported), [hung].into());
    let behind = crash.replace("crash-b567", "timeout-b567");
    assert_eq!(paired(&behind), BTreeMap::new());
    let ahead = TIMEOUT.replace("timeout-dd50", "crash-dd50");
    assert_eq!(paired(&ahead), BTreeMap::new());
    let unit = crash.replace("MS: 0 ;", "ERROR: text of the unit\nMS: 0 ;");
    assert_eq!(paired(&unit), BTreeMap::new());
    let echoed = crash.replace("MS: 0 ;", "the unit holds ERROR: here\nMS: 0 ;");
    assert_eq!(paired(&echoed), [first.clone()].into());
    let (cut, _) = crash.split_once("\nBase64").unwrap();
    assert_eq!(paired(cut), BTreeMap::new());
    assert_eq!(paired(&format!("{cut}\n")), [first].into());
}

#[test]
fn a_claim_belongs_to_the_report_directly_behind_its_two_lines() {
    let claim = "faulted: complete violation fired=03 required=03, identity 0201";
    let judged = judged(claim, "/fuzz/runs/0/merge/first-failure.bundle", "crash-a");
    let unjudged = reported(OVERREAD, &[READ, "in kestrike::a::first /src/a.rs:606:22"]);
    let output = format!("{judged}MERGE-OUTER: attempt 2\n{unjudged}");
    let read: Vec<String> = paired(&output).into_keys().collect();
    assert_eq!(read, ["crash-a", "crash-b567"]);
    let claims = [("crash-a".to_owned(), claim.to_owned())];
    assert_eq!(claimed(&output), claims.into());
}

#[test]
fn a_function_ends_at_a_relative_source_position() {
    let first = Some("kestrike::a::first".to_owned());
    for position in ["src/a.rs:606:22", "../src/a.rs:606", "./a.rs:606:22"] {
        let frame = format!("in kestrike::a::first {position}");
        assert_eq!(placed(&[READ, &frame]), first, "{position}");
    }
    let aborted = [
        "in __pthread_kill_implementation ./nptl/pthread_kill.c:44:76",
        "in raise ../sysdeps/posix/raise.c:26:13",
        "in abort ./stdlib/abort.c:79:7",
        "in kestrike::a::first src/a.rs:606:22",
        "in __libc_start_call_main ../sysdeps/nptl/libc_start_call_main.h:58:16",
    ];
    let place = place(&reported("libFuzzer: deadly signal", &aborted));
    assert_eq!(place, first);
    for kept in [
        "<kestrike::a::A as kestrike::b::B>::first",
        "kestrike::a::first::{closure#0}",
        "kestrike::a::<impl kestrike::b::B for u8>::first",
    ] {
        let frame = format!("in {kept}");
        assert_eq!(placed(&[READ, &frame]).as_deref(), Some(kept));
    }
}

#[test]
fn a_method_of_a_pointer_a_slice_or_a_primitive_is_keyed_at_its_caller() {
    let one_input = "in kestrike::sim::fuzz::one_input /src/sim/fuzz.rs:313:19";
    let caller = Some("kestrike::a::first".to_owned());
    let copied = [
        "in __asan_memcpy (/worker+0x1c38f84) (BuildId: 5131c6ac)",
        "in core::ptr::copy_nonoverlapping::<u8> /rustc/library/core/src/ptr/mod.rs:554:14",
        "in <*const u8>::copy_to_nonoverlapping /rustc/library/core/src/ptr/const_ptr.rs:1234:18",
        "in <u8 as <[_]>::to_vec_in::ConvertVec>::to_vec::<alloc::alloc::Global> \
         /rustc/library/alloc/src/slice.rs:454:36",
        "in <[u8]>::to_vec_in::<alloc::alloc::Global> /rustc/library/alloc/src/slice.rs:400:16",
        "in <[u8]>::to_vec /rustc/library/alloc/src/slice.rs:376:14",
        "in kestrike::a::first /src/a.rs:261:64",
        one_input,
    ];
    assert_eq!(placed(&copied), caller, "a copy inside `<[u8]>::to_vec`");
    let written = [
        "in core::ptr::write::<u8> /rustc/library/core/src/ptr/mod.rs:1944:41",
        "in <*mut u8>::write /rustc/library/core/src/ptr/mut_ptr.rs:1402:18",
        "in kestrike::a::first /src/a.rs:307:41",
        one_input,
    ];
    assert_eq!(
        placed(&written),
        caller,
        "a write through `<*mut u8>::write`"
    );
    let added = [
        "in <usize>::overflowing_add /rustc/library/core/src/num/uint_macros.rs:2522:26",
        "in kestrike::a::first /src/a.rs:12:9",
        one_input,
    ];
    assert_eq!(placed(&added), caller, "a method of a primitive type");
    let dropped = [
        "in <*mut [[kestrike::net::fetch::Releases; 2]]>::drop_in_place \
         /rustc/library/core/src/ptr/mod.rs:804:1",
        "in kestrike::a::first /src/a.rs:40:1",
        one_input,
    ];
    assert_eq!(placed(&dropped), caller, "the drop glue of a slice");
    let traced = [
        "in void fuzzer::TracePC::HandleCmp<unsigned long>(unsigned long, unsigned long, unsigned \
         long) /cargo/libfuzzer/FuzzerTracePC.cpp:397:3",
        "in __sanitizer_cov_trace_const_cmp8 /cargo/libfuzzer/FuzzerTracePC.cpp:545:15",
        "in kestrike::a::first /src/a.rs:77:13",
        one_input,
    ];
    assert_eq!(placed(&traced), caller, "a template function of libFuzzer");
    let inherent = [
        "in <kestrike::net::auth::KeyRing>::tag /src/net/auth.rs:583:9",
        one_input,
    ];
    assert_eq!(
        placed(&inherent),
        Some("<kestrike::net::auth::KeyRing>::tag".to_owned()),
        "a method of the worker's own type stays the place"
    );
}

#[test]
fn a_trait_path_inside_a_library_method_s_types_and_a_hash_table_frame_are_passed() {
    let one_input = "in kestrike::sim::fuzz::one_input /src/sim/fuzz.rs:313:19";
    for caller in ["kestrike::a::first", "kestrike::b::second"] {
        let called = format!("in {caller} /src/a.rs:40:1");
        let argued = [
            "in <[u8]>::sort_by_key::<u8, <kestrike::S as kestrike::H>::key> \
             /rustc/library/alloc/src/slice.rs:290:9",
            &called,
            one_input,
        ];
        let nested = [
            "in <*mut <kestrike::S as kestrike::H>::handle::{closure#0}>::drop_in_place \
             /rustc/library/core/src/ptr/mod.rs:804:1",
            &called,
            one_input,
        ];
        let pointed = [
            "in <[fn(u8) -> u8]>::len /rustc/library/core/src/slice/mod.rs:137:5",
            &called,
            one_input,
        ];
        let hashed = [
            "in __rustc::__rust_alloc /src/instrument.rs:182:16",
            "in <hashbrown::raw::RawTableInner>::new_uninitialized::<alloc::alloc::Global> \
             /cargo/hashbrown/src/raw/mod.rs:1500:38",
            "in <u8 as hashbrown::Equivalent<u8>>::equivalent /cargo/hashbrown/src/lib.rs:170:9",
            "in <std::collections::hash::map::HashMap<u8, u8>>::insert \
             /rustc/library/std/src/collections/hash/map.rs:1203:9",
            &called,
            one_input,
        ];
        for frames in [&argued[..], &nested, &pointed, &hashed] {
            assert_eq!(placed(frames).as_deref(), Some(caller), "{}", frames[0]);
        }
    }
    for own in [
        "<[f32] as kestrike::c::Third>::third",
        "<kestrike::Key as hashbrown::Equivalent<kestrike::Key>>::equivalent",
    ] {
        let frame = format!("in {own} /src/c.rs:5:5");
        assert_eq!(placed(&[&frame, one_input]).as_deref(), Some(own));
    }
}

#[test]
fn a_frame_of_open_brackets_is_read_in_one_pass() {
    let brackets = "[".repeat(4 << 20);
    assert_eq!(function(&brackets), brackets);
    let unclosed = "kestrike[5f0d".repeat(1 << 16);
    assert_eq!(function(&unclosed), unclosed);
}
