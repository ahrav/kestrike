//! The build derives the link plan from the install's static pkg-config
//! metadata, checks the SPDK release against the installed header, checks
//! the environment archive's symbols for evidence that initialization bypasses
//! SPDK's log and for `sigbus_range_add`, which the `SIGBUS` chaining patch
//! defines, and checks the disassembly of the ENA driver for a branch on a
//! 64-bit zero test in each of its two queue release functions and for the
//! `-EINVAL` that `ena_copy_customer_metrics` returns. The build rejects the
//! install if the NVMe archive contains an undefined reference to
//! `nvme_ctrlr_cmd_doorbell_buffer_config`, and requires that archive to
//! define `spdk_nvme_kept_ctrlr_count`. It reads the ENA driver
//! archive's symbols for the three marks that patches of the driver define.
//!
//! The plan links every SPDK and DPDK archive whole, from libdpdk's libdir,
//! in the order the metadata reports, and links only system libraries
//! dynamically, because the NVMe PCIe transport, the PCI bus, the ENA PMD and
//! the ring mempool handlers register from constructors that a plain static
//! link drops without a link error. Every refusal is an `Err` that names
//! the token, archive or header field it refuses, or states that the
//! metadata holds no archive in a whole-archive scope.

use std::collections::BTreeSet;
use std::path::Path;
use std::string::{String, ToString};
use std::vec::Vec;

/// The SPDK release the checked-in bindings were generated from, as the
/// major, minor and patch fields of `spdk/version.h`.
pub const SPDK_VERSION: [&str; 3] = ["25", "5", "1"];

/// The two SPDK modules whose library search paths the build asks `pkg-config` for, in the order
/// [`Answers::module_dirs`] holds them: the last two queries of `answer::BUILD`.
pub const SPDK_MODULES: [&str; 2] = ["spdk_nvme", "spdk_env_dpdk"];

/// What the build uses of the answers to the eight queries of `answer::BUILD`, each as the words
/// the reader of `pkg-config`'s answers gave: a word holds the bytes 0x21 to 0x7E without the
/// backslash, so no field holds white space, an escape or a byte above ASCII.
#[derive(Debug, PartialEq, Eq)]
pub struct Answers {
    /// libdpdk's library directory.
    pub libdir: String,
    /// The include root: the value `native/install.sh record` compares with the install's flags
    /// and with its prefix.
    pub includedir: String,
    /// The `prefix` variable of libdpdk's metadata, which `select::digest_words` and
    /// `select::record_directory` read.
    pub prefix: String,
    /// The install's compile flags.
    pub cflags: Vec<String>,
    /// SPDK's static libraries.
    pub spdk_libs: Vec<String>,
    /// libdpdk's static libraries, which `select::sanitizer` and [`link_plan`] read.
    pub dpdk_libs: Vec<String>,
    /// The library search paths of each of [`SPDK_MODULES`].
    pub module_dirs: [Vec<String>; SPDK_MODULES.len()],
}

/// The values the build uses of what the eight queries of `answer::BUILD` gave, in their order:
/// `asked` holds each query's checked words, or its refusal. The reader gives a query of one
/// value exactly one word, which is the library directory, the include root and the prefix, and
/// the first two open with a slash; the
/// flags, the libraries and the search paths are the words of their answers. Every holder of the
/// build reads these words and splits no answer.
///
/// # Errors
///
/// The refusal of the first query, in the order of `answer::BUILD`, that the reader refused.
pub fn answers(asked: [Result<Vec<String>, String>; 8]) -> Result<Answers, String> {
    let [
        libdir,
        includedir,
        prefix,
        cflags,
        spdk_libs,
        dpdk_libs,
        nvme_dirs,
        env_dirs,
    ] = asked;
    Ok(Answers {
        libdir: libdir?.concat(),
        includedir: includedir?.concat(),
        prefix: prefix?.concat(),
        cflags: cflags?,
        spdk_libs: spdk_libs?,
        dpdk_libs: dpdk_libs?,
        module_dirs: [nvme_dirs?, env_dirs?],
    })
}

