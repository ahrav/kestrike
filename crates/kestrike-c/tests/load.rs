//! The library that ships loads from a C program and holds the native layer.
//!
//! The cases take the library from [`shipped::library`], the release build
//! of this crate alone. The load case compiles `load/probe.c` twice with the
//! host's `cc`, as C11 with warnings as errors and a run path to the
//! library's directory: once linked against the library, which the loader
//! then maps at program start, and once with no library named, which loads
//! it through `dlopen`. It then reads the library's dynamic section through
//! `readelf -d` and its symbol table through `nm`. The control case plants a
//! defect for the constructors' check, for the dynamic section's check, for
//! the probe's count of its map and for the helper's reading of Cargo's
//! artifact messages, and shows that each then fails.
//!
//! The cases run where the cache crate links the native layer, on 64-bit
//! Linux, and need the native install, `cc`, `readelf` and `nm`. They have no
//! skip: a host without one of these fails them.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

mod shipped;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

/// What a probe prints where it loaded the library, read 1 from the version
/// call and found no shared SPDK or DPDK library in its map.
const LOADED: &str = "version 1\nmapped 0\n";

/// The opening of a shared SPDK or DPDK library's file name.
const SHARED_NATIVE: [&str; 2] = ["librte_", "libspdk_"];

/// The constructor that registers the ENA PMD.
const ENA_CONSTRUCTOR: &str = "pciinitfn_net_ena";

/// The constructors behind the four answers of the native layer's registry
/// query: they register the NVMe PCIe transport, the PCI bus, the ENA PMD
/// and the two ring mempool handlers. A link that drops one still succeeds,
/// and the component is then absent at run time.
const CONSTRUCTORS: [&str; 5] = [
    "_spdk_nvme_transport_register_pcie",
    "businitfn_pci",
    ENA_CONSTRUCTOR,
    "mp_hdlr_init_ops_sp_sc",
    "mp_hdlr_init_ops_mp_mc",
];

const EXPORTED: [&str; 1] = ["kestrike_version"];

/// Runs `command` to its end and returns its standard output.
///
/// # Panics
///
/// Panics, naming the command, where it does not start, exits other than 0,
/// with its standard error, or prints bytes that are no UTF-8.
fn output(command: &mut Command) -> String {
    let run = command
        .output()
        .unwrap_or_else(|error| panic!("{command:?} did not start: {error}"));
    assert!(
        run.status.success(),
        "{command:?} ended with {}: {}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8(run.stdout)
        .unwrap_or_else(|error| panic!("{command:?} printed no UTF-8: {error}"))
}

/// What `tool` prints for `library` under `flags`, in the C locale, whose
/// words the checks of a listing read.
fn listing(tool: &str, flags: &[&str], library: &Path) -> String {
    output(
        Command::new(tool)
            .args(flags)
            .arg(library)
            .env("LC_ALL", "C"),
    )
}

/// Claims a directory of the calling probe's own under the tests' temporary
/// directory: the first name of this process's id and a count that one
/// exclusive `create_dir` makes. Test processes that share a target
/// directory, and the cases of one process, so neither run nor replace each
/// other's probe, also where two of them hold one process id in two
/// namespaces.
fn own_dir() -> PathBuf {
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("load");
    fs::create_dir_all(&scratch).expect("the probes' directory is made");
    (0u32..)
        .map(|attempt| scratch.join(format!("{}-{attempt}", process::id())))
        .find(|claimed| match fs::create_dir(claimed) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
            Err(error) => panic!("{} could not be made: {error}", claimed.display()),
        })
        .expect("one of the names is free")
}

/// Compiles the probe as `name` with `mode`'s words behind the common ones
/// and returns what its run prints.
///
/// The run path names the library's directory, so the loader finds the
/// library there for a needed entry and for a `dlopen` by file name alike.
/// The loader reads `:` and `$` in a run path as its own syntax, so a
/// directory whose path holds either is refused. The probe runs with an
/// empty environment: Cargo gives a test process a library search path that
/// holds the workspace's own builds, which the loader would search ahead of
/// a run path. The binary stands in a directory of this call's own
/// ([`own_dir`]), which a run that passes removes.
fn probe(library: &Path, name: &str, mode: &[&str]) -> String {
    let directory = library.parent().expect("the library has a directory");
    assert!(
        directory
            .to_str()
            .is_some_and(|path| !path.contains([':', '$'])),
        "{} is no run path the loader reads as one directory",
        directory.display()
    );
    let own = own_dir();
    let binary = own.join(name);
    output(
        Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror"])
            .arg(shipped::crate_dir().join("tests/load/probe.c"))
            .arg("-o")
            .arg(&binary)
            .arg("-L")
            .arg(directory)
            .args(["-Xlinker", "-rpath", "-Xlinker"])
            .arg(directory)
            .args(mode),
    );
    let printed = output(Command::new(&binary).env_clear());
    fs::remove_dir_all(&own).expect("the probe's directory is removed");
    printed
}

/// The lines of `dynamic`, `readelf -d`'s listing of a shared object, that
/// no library with the native layer inside holds: a text relocation, as an
/// entry or as a flag, and a needed library that is a shared SPDK or DPDK
/// library.
fn foreign_entries(dynamic: &str) -> Vec<&str> {
    let shared = |line: &str| SHARED_NATIVE.iter().any(|name| line.contains(name));
    dynamic
        .lines()
        .filter(|line| line.contains("TEXTREL") || (line.contains("(NEEDED)") && shared(line)))
        .collect()
}

