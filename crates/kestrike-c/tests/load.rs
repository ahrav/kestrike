//! The library that ships loads from a C program and holds the native layer.
//!
//! The cases take the library from [`shipped::library`], the release build
//! of this crate alone. The load case compiles `load/probe.c` twice with the
//! host's `cc`, as C11 with warnings as errors and a run path to the
//! library's directory: once linked against the library, which the loader
//! then maps at program start, and once with no library named, which loads
//! it through `dlopen`. It then reads the library's dynamic section through
//! `readelf -d`, its soname and its needed libraries among the entries, and
//! its symbol table through `nm`. The control case plants a
//! defect for the constructors' check, for the dynamic section's check, for
//! the soname's reading, for the reading of the needed libraries, for
//! the probe's count of its map and for the helper's reading of Cargo's
//! artifact messages, and shows that each then fails.
//!
//! The cases run where the cache crate links the native layer, on 64-bit
//! Linux, and need the native install, `cc`, `readelf` and `nm`. They have no
//! skip: a host without one of these fails them.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

mod shipped;

use std::path::Path;
use std::process::Command;

use shipped::output;

/// What a probe prints where it loaded the library, read 1 from the version
/// call and found no shared SPDK or DPDK library in its map.
const LOADED: &str = "version 1\nmapped 0\n";

/// The opening of a shared SPDK or DPDK library's file name.
const SHARED_NATIVE: [&str; 2] = ["librte_", "libspdk_"];

/// The shared objects that `docs/agents/c-interface.md` names as the
/// library's needs, beside the loader.
const LISTED_NEEDS: [&str; 7] = [
    "libuuid.so.1",
    "libssl.so.3",
    "libcrypto.so.3",
    "libm.so.6",
    "libnuma.so.1",
    "libgcc_s.so.1",
    "libc.so.6",
];

/// The opening of the loader's file name, whose rest differs by target.
const LOADER: &str = "ld-linux-";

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

/// Compiles the probe as `name` with `mode`'s words behind the common ones
/// and returns what its run prints, as [`shipped::program`] runs it.
fn probe(library: &Path, name: &str, mode: &[&str]) -> String {
    let mut compile = Command::new("cc");
    compile.args(["-std=c11", "-Wall", "-Wextra", "-Werror"]);
    compile.arg(shipped::crate_dir().join("tests/load/probe.c"));
    shipped::program(library, "load", name, &mut compile, mode)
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

/// The text between the first `[` of `line`, a line of `readelf -d`'s
/// listing, and the `]` that ends the line, and none where the line holds
/// no `[` or ends in no `]`.
fn bracketed(line: &str) -> Option<&str> {
    line.split_once('[')?.1.trim_end().strip_suffix(']')
}

/// The soname that `dynamic`, `readelf -d`'s listing of a shared object,
/// states: the name between the brackets of its `(SONAME)` line, and none
/// where the listing holds no such line. A linker that is given the
/// object's file records this name as the library a program needs, and the
/// file's own path where the object states none.
fn soname(dynamic: &str) -> Option<&str> {
    bracketed(dynamic.lines().find(|line| line.contains("(SONAME)"))?)
}

/// The needed libraries of `dynamic`, `readelf -d`'s listing of a shared
/// object, that the guide's list leaves out: the name of each `(NEEDED)`
/// line that is neither one of [`LISTED_NEEDS`] nor the loader's, and the
/// whole line where [`bracketed`] reads no name in it. A deployment reads
/// the guide's list for the libraries a host must hold, and the loader
/// stops a program on a host that lacks a needed library.
fn unlisted_needs(dynamic: &str) -> Vec<&str> {
    dynamic
        .lines()
        .filter(|line| line.contains("(NEEDED)"))
        .map(|line| bracketed(line).unwrap_or(line))
        .filter(|name| !LISTED_NEEDS.contains(name) && !name.starts_with(LOADER))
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

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod library {
    use super::{
        ENA_CONSTRUCTOR, LOADED, SHARED_NATIVE, constructors, foreign_entries, listing, probe,
        shipped, soname, unlisted_needs,
    };

    /// The shipped library loads at program start and through `dlopen`,
    /// answers the version call with 1 both times while the process maps no
    /// shared SPDK or DPDK library, holds no text relocation, needs no shared
    /// SPDK or DPDK library and no library the guide's list leaves out,
    /// states its own file name as its soname and
    /// defines the five constructors. The check of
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
        assert_eq!(unlisted_needs(&dynamic), Vec::<&str>::new());
        let file = library.file_name().and_then(|name| name.to_str());
        assert_eq!(soname(&dynamic), file, "the soname in: {dynamic}");
        assert_eq!(constructors(&listing("nm", &[], library)), Ok(()));
    }

    /// Six checks fail on their planted defects. The symbol listing of the
    /// shipped library passes the constructors' check, and the same listing
    /// with the ENA constructor's line taken out fails it by that name, also
    /// where a line holds the name with a word behind it. A dynamic section
    /// with a text relocation, as an entry and as a flag, and a needed
    /// shared library of each kind, DPDK and SPDK, gives those four lines as
    /// foreign and leaves out its needed C library. A dynamic section with no
    /// soname gives none, and one whose soname is another name gives that
    /// name. A dynamic section that needs the C library, the loader and one
    /// library more gives that one as unlisted, and a needed line with no
    /// bracketed name whole. A probe whose own file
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
        assert_eq!(soname(&dynamic), None);
        let named = " 0x000000000000000e (SONAME)             Library soname: [libplanted.so]";
        assert_eq!(
            soname(&format!("{dynamic}\n{named}")),
            Some("libplanted.so")
        );
        let loader =
            " 0x0000000000000001 (NEEDED)             Shared library: [ld-linux-aarch64.so.1]";
        let more = " 0x0000000000000001 (NEEDED)             Shared library: [libaio.so.1]";
        let open = " 0x0000000000000001 (NEEDED)             Shared library: [libaio.so.1";
        let needs = [needed, loader, more, open].join("\n");
        assert_eq!(unlisted_needs(&needs), ["libaio.so.1", open]);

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