/// Refuses an install one of whose [`SPDK_MODULES`] does not name `libdir`,
/// libdpdk's, among its library search paths `module_dirs`: the plan links
/// every archive from that one directory. A search path is a word that opens
/// with `-L`, compared with `libdir` as a path.
///
/// # Errors
///
/// The first module, in the order of [`SPDK_MODULES`], whose search paths do
/// not name `libdir`.
pub fn modules_link_from(
    libdir: &Path,
    module_dirs: &[Vec<String>; SPDK_MODULES.len()],
) -> Result<(), String> {
    for (module, dirs) in SPDK_MODULES.iter().zip(module_dirs) {
        if !dirs
            .iter()
            .any(|dir| dir.strip_prefix("-L").map(Path::new) == Some(libdir))
        {
            return Err(std::format!(
                "{module} does not link from libdpdk's libdir {}",
                libdir.display()
            ));
        }
    }
    Ok(())
}

/// The archives and system libraries of the final link, in reported order.
#[derive(Debug, PartialEq, Eq)]
pub struct LinkPlan {
    /// SPDK and DPDK archives, linked whole.
    pub archives: Vec<String>,
    /// The other archives the metadata names by path, such as ISA-L's,
    /// linked plainly. An SPDK or DPDK archive named by path is in
    /// `archives`.
    pub bundled: Vec<String>,
    pub system: Vec<String>,
}

/// SPDK archives come from SPDK's static libraries `spdk` and DPDK archives
/// from the whole-archive scope of libdpdk's static libraries `dpdk`, each
/// as the words of its answer. A DPDK
/// library SPDK names outside that scope, or a DPDK library offered for
/// dynamic linking, would bring a second DPDK copy into the link, so the plan
/// names each DPDK library once, as a static archive from the install's
/// `libdir`. Any other archive the metadata names by absolute path, such as
/// ISA-L's, links plainly from the same libdir, by its file name. Under
/// `sanitizer`, the `asan` system library an ASan install's metadata names
/// is left out: the Rust sanitizer runtime the final link carries supplies
/// it, and a second runtime would conflict with it. The build selects its
/// sanitizer from the words of `dpdk` that this plan reads, so a `-lasan`
/// among them stands under a sanitizer in every plan of the build; an
/// `-lasan` that SPDK's libraries alone name links as a system library.
///
/// # Errors
///
/// Refuses a token in the whole-archive scope other than a search path or a
/// `-l:lib<name>.a` archive of a library name, metadata that holds no
/// archive in a whole-archive scope, whether the scope is absent or holds
/// search paths alone, a token [`classify`] does not recognize, a DPDK
/// library outside the scope, and an archive of the plan that is not a file
/// in `libdir`.
pub fn link_plan(
    spdk: &[String],
    dpdk: &[String],
    libdir: &Path,
    sanitizer: Option<&str>,
) -> Result<LinkPlan, String> {
    let mut dpdk_archives = Vec::new();
    let mut outside = Vec::new();
    let mut whole = false;
    for token in dpdk.iter().map(String::as_str) {
        match token {
            "-Wl,--whole-archive" => whole = true,
            "-Wl,--no-whole-archive" => whole = false,
            _ if whole && token.starts_with("-L") => {}
            _ if whole => match token
                .strip_prefix("-l:lib")
                .and_then(|t| t.strip_suffix(".a"))
            {
                Some(archive) if is_library_name(archive) => {
                    dpdk_archives.push(archive.to_string());
                }
                _ => {
                    return Err(std::format!(
                        "libdpdk's whole-archive scope holds {token}, not a search path or a -l:lib<name>.a archive whose name holds ASCII letters, digits and underscores alone"
                    ));
                }
            },
            _ => outside.push(token),
        }
    }
    if dpdk_archives.is_empty() {
        return Err(
            "libdpdk's static metadata holds no archive in a whole-archive scope".to_string(),
        );
    }
    let mut archives = Vec::new();
    let mut bundled = Vec::new();
    let mut system = Vec::new();
    for token in spdk.iter().map(String::as_str).chain(outside) {
        match classify(token)? {
            Token::Ignored => {}
            Token::Spdk(lib) => archives.push(lib.to_string()),
            Token::Bundled(lib) => bundled.push(lib.to_string()),
            Token::Dpdk(lib) if dpdk_archives.iter().any(|a| a == lib) => {}
            Token::Dpdk(lib) => {
                return Err(std::format!(
                    "{lib} is outside libdpdk's static whole-archive scope"
                ));
            }
            Token::System(lib) => system.push(lib.to_string()),
        }
    }
    archives.extend(dpdk_archives);
    for archive in archives.iter().chain(&bundled) {
        let file = libdir.join(std::format!("lib{archive}.a"));
        if !file.is_file() {
            return Err(std::format!("missing static archive {}", file.display()));
        }
    }
    let mut seen = BTreeSet::new();
    system.retain(|lib| seen.insert(lib.clone()));
    if sanitizer.is_some() {
        system.retain(|lib| lib != "asan");
    }
    Ok(LinkPlan {
        archives,
        bundled,
        system,
    })
}