/// Checks that `symbols`, `nm`'s listing of an object, defines each of
/// [`CONSTRUCTORS`] in its text, as a line of an address, a type and that
/// name alone, and names the first it lacks otherwise.
fn constructors(symbols: &str) -> Result<(), String> {
    let defined = |name: &str| {
        symbols.lines().any(|line| {
            let mut fields = line.split_whitespace().skip(1);
            matches!(fields.next(), Some("t" | "T"))
                && fields.next() == Some(name)
                && fields.next().is_none()
        })
    };
    match CONSTRUCTORS.iter().find(|name| !defined(name)) {
        None => Ok(()),
        Some(name) => Err(format!("the listing holds no constructor {name}")),
    }
}

/// `exported` expects `nm -D --defined-only` output, where each symbol name
/// occupies the final field.
fn exported(symbols: &str) -> Vec<&str> {
    symbols
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .collect()
}

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod library {
    use super::{
        ENA_CONSTRUCTOR, EXPORTED, LOADED, SHARED_NATIVE, constructors, exported, foreign_entries,
        listing, probe, shipped,
    };

    /// The shipped library loads at program start and through `dlopen`,
    /// answers the version call with 1 both times while the process maps no
    /// shared SPDK or DPDK library, holds no text relocation, needs no shared
    /// SPDK or DPDK library and defines the five constructors. The check of
    /// a probe's output is one comparison with the closed form, ahead of any
    /// other reading of it.
    #[test]
    fn the_shipped_library_loads_both_ways_answers_version_1_and_holds_every_constructor() {
        let library = shipped::library();
        let linked = probe(library, "probe-linked", &["-lkestrike_c"]);
        assert_eq!(linked, LOADED, "the probe linked against the library");
        let opened = probe(library, "probe-dlopen", &["-DPROBE_DLOPEN", "-ldl"]);
        assert_eq!(opened, LOADED, "the probe that loads through dlopen");
        let dynamic = listing("readelf", &["-d"], library);
        assert!(
            dynamic.contains("(NEEDED)"),
            "readelf listed no needed library, so no dynamic section: {dynamic}"
        );
        assert_eq!(foreign_entries(&dynamic), Vec::<&str>::new());
        assert_eq!(constructors(&listing("nm", &[], library)), Ok(()));
        let defined = listing("nm", &["-D", "--defined-only"], library);
        assert_eq!(exported(&defined), EXPORTED);
        let hooked = "0000000000025f20 T kestrike_version\n\
                      00000000000e6a40 T pthread_create\n\
                      00000000000e6b90 T pthread_detach\n";
        let names = ["kestrike_version", "pthread_create", "pthread_detach"];
        assert_eq!(exported(hooked), names);
        assert_ne!(exported(hooked), EXPORTED);
    }

    /// Four checks fail on their planted defects. The symbol listing of the
    /// shipped library passes the constructors' check, and the same listing
    /// with the ENA constructor's line taken out fails it by that name, also
    /// where a line holds the name with a word behind it. A dynamic section
    /// with a text relocation, as an entry and as a flag, and a needed
    /// shared library of each kind, DPDK and SPDK, gives those four lines as
    /// foreign and leaves out its needed C library. A probe whose own file
    /// name opens with either library prefix finds that name in its map and
    /// prints a count other than 0 behind the version call's answer. The
    /// helper's reading of Cargo's artifact messages finds the library in a
    /// message that names it and in no other.
    #[test]
    fn control_each_check_fails_on_its_planted_defect() {
        let library = shipped::library();
        let symbols = listing("nm", &[], library);
        assert_eq!(constructors(&symbols), Ok(()));
        let without: String = symbols
            .lines()
            .filter(|line| line.split_whitespace().last() != Some(ENA_CONSTRUCTOR))
            .flat_map(|line| [line, "\n"])
            .collect();
        let refused = Err("the listing holds no constructor pciinitfn_net_ena".to_owned());
        assert_eq!(constructors(&without), refused);
        let trailed = format!("{without}0000000000000000 t {ENA_CONSTRUCTOR} helper\n");
        assert_eq!(constructors(&trailed), refused);

        let foreign = [
            " 0x0000000000000016 (TEXTREL)            0x0",
            " 0x000000000000001e (FLAGS)              TEXTREL BIND_NOW",
            " 0x0000000000000001 (NEEDED)             Shared library: [librte_eal.so.25]",
            " 0x0000000000000001 (NEEDED)             Shared library: [libspdk_nvme.so.15]",
        ];
        let needed = " 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]";
        let dynamic = [&foreign[..], &[needed]].concat().join("\n");
        assert_eq!(foreign_entries(&dynamic), foreign);

        for opening in SHARED_NATIVE {
            let named = probe(library, &format!("{opening}probe"), &["-lkestrike_c"]);
            let mapped = named
                .strip_prefix("version 1\nmapped ")
                .and_then(|count| count.trim_end().parse::<u32>().ok());
            assert!(
                mapped.is_some_and(|count| count > 0),
                "a probe whose file name opens with `{opening}` printed {named:?}"
            );
        }

        let named = format!(
            "{{\"reason\":\"compiler-artifact\",\"filenames\":[\"{}\"]}}",
            library.display()
        );
        assert!(shipped::names(&named, library));
        assert!(!shipped::names(
            &named.replace("compiler-artifact", "build-finished"),
            library
        ));
        assert!(!shipped::names(
            "{\"reason\":\"compiler-artifact\",\"filenames\":[]}",
            library
        ));
    }
}