/// One metadata token outside libdpdk's whole-archive scope.
enum Token<'a> {
    /// A flag the Rust link already provides or the static link makes moot.
    Ignored,
    Spdk(&'a str),
    /// A DPDK library, which must already be one of the scope's archives.
    Dpdk(&'a str),
    /// A static archive other than an SPDK or DPDK one, named by its
    /// absolute path.
    Bundled(&'a str),
    System(&'a str),
}

/// Classifies a token, refusing any the plan does not recognize.
///
/// The plan resolves archive names against libdpdk's `libdir`. A `-L` entry
/// classifies as [`Token::Ignored`]: SPDK's entries also name its build tree. The Rust link supplies
/// `-lpthread` and `--as-needed`, and the binary resolves every DPDK symbol
/// statically, so the plan ignores `-pthread`, `--as-needed` and
/// `--export-dynamic`. Every other token names one library, as `-l<name>` or
/// as the absolute path of `lib<name>.a`, and the name passes
/// [`is_library_name`] in either spelling. An SPDK or DPDK library
/// classifies by its name alone, so one named by path links whole or meets
/// the second-copy refusal like the same library named by `-l`. Any other
/// library is a bundled archive when named by path and a system library
/// when named by `-l`. The plan checks a file in `libdir` for each archive
/// and for each bundled archive; a system library is a name alone, so an
/// archive of the install that the metadata names by `-l` gets no file
/// check here; the build script stages a copy of one that stands in the
/// library directory where it hands on the install's digest, and with no
/// measure of the lane it names the install's prefix as a rerun input.
fn classify(token: &str) -> Result<Token<'_>, String> {
    let (lib, by_path) = match token {
        "-pthread" | "-Wl,--as-needed" | "-Wl,--export-dynamic" => return Ok(Token::Ignored),
        _ if token.starts_with("-L") => return Ok(Token::Ignored),
        _ if token.starts_with('/') => (
            token
                .rsplit_once('/')
                .and_then(|(_, file)| file.strip_prefix("lib")?.strip_suffix(".a")),
            true,
        ),
        _ => (token.strip_prefix("-l"), false),
    };
    let lib = lib
        .filter(|lib| is_library_name(lib))
        .ok_or_else(|| std::format!("unrecognized pkg-config link token {token}"))?;
    Ok(if lib.starts_with("spdk_") {
        Token::Spdk(lib)
    } else if lib.starts_with("rte_") {
        Token::Dpdk(lib)
    } else if by_path {
        Token::Bundled(lib)
    } else {
        Token::System(lib)
    })
}

/// Whether `name` is a library name the plan places in a file name or a link
/// directive: ASCII letters, digits and underscores, at least one.
fn is_library_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Checks that `text`, the installed `spdk/version.h` at `header`, defines
/// the major, minor and patch fields of [`SPDK_VERSION`]. SPDK's pkg-config
/// versions are library ABI versions, so the release is read from the
/// header.
///
/// # Errors
///
/// Names the header and the fields it declares when any differs or is
/// absent.
pub fn check_spdk_version(header: &Path, text: &str) -> Result<(), String> {
    let field = |name: &str| {
        text.lines()
            .find_map(|line| {
                let mut words = line.strip_prefix("#define ")?.split_whitespace();
                // A longer identifier that begins with `name` is another macro.
                if words.next()? != name {
                    return None;
                }
                words.next()
            })
            .unwrap_or("")
    };
    let found = [
        field("SPDK_VERSION_MAJOR"),
        field("SPDK_VERSION_MINOR"),
        field("SPDK_VERSION_PATCH"),
    ];
    if found != SPDK_VERSION {
        return Err(std::format!(
            "{} declares SPDK {found:?}, expected {SPDK_VERSION:?}",
            header.display()
        ));
    }
    Ok(())
}

/// A thin archive stores member paths, so relocating the archive can break relative paths.
///
/// # Errors
///
/// If `opening` differs from `b"!<arch>\n"`, the error reports `archive` and renders `opening` as lossy UTF-8.
pub fn check_archive_members(archive: &Path, opening: &[u8]) -> Result<(), String> {
    if opening == b"!<arch>\n" {
        return Ok(());
    }
    Err(std::format!(
        "{} opens with {:?}, not the `!<arch>` magic of an archive that holds its members; the \
         build links a copy of each archive, so it refuses a thin archive",
        archive.display(),
        String::from_utf8_lossy(opening)
    ))
}

/// The link name of the build script's checked copy of the install's archive
/// `lib<archive>.a`.
pub fn checked_name(archive: &str) -> String {
    std::format!("spdk_sys_checked_{archive}")
}

/// Checks `symbols`, the `nm --format=posix` listing of the install's
/// `libspdk_env_dpdk.a` at `archive`, member by member. The check requires
/// at least one member with a `T` record for `spdk_env_init`, and it rejects
/// the archive if any such member has an `ERR_print_errors_fp` record with a
/// type field: in SPDK's environment init that call writes OpenSSL's error
/// queue outside SPDK's log.
///
/// # Errors
///
/// Each error names `archive` and the rejected or missing symbol.
pub fn check_env_init_log(archive: &Path, symbols: &str) -> Result<(), String> {
    let mut init: Option<(&str, bool)> = None;
    let (mut member, mut defines, mut names) = ("", false, false);
    for record in symbols.lines().chain(core::iter::once("]:")) {
        if let Some(header) = record.strip_suffix("]:") {
            if defines {
                init = match init {
                    Some((_, true)) => init,
                    _ => Some((member, names)),
                };
            }
            let name = header.rsplit_once('[').map_or(header, |(_, name)| name);
            (member, defines, names) = (name, false, false);
            continue;
        }
        let mut fields = record.split_whitespace();
        match (fields.next(), fields.next()) {
            (Some("spdk_env_init"), Some("T")) => defines = true,
            (Some("ERR_print_errors_fp"), Some(_)) => names = true,
            _ => {}
        }
    }
    match init {
        None => Err(std::format!(
            "{} defines no spdk_env_init",
            archive.display()
        )),
        Some((member, true)) => Err(std::format!(
            "{}'s member {member} defines spdk_env_init and names ERR_print_errors_fp, so the init \
             writes OpenSSL's errors past SPDK's log; {ANOTHER_INSTALL}",
            archive.display()
        )),
        Some((_, false)) => Ok(()),
    }
}

/// The archive of the ENA driver, by the name the link plan holds it under.
pub const ENA_ARCHIVE: &str = "rte_net_ena";

/// The symbol a patch of `native/patches` defines in the ENA driver's object beside the driver's
/// two reads of extended statistics, `ena_xstats_get` and `ena_xstats_get_by_id`. An object built
/// from that patch returns the error of a failed admin command from both reads and reads no value
/// the command did not write. The reads are static functions that keep their names, so the mark
/// is what tells the driver of this patch set from an earlier one in an archive's symbol table.
/// It is a convention of the patch set and vouches for no object that defines the name by other
/// means. A later change of the patched reads, or of the two copies they call, renames the mark,
/// in the patch and here: an install built from the earlier text then reads as unmarked.
pub const ENA_STATISTICS_MARK: &str = "ena_xstats_return_failed_command";

/// The symbol a patch of `native/patches` defines in the ENA driver's object beside the reset
/// of the driver's failed probe. An object built from that patch resets the device ahead of each
/// free of memory whose address the device holds on a probe's error paths, and frees none of
/// that memory behind a reset that did not complete. The patched functions are static or keep
/// their names, so the mark is what tells such a driver from an earlier one in an archive's
/// symbol table. It is a convention of the patch set, as [`ENA_STATISTICS_MARK`] is, and a later
/// change of the probe's error paths renames it, in the patch and here.
pub const ENA_PROBE_MARK: &str = "ena_probe_reset_before_free";

/// A patch in `native/patches` defines this symbol in the ENA driver object.
pub const ENA_START_MARK: &str = "ena_start_and_stop_keep_held_queues";

/// Whether `symbols`, an `nm --format=posix` listing, holds
/// a record that defines `mark`: the name alone in the first field,
/// with the type of a symbol a member defines. `U` is a member's reference to a symbol it does
/// not define, and `w` and `v` are its weak references to one, which no member need define.
pub fn ena_marked(symbols: &str, mark: &str) -> bool {
    symbols.lines().any(|record| {
        let mut fields = record.split_whitespace();
        fields.next() == Some(mark)
            && fields
                .next()
                .is_some_and(|kind| !["U", "w", "v"].contains(&kind))
    })
}

/// `EAL_ARCHIVE` identifies `librte_eal.a`.
pub const EAL_ARCHIVE: &str = "rte_eal";

/// `0011-eal-hold-each-page-ahead-of-its-frame-read.patch` defines
/// `eal_memalloc_set_page_hold` in `librte_eal.a`.
pub const PAGE_HOLD: &str = "eal_memalloc_set_page_hold";

/// The symbol that `0013-config-find-no-optional-library-of-the-build-host.patch` defines in
/// `librte_eal.a`, in a member that every target of the controlled build compiles. The patch
/// changes what DPDK's configuration is given, which the archives of a build host that holds
/// none of the five libraries do not show, and no code reads the symbol: it is what tells an
/// archive built from a tree the patch was applied to from an earlier one. It shows that the
/// patch was applied, and no more: it is a convention of the patch set, as
/// [`ENA_STATISTICS_MARK`] is, and a change of the patch's lookups renames it, in the patch
/// and here.
pub const LOOKUPS_MARK: &str = "eal_config_finds_no_optional_library";

/// Each row of `MARKED_PATCHES` is a patch file of `native/patches`, an archive, and the symbol
/// that the patch defines in a member of that archive.
pub const MARKED_PATCHES: [(&str, &str, &str); 5] = [
    (
        "0008-ena-return-failed-statistics-command.patch",
        ENA_ARCHIVE,
        ENA_STATISTICS_MARK,
    ),
    (
        "0009-ena-reset-before-freeing-admin-queues.patch",
        ENA_ARCHIVE,
        ENA_PROBE_MARK,
    ),
    (
        "0010-ena-keep-queues-of-a-failed-start.patch",
        ENA_ARCHIVE,
        ENA_START_MARK,
    ),
    (
        "0011-eal-hold-each-page-ahead-of-its-frame-read.patch",
        EAL_ARCHIVE,
        PAGE_HOLD,
    ),
    (
        "0013-config-find-no-optional-library-of-the-build-host.patch",
        EAL_ARCHIVE,
        LOOKUPS_MARK,
    ),
];

/// `listings` pairs an archive's name with its `nm --format=posix` listing. A row of
/// [`MARKED_PATCHES`] whose archive has no listing counts as absent.
pub fn absent_patches(listings: &[(&str, &str)]) -> Vec<&'static str> {
    let defined = |archive: &str, symbol: &str| {
        let defines =
            |(listed, symbols): &(&str, &str)| *listed == archive && ena_marked(symbols, symbol);
        listings.iter().any(defines)
    };
    let absent = |(_, archive, symbol): &&(&str, &str, &str)| !defined(archive, symbol);
    let patch = |(patch, _, _): &(&'static str, &str, &str)| *patch;
    MARKED_PATCHES.iter().filter(absent).map(patch).collect()
}

/// The remedy `rebuilt`, for a check that is handed no prefix, as the checks of the patches `0001`,
/// `0002` and `0003` are: the same sentence, with the prefix of the refused install named in words
/// where `rebuilt` gives its path.
pub const ANOTHER_INSTALL: &str = "build the install again from this checkout with \
                                   crates/spdk-sys/native/install.sh build PREFIX, where PREFIX is \
                                   another absolute path than the prefix of the refused install, \
                                   absent or an empty directory, since the script overwrites no \
                                   prefix that is not empty, and set SPDK_PKG_CONFIG_PATH to \
                                   PREFIX/lib/pkgconfig; repeat each option of the refused \
                                   install's own build that names no destination, --enable-asan \
                                   and --target-arch where it took them, since a build without \
                                   them gives an install of another kind; the destination goes \
                                   as the positional PREFIX alone";

/// Cargo's `PROFILE` value for the profile `dev` and for each profile that inherits `dev`.
const DEBUG: &str = "debug";

/// `absent` lists missing patch files. For a nonempty `absent`, only a build-script `PROFILE`
/// of [`DEBUG`] yields `Ok`. The line ends with `rebuilt`, the remedy of the checks of the
/// patches `0004` to `0007` and `0012`: a build from this checkout into another prefix, with
/// the options of the refused install's own build that name no destination.
pub fn lacking(absent: &[&str], profile: &str, prefix: &str) -> Result<Option<String>, String> {
    if absent.is_empty() {
        return Ok(None);
    }
    let line = std::format!(
        "the install under {prefix} lacks {} of this checkout's native/patches; a release build \
         stops on an absent patch and a debug build goes on; {}",
        absent.join(", "),
        rebuilt(prefix)
    );
    match profile {
        DEBUG => Ok(Some(line)),
        _ => Err(line),
    }
}

/// The patch file that defines `sigbus_range_add` in SPDK's environment layer.
pub const SIGBUS_CHAIN_PATCH: &str = "0005-env-dpdk-chain-sigbus-outside-mapped-bars.patch";

pub fn check_sigbus_chain(archive: &Path, prefix: &[u8], symbols: &str) -> Result<(), String> {
    let lacking = (
        "sigbus_range_add",
        SIGBUS_CHAIN_PATCH,
        "its SIGBUS handler returns to a fault outside every mapped BAR",
    );
    defined(archive, prefix, symbols, lacking)
}

/// The patch file that defines `spdk_nvme_kept_ctrlr_count` in SPDK's NVMe library.
pub const KEPT_CONTROLLER_PATCH: &str = "0007-nvme-keep-what-a-controller-holds.patch";

/// `symbols` is the `nm --format=posix` listing for `libspdk_nvme.a` at `archive`.
pub fn check_kept_controllers(archive: &Path, prefix: &[u8], symbols: &str) -> Result<(), String> {
    let lacking = (
        "spdk_nvme_kept_ctrlr_count",
        KEPT_CONTROLLER_PATCH,
        "a connect that fails frees its admin queue rings while the controller is enabled",
    );
    defined(archive, prefix, symbols, lacking)
}

/// The patch file that defines `spdk_nvme_qpair_reap_completions` in SPDK's NVMe library.
pub const REAP_PATCH: &str = "0012-nvme-reap-completions-with-no-submission-doorbell.patch";

/// `symbols` is the `nm --format=posix` listing for `libspdk_nvme.a` at `archive`.
pub fn check_reap_completions(archive: &Path, prefix: &[u8], symbols: &str) -> Result<(), String> {
    let lacking = (
        "spdk_nvme_qpair_reap_completions",
        REAP_PATCH,
        "the completion poll that leaves delayed submissions unrung",
    );
    defined(archive, prefix, symbols, lacking)
}

fn defined(
    archive: &Path,
    prefix: &[u8],
    symbols: &str,
    (symbol, patch, consequence): (&str, &str, &str),
) -> Result<(), String> {
    let defined = symbols.lines().any(|record| {
        let mut fields = record.split_whitespace();
        (fields.next(), fields.next()) == (Some(symbol), Some("T"))
    });
    if defined {
        return Ok(());
    }
    let prefix = shown(prefix);
    Err(std::format!(
        "{} defines no {symbol}, so the install under {prefix} lacks \
         crates/spdk-sys/native/patches/{patch} and {consequence}; {}",
        archive.display(),
        rebuilt(&prefix)
    ))
}

/// The patch file that removes the NVMe library's call of `nvme_ctrlr_cmd_doorbell_buffer_config`.
pub const DOORBELL_PATCH: &str = "0006-nvme-ask-for-no-doorbell-buffers.patch";

const DOORBELL_SENDER: &str = "nvme_ctrlr_cmd_doorbell_buffer_config";
/// The completion callback of the pinned library's Doorbell Buffer Config request, a local symbol
/// of the member that calls the sender.
const DOORBELL_CALLBACK: &str = "nvme_ctrlr_set_doorbell_buffer_config_done";

/// The check rejects the install if `symbols`, the `nm --format=posix` listing for
/// `libspdk_nvme.a` at `archive`, contains an undefined reference to
/// `nvme_ctrlr_cmd_doorbell_buffer_config` or a record for the request's completion callback. A
/// member that holds both the sender and its caller defines the sender (`T`); the callback's
/// local symbol (`t`) identifies the caller.
pub fn check_doorbell_request(archive: &Path, prefix: &[u8], symbols: &str) -> Result<(), String> {
    let (mut defined, mut called, mut answered) = (false, false, false);
    for record in symbols.lines() {
        let mut fields = record.split_whitespace();
        match (fields.next(), fields.next()) {
            (Some(DOORBELL_SENDER), Some("T")) => defined = true,
            (Some(DOORBELL_SENDER), Some("U")) => called = true,
            (Some(DOORBELL_CALLBACK), Some(_)) => answered = true,
            _ => {}
        }
    }
    let request = if called {
        std::format!("calls {DOORBELL_SENDER}")
    } else if answered {
        std::format!("defines {DOORBELL_CALLBACK}")
    } else if defined {
        return Ok(());
    } else {
        return Err(std::format!(
            "{} defines no {DOORBELL_SENDER}",
            archive.display()
        ));
    };
    let prefix = shown(prefix);
    Err(std::format!(
        "{} {request}, so the install under {prefix} lacks \
         crates/spdk-sys/native/patches/{DOORBELL_PATCH} and its attach gives a controller that \
         offers Doorbell Buffer Config two pages that a disconnect or a detach frees while the \
         controller is enabled; {}",
        archive.display(),
        rebuilt(&prefix)
    ))
}

fn shown(prefix: &[u8]) -> String {
    let prefix = String::from_utf8_lossy(prefix);
    prefix.trim_end_matches('\n').to_string()
}

/// The remedy that ends the refusal of an install under `prefix` that lacks a patch.
/// `install.sh build` takes a prefix that is absent or empty and overwrites no other, and the
/// check that refuses reads no entry of `prefix`, so the remedy names a build into another
/// prefix, states that rule, and names the variable through which the crate's build reads the
/// new one. The build named bare gives a native install of no sanitizer, and the check reads no
/// option of the build that made the install, so the remedy asks in words for each option that
/// names no destination and names the two that choose the install's record. `build` refuses a
/// `--prefix` and a `--libdir` option, so the destination goes as PREFIX alone.
fn rebuilt(prefix: &str) -> String {
    std::format!(
        "build the install again from this checkout with crates/spdk-sys/native/install.sh build \
         PREFIX, where PREFIX is another absolute path than {prefix}, absent or an empty \
         directory, since the script overwrites no prefix that is not empty, and set \
         SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused \
         install's own build that names no destination, --enable-asan and --target-arch where \
         it took them, since a build without them gives an install of another kind; the \
         destination goes as the positional PREFIX alone"
    )
}

/// Checks `listing`, the `objdump --disassemble --no-show-raw-insn` listing
/// of the install's `librte_net_ena.a` at `archive`. The listing must hold at
/// least one body of `ena_rx_queue_release` and of `ena_tx_queue_release`,
/// and each body must contain a sequence that [`branches_on_zero`] matches. A
/// match is evidence of the `if (!ring) return;` guard of
/// `native/patches/0002-ena-skip-null-queue-release.patch`.
///
/// # Errors
///
/// Each error names `archive` and the affected function.
pub fn check_ena_queue_release(archive: &Path, listing: &str) -> Result<(), String> {
    for function in ["ena_rx_queue_release", "ena_tx_queue_release"] {
        let opening = std::format!(" <{function}>:");
        let mut bodies = 0_usize;
        let mut lines = listing.lines();
        while let Some(line) = lines.next() {
            if !line.ends_with(&opening) {
                continue;
            }
            bodies += 1;
            let body: Vec<&str> = lines.by_ref().take_while(|line| !line.is_empty()).collect();
            let behind = body.iter().skip(1).chain(core::iter::once(&""));
            let mut pairs = body.iter().zip(behind);
            if !pairs.any(|(instruction, next)| branches_on_zero(instruction, next)) {
                return Err(std::format!(
                    "{}'s {function} holds no branch on a 64-bit zero test, the null test of a \
                     queue slot that 0002-ena-skip-null-queue-release.patch adds, so the close \
                     of a port that holds a null slot reads through a null pointer; \
                     {ANOTHER_INSTALL}",
                    archive.display()
                ));
            }
        }
        if bodies == 0 {
            return Err(std::format!("{} defines no {function}", archive.display()));
        }
    }
    Ok(())
}

/// The patch makes `ena_copy_customer_metrics` return `-EINVAL` when the metric count differs
/// from the count required by the capability.
pub const METRICS_COPY_PATCH: &str = "0004-ena-report-failed-metrics-copy.patch";

const METRICS_COPY: &str = "ena_copy_customer_metrics";

/// Checks `listing`, the `objdump --disassemble --no-show-raw-insn` listing
/// of the install's `librte_net_ena.a` at `archive`, for the `-EINVAL` that
/// `ena_copy_customer_metrics` returns under [`METRICS_COPY_PATCH`]. The
/// check accepts both `ena_copy_customer_metrics` and dot-suffixed labels
/// for compiler-generated parts of the function. At least one matching body
/// must contain an instruction that [`moves_einval`] matches. The pinned
/// function returns `void`.
///
/// # Errors
///
/// Each error names `archive` and `ena_copy_customer_metrics`.
pub fn check_ena_metrics_result(
    archive: &Path,
    prefix: &[u8],
    listing: &str,
) -> Result<(), String> {
    let mut bodies = 0_usize;
    let mut lines = listing.lines();
    while let Some(line) = lines.next() {
        let label = line
            .strip_suffix(">:")
            .and_then(|line| line.rsplit_once(" <"));
        let suffix = label.and_then(|(_, name)| name.strip_prefix(METRICS_COPY));
        if !suffix.is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.')) {
            continue;
        }
        bodies += 1;
        let mut body = lines.by_ref().take_while(|line| !line.is_empty());
        if body.any(moves_einval) {
            return Ok(());
        }
    }
    if bodies == 0 {
        return Err(std::format!(
            "{} defines no {METRICS_COPY}",
            archive.display()
        ));
    }
    let prefix = shown(prefix);
    Err(std::format!(
        "{}'s {METRICS_COPY} moves no -22 into a 32-bit register, the -EINVAL that \
         {METRICS_COPY_PATCH} returns for a count of metrics that is not the capability's, so \
         the install under {prefix} lacks crates/spdk-sys/native/patches/{METRICS_COPY_PATCH} \
         and a read of a metric by its ID behind a failed copy counts bytes of the stack as \
         the metric; {}",
        archive.display(),
        rebuilt(&prefix)
    ))
}

/// Whether `instruction`, a line of an `objdump --disassemble
/// --no-show-raw-insn` listing, moves -22, the value of `-EINVAL` on Linux,
/// as a 32-bit immediate:
///
/// - AArch64: `mov` of `#0xffffffea` into a `w` register.
/// - x86-64 in AT&T syntax: `mov` or `movl` of `$0xffffffea` into a register
///   or a memory operand.
fn moves_einval(instruction: &str) -> bool {
    let (mnemonic, operands) = decoded(instruction);
    let Some((first, second)) = operands.split_once(',') else {
        return false;
    };
    // GNU objdump prints `//` and the decimal value behind an AArch64 immediate.
    let second = second.split("//").next().unwrap_or_default().trim();
    let narrow = first.strip_prefix('w').is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    });
    match mnemonic {
        "mov" if narrow => second == "#0xffffffea",
        "mov" | "movl" => first == "$0xffffffea" && !second.is_empty(),
        _ => false,
    }
}

/// Whether `instruction` and `next`, two adjacent lines of an `objdump
/// --disassemble --no-show-raw-insn` listing, match one of these forms:
///
/// - AArch64: `cbz` or `cbnz` of an `x` register, or `cmp` of an `x`
///   register with `#0x0` when `next` is `b.eq` or `b.ne`.
/// - x86-64 in AT&T syntax, when `next` is `je` or `jne`: `test` of a 64-bit
///   register with itself, `cmp` of `$0x0` with a 64-bit register, or `cmpq`
///   of `$0x0` with a memory operand.
fn branches_on_zero(instruction: &str, next: &str) -> bool {
    let (mnemonic, operands) = decoded(instruction);
    let (branch, _) = decoded(next);
    let wide = |register: &str| {
        let name = register.strip_prefix("%r").unwrap_or_default();
        [
            "ax", "bx", "cx", "dx", "si", "di", "bp", "sp", "8", "9", "10", "11", "12", "13", "14",
            "15",
        ]
        .contains(&name)
    };
    let numbered = |register: &str| {
        let number = register.strip_prefix('x').unwrap_or_default();
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    };
    let (first, second) = match operands.split_once(',') {
        Some((first, second)) => (first.trim(), second.trim()),
        None => (operands, ""),
    };
    match mnemonic {
        "cbz" | "cbnz" => numbered(first),
        "cmp" if matches!(branch, "b.eq" | "b.ne") => numbered(first) && second == "#0x0",
        "test" if matches!(branch, "je" | "jne") => first == second && wide(first),
        "cmp" if matches!(branch, "je" | "jne") => first == "$0x0" && wide(second),
        "cmpq" if matches!(branch, "je" | "jne") => first == "$0x0" && !second.is_empty(),
        _ => false,
    }
}

/// The mnemonic and operands of `line`, an instruction line of an `objdump`
/// listing.
fn decoded(line: &str) -> (&str, &str) {
    let Some((address, instruction)) = line.split_once(':') else {
        return ("", "");
    };
    let address = address.trim();
    if address.is_empty() || !address.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return ("", "");
    }
    let instruction = instruction.trim();
    match instruction.split_once(char::is_whitespace) {
        Some((mnemonic, operands)) => (mnemonic, operands.trim()),
        None => (instruction, ""),
    }
}
