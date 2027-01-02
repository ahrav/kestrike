//! Raw bindings to SPDK v25.05.1 and its bundled DPDK 25.03.0.
//!
//! The crate declares the native calls and structures Kestrike's
//! storage driver, memory registration and packet transport need, and C
//! entry points (`spdk_sys_*`) for operations the native headers define as
//! macros, static inline functions or bitfields, plus the registry query,
//! the held log and
//! the layout table. It holds no safe wrappers: each image
//! cache module that calls a function owns the wrapper and its invariants.
//!
//! The build links every SPDK and DPDK archive statically with a scoped
//! `+whole-archive` modifier, so constructor-registered components (the NVMe
//! PCIe transport, the PCI bus, the ENA PMD and the ring mempool handlers)
//! stay in every binary that links this crate. [`spdk_sys_registry_query`]
//! reports which of them the live registries hold after environment
//! initialization.
//!
//! # Prerequisite install
//!
//! The build reads the install's static pkg-config metadata from
//! `SPDK_PKG_CONFIG_PATH`, default `/usr/local/lib/pkgconfig`, and fails,
//! naming this prerequisite, when the metadata, an archive, the pinned
//! version or the headers the bindings were generated from are missing or
//! differ; the headers differ where their digest, which this section states
//! below, is not the selected record's. The `cc` that `PATH` names must be GCC
//! for the build, for `native/install.sh record`, and so for the last step of
//! `native/install.sh build`, and for `regenerate.sh`: the header digest
//! reads GCC's form of a listing and refuses, by row L1 of the table in
//! `native/header-digest.sh`, a driver whose probe fails or answers otherwise
//! than GCC's does. The row proves no more of the driver. `CC` selects the
//! compiler of SPDK
//! alone and does not meet this. The pinned install is SPDK tag `v25.05.1` (commit
//! `44b23be7c35469bc0aba4b942c08c935125e2315`) with its `dpdk` submodule at
//! `cf36799c473a686fa14fde9af97f917a2125d3d5`. Build with
//! `crates/spdk-sys/native/install.sh build PREFIX`.
//! `build` runs `native-install` through `scripts/tool.sh`, so it needs
//! `rustup` with the pinned stable toolchain.
//! `docs/agents/tools.md` specifies the `PREFIX` requirements for `build`. For
//! a manual build,
//! check out the `dpdk`, `isa-l` and `isa-l-crypto` submodules of the SPDK
//! tree (`git submodule update --init dpdk isa-l isa-l-crypto`), apply each
//! patch of `crates/spdk-sys/native/patches/` in name order from the root of
//! that tree (`git apply PATCH`), and run:
//!
//! ```text
//! ./configure --prefix=/usr/local --without-shared --disable-tests --disable-unit-tests \
//!   --disable-examples --disable-apps --without-crypto --without-fuse --without-uring \
//!   --without-rdma --without-vhost --without-virtio --without-vfio-user --without-idxd \
//!   --without-iscsi-initiator --without-xnvme --without-nvme-cuse --without-ocf --without-fio \
//!   --without-usdt --without-avahi --without-golang --without-sma --without-daos --without-rbd \
//!   --without-ublk --without-aio-fsdev --without-fc --without-vtune
//! make DPDKBUILD_FLAGS=-Denable_driver_sdk=true DPDK_DRIVERS="bus bus/pci bus/vdev mempool/ring \
//!   net/ena power/acpi power/amd_pstate power/cppc power/intel_pstate power/intel_uncore power/kvm_vm"
//! sudo make install setup_cmd=true
//! ```
//!
//! With `setup_cmd=true` the install step of SPDK's `python/Makefile` runs
//! `true`, so `make install` starts no pip and installs no Python package.
//!
//! `DPDK_DRIVERS` adds the ENA PMD to SPDK's default DPDK driver set, and the
//! driver SDK installs `bus_pci_driver.h`, which the registry query reads.
//! Install a manual build into a prefix that no controlled build wrote, or
//! remove that build's `share/spdk-sys` ahead of the install: a manual
//! install leaves a build record that stands there in place. Where that
//! record holds `Archive: ` lines, they withhold the patch set where a
//! linked archive's copy is not the one its row states, under the
//! conditions that `INSTALL_PATCHES` states; a record with no such line is
//! read as the install's where the build's starter states no measure of
//! the archives, and gives no patch set where it states one.
//! The configuration targets the build host's CPU (`-march=native`); the
//! shims compile with the install's own pkg-config flags.
//!
//! The build checks the install for each of the thirteen patches of
//! `native/patches`. Eight of the checks stop the build where they fail, in
//! every profile. They use `nm --format=posix` for archive symbols and
//! `objdump --disassemble --no-show-raw-insn` for archive code:
//!
//! - `0001-nvme-skip-pci-uevent-listener.patch`: the build rejects
//!   `libspdk_nvme.a` if its symbol table lists `spdk_pci_event_listen`.
//! - `0002-ena-skip-null-queue-release.patch`: the code of
//!   `ena_rx_queue_release` and `ena_tx_queue_release` in
//!   `librte_net_ena.a`, each with a branch on a 64-bit zero test.
//! - `0003-env-dpdk-log-openssl-init-failures.patch`: the build rejects
//!   `libspdk_env_dpdk.a` if the member that defines `spdk_env_init` lists
//!   `ERR_print_errors_fp`.
//! - `0004-ena-report-failed-metrics-copy.patch`: the code of
//!   `ena_copy_customer_metrics` in `librte_net_ena.a`, with a move of -22,
//!   the value of `-EINVAL`, as a 32-bit immediate.
//! - `0005-env-dpdk-chain-sigbus-outside-mapped-bars.patch`: the symbols of
//!   `libspdk_env_dpdk.a`, with a definition of `sigbus_range_add`.
//! - `0006-nvme-ask-for-no-doorbell-buffers.patch`: the build rejects
//!   `libspdk_nvme.a` if its symbol table lists an undefined
//!   `nvme_ctrlr_cmd_doorbell_buffer_config` or
//!   `nvme_ctrlr_set_doorbell_buffer_config_done`.
//! - `0007-nvme-keep-what-a-controller-holds.patch`: the symbols of
//!   `libspdk_nvme.a`, with a definition of `spdk_nvme_kept_ctrlr_count`.
//! - `0012-nvme-reap-completions-with-no-submission-doorbell.patch`: the
//!   symbols of `libspdk_nvme.a`, with a definition of
//!   `spdk_nvme_qpair_reap_completions`.
//!
//! The other five checks each read a linked archive's symbols for the mark
//! that a patch defines, and Cargo's `PROFILE` decides what an absent mark
//! does: where `PROFILE` is `debug` the build goes on and prints one warning
//! that names each patch whose mark is absent, and for every other value it
//! stops with the same line. It reads the symbols of `librte_net_ena.a` for
//! the marks of `0008-ena-return-failed-statistics-command.patch` on the
//! driver's statistics reads, of
//! `0009-ena-reset-before-freeing-admin-queues.patch` on its failed probe
//! and of `0010-ena-keep-queues-of-a-failed-start.patch`:
//! [`ENA_STATISTICS_MARKED`], [`ENA_PROBE_MARKED`] and [`ENA_START_MARKED`]
//! state what it found. It reads the symbols of `librte_eal.a` for
//! `eal_memalloc_set_page_hold`, the mark of
//! `0011-eal-hold-each-page-ahead-of-its-frame-read.patch`, and for
//! `eal_config_finds_no_optional_library`, the mark of
//! `0013-config-find-no-optional-library-of-the-build-host.patch`; no
//! constant of the crate states either.
//!
//! The thirteenth patch changes
//! what DPDK's configuration is given. The configuration
//! looks for libfdt, libarchive, libbsd, jansson and libpcap on the build
//! host, and for each one it finds it writes a line into
//! `rte_build_config.h`, a header the digest below covers. Under the patch
//! it finds none of the five on any host, so an install built from the
//! patch set holds none of those lines. The install does not require the
//! five, and the patch leaves the archives of a build host that holds none
//! of them as they were but for its mark, a constant that no code reads,
//! in the member `eal_common_eal_common_config.c.o` of `librte_eal.a`.
//! On a host that holds one of two it changes what
//! is compiled: with libarchive the member `eal_unix_eal_firmware.c.o` of
//! `librte_eal.a`, which defines `rte_firmware_read`, reads a compressed
//! firmware file through that library, and under the patch it reads a
//! plain file alone; with libbsd each member that includes
//! `rte_string_fns.h` with `RTE_USE_LIBBSD` defined and calls `strlcpy`
//! or `strlcat` calls that library's, and under the patch the header's
//! own. The three members of `lib/telemetry` that call them undefine the
//! flag and call the header's own in either build. The two definitions
//! return alike below a source and a size of `INT_MAX` bytes and can
//! differ above it; the decision of 2027-01-02 on the patch's mark, under
//! `docs/decisions`, says what was compared and what was not.
//! The five DPDK drivers that call `rte_firmware_read` (`ml/cnxk`,
//! `net/bnx2x`, `net/intel/ice`, `net/nfp`, `net/qede`) are none of the
//! controlled build's, whose install holds the definition and no
//! reference to it. The header check refuses an
//! install that holds one against a record taken from an install with
//! none of the five lines, as each shipped record is. It is no check of
//! the patch itself: an install built without the patch on a host with
//! none of the five digests alike, and a record regenerated from an
//! install that holds such a line accepts that install. The patch's mark
//! is that check: it shows that the patch was applied to the tree the
//! archive was built from, and nothing of what the build host held. The configuration's
//! other lookups stand: the hosts of the install records hold libnuma with
//! `numaif.h`, `execinfo.h`, `linux/userfaultfd.h` and the pkg-config
//! metadata of OpenSSL, the records' headers hold the lines those write, and
//! `install.sh build` probes the host for each ahead of its clone and ends
//! there where a probe fails, by the probe's name and its program's words.
//!
//! `INSTALL_PATCHES` states what the install's build record says of its
//! patch set, where the build found a usable record. The build compares
//! that digest with nothing, and the digest binds no byte of a linked
//! archive: a manual install over a controlled build's prefix keeps that
//! build's record beside the archives the manual install wrote, and the
//! constant states that build's patch set there unless a clause of its own
//! text withholds it. The thirteen checks read the linked archives with or
//! without it. The build accepts a mismatch between `INSTALL_PATCHES` and
//! `COMMIT_PATCHES`.
//!
//! The prefix is the installer's choice, apart from the ones the build
//! refuses. One is a prefix whose include root `pkg-config` leaves out of
//! the flags, as it does `/usr/include`: the build refuses an install whose
//! flags do not open with its include root, and with that flag forced in,
//! the C library's headers under the root would enter the digest, which no
//! record holds. The other is a prefix outside the closed form in which the
//! build reads `pkg-config`'s answers, which the reader, the tools crate's
//! `src/tools/native_install/reader.rs`, states as a
//! table: an answer is at most 65,536 bytes, words of the bytes 0x21 to 0x7E
//! without the backslash, parted by spaces and ended by its one line feed,
//! a variable's answer is one word, and the answer of a directory variable,
//! the library directory and the include root, opens with a slash. The build
//! refuses every other answer by its query and the row, so an install stands
//! under a path of plain ASCII that holds no space.
//! pkgconf 1.8.0, the `pkg-config` this was
//! measured on, prints
//! a variable's value as the metadata file holds it, and in the flags it
//! writes a backslash ahead of a
//! control byte, of 0x7F, of each byte at or above 0x80 and of the
//! characters `[`, `]`, `&`, `%`, `;`, `{`, `}`, `!`, `*`, `?`, `<`, `>`,
//! `|` and the backquote. A prefix that holds `'` or `"` gives flags of no
//! word, which the module link check refuses, and one that holds a `#` or a
//! dollar sign is one the compiler's listing of the headers does not name as
//! it stands. The same form binds the path of the tree the install was
//! built in, which SPDK's libraries name: `install.sh build` builds in a
//! directory that `mktemp -d` makes under `TMPDIR`, and ends ahead of its
//! clone where that directory's path, as spelled or as resolved, holds a
//! byte outside `A-Za-z0-9/._+-`, bytes that lie inside the form; the tree
//! of a build made by hand is bound by the form alone.
//! The installed
//! `rte_build_config.h` names the prefix on one line, `RTE_EAL_PMD_PATH`, so
//! the build takes the header digest with each quoted path at the install's
//! prefix, the `prefix` variable of its libdpdk metadata, read at the prefix
//! of the record the install selects. An install whose headers differ from
//! that record's in their prefix alone has the record's digest and passes the
//! header check. The digest is the SHA-256 of the stream of each header's
//! name, a NUL byte and the header's bytes, in byte order of the names, with
//! no length of a header in it. The check holds an install to that stream and
//! claims no more: two sets of headers that give one stream pass alike.
//! The record's prefix is its include root without the final `/include`;
//! where the install's include root is another path than its prefix and
//! `/include`, or the record's does not end in `/include`, the build compares
//! the digest of the raw bytes. The replacement reads a path that a header
//! holds as a fixed literal as it reads the line that names the prefix, so a
//! prefix that is also the lead of such a path is not supported, for an
//! install or for a record: at the pinned release a prefix of `/dev` or
//! `/dev/vfio`, which `rte_vfio.h` names in four fixed strings, a prefix of
//! `/sys` or of a directory on the way to `/sys/module/vfio/parameters`,
//! which it names in a fifth, and an empty prefix, an install at the root,
//! whose prefix query answers no word and is refused there.
//! An install at such a prefix is refused against a record taken at another
//! prefix, since its fixed path is read at the record's prefix too. Against
//! a record taken at such a prefix, an install whose header holds that fixed
//! path under the install's own prefix has the record's digest and passes
//! the header check, although a fixed path changed.
//!
//! Where cpu0's `MIDR_EL1` reads implementer `0x41` and part `0xd84`
//! (Neoverse V3, Graviton5), `install.sh build` appends `-Dplatform=v2`,
//! DPDK's Neoverse V2 platform, to
//! `DPDKBUILD_FLAGS`. A manual build on Graviton5 passes make
//! `DPDKBUILD_FLAGS="-Denable_driver_sdk=true -Dplatform=v2"`. DPDK then
//! compiles for `-mcpu=neoverse-v2` and the install's flags name that core, as
//! on Graviton4. SPDK's own sources compile for `-march=native`.
//! On Graviton5, `install.sh build` uses the pinned `DPDKBUILD_FLAGS` when the
//! open and the no-follow lookup of cpu0's `MIDR_EL1` path each fail with
//! `ENOENT` or `ENOTDIR`.
//!
//! The portable x86_64 install targets x86-64-v2 (`-march=x86-64-v2`, with
//! the `-mrtm` DPDK adds for x86_64 builds). It is configured
//! with `--prefix=/opt/spdk-v25.05.1-x86-64-v2 --target-arch=x86-64-v2` in
//! place of `--prefix=/usr/local`, installed with `make install setup_cmd=true`, and
//! selected through
//! `SPDK_PKG_CONFIG_PATH=/opt/spdk-v25.05.1-x86-64-v2/lib/pkgconfig`. It
//! selects its own install record where its flags, each word in its
//! order, are that record's: DPDK's configuration can add a word to them,
//! as `-mno-avx512f` where its probe of the toolchain fails. The include
//! prefix is normalized away during selection.
//!
//! # CPU check
//!
//! For an AArch64 Linux target the build compiles `native/cpu.c` for the base
//! architecture and links its object whole into each executable and shared
//! library that links the archives. The object's entry is in
//! `.init_array.00100`. It compares the kernel's `AT_HWCAP` word with the
//! features the install requires:
//!
//! - the features DPDK lists for its core, `RTE_COMPILE_TIME_CPUFLAGS` of the
//!   installed `rte_build_config.h`;
//! - FEAT_LSE (`atomics`) for all three supported cores;
//! - FEAT_LRCPC2 (`ilrcpc`) for `neoverse-v1` and `neoverse-v2`.
//!
//! `native/cpu.c` supports the cores `neoverse-n1`, `neoverse-v1` and
//! `neoverse-v2`, which it reads from `RTE_MACHINE` of the installed header,
//! and a static assertion fails its compile for any other value. DPDK's
//! `generic` platform sets `RTE_MACHINE` to `armv8a`. The static assertion
//! rejects `armv8a` when compiling `native/cpu.c`. For `neoverse-v1` and
//! `neoverse-v2`, the cores of the two AArch64 install records, the required
//! features are `asimd`, `crc32`, `atomics`, `sve` and `ilrcpc`, in the
//! kernel's `/proc/cpuinfo` names. For `neoverse-n1`, the core of Graviton2,
//! the required features are `asimd`, `crc32` and `atomics`.
//!
//! The check compares these features alone. SPDK's own sources compile for
//! `-march=native`, so an install built on a newer core than its flags name,
//! or by a later compiler, can hold instructions of another feature.
//! Executing an instruction that requires an unavailable feature raises
//! `SIGILL`.
//!
//! On a CPU that lacks a required feature the process writes one
//! line to standard error and calls `_exit` with status 126, before `main` or
//! inside the `dlopen` that loads the library:
//!
//! ```text
//! <program>: refused: this host's CPU lacks <features>, which the native install in this process is compiled for (<core>); start it on a host whose CPU has them, or start a build made for this host's CPU
//! ```
//!
//! Graviton2's `Features` line holds neither `sve` nor `ilrcpc`, so the check
//! refuses a build for `neoverse-v1` or `neoverse-v2` there. The check treats
//! a feature as unavailable when the kernel omits its `AT_HWCAP` bit.
//!
//! # Address-sanitized install
//!
//! An install configured with `--enable-asan --prefix=/opt/spdk-v25.05.1-asan`
//! beside the other options above, installed with `make install setup_cmd=true` and
//! selected through `SPDK_PKG_CONFIG_PATH=/opt/spdk-v25.05.1-asan/lib/pkgconfig`,
//! records `-lasan` in its DPDK link metadata. Configured with
//! `--target-arch=x86-64-v2` as well, it is the portable sanitized install,
//! which selects a record of its own where its flags, each word in its
//! order, are that record's. The
//! build requires the Rust flags to select `-Zsanitizer=address` for a
//! sanitized install, and fails naming
//! the Rust flags' sanitizers otherwise. The sanitized configuration runs on
//! the pinned nightly with `RUSTFLAGS="-Zsanitizer=address
//! -Cforce-frame-pointers=yes"`, `-Zbuild-std` and
//! `--target x86_64-unknown-linux-gnu`; `llvm-symbolizer` on the path lets
//! sanitizer reports name their frames, which `shim_tests` requires. Under the
//! sanitized configuration every shim and probe compiles with address
//! sanitizer and frame pointers, the install's `asan` library gives way to
//! the Rust sanitizer runtime, the registry probes and the ENA probe tests'
//! program carry the target and
//! sanitizer flags, and the crate compiles with `cfg(spdk_sys_asan)`, under
//! which `shim_tests` runs a child that reads a header from a one-byte
//! allocation and requires the sanitizer's report to name the shim.
//!
//! # Bindings-only build
//!
//! `SPDK_SYS_BINDINGS_ONLY` names an install record of the target, as
//! `x86_64-unknown-linux-gnu-native`. The build then reads no install,
//! compiles no shim and checks no digest: it emits the record's generated
//! output, so `cargo check` and `cargo clippy` read the crate and its
//! dependents for a target the build host has no install of. The record of
//! an ASan install compiles with `cfg(spdk_sys_asan)`, as its own build
//! does. The variable is refused for the build host's own target and for a
//! record of another target, and the build names a library that does not
//! exist, so a build that links the crate fails. It still takes the digest of
//! the commit's patch set from `native/patches`, which has no absent form:
//! like every build, it fails where that directory or a patch in it cannot
//! be read, where a selected entry is no regular file, and where a selected
//! name is no UTF-8 or holds a carriage return.
//!
//! # Generated bindings
//!
//! `crates/spdk-sys/regenerate.sh` writes the bindings and layout tables of
//! the host's install to a directory under `src/generated/outputs/`, named
//! by the digest of the three files, and records the install under
//! `src/generated/installs/` by its target triple and core, the core being
//! the `-mcpu` or `-march` value of the install's compile flags, with `-asan`
//! appended for an address-sanitized install. An aarch64 install's flags name
//! the core DPDK compiled for, so Graviton3 (`neoverse-v1`) installs have one
//! record, and Graviton4 and Graviton5 builds with `-mcpu=neoverse-v2` share
//! another.
//! The native and portable (`x86-64-v2`) x86_64 variants each have separate
//! records for sanitized and unsanitized installs. A record
//! holds the install's target, sanitizer and flags, the digest of its installed
//! headers and the name of the output its headers generate; installs whose
//! headers generate the same files share one output. Each output's bindings
//! file records the generator digest of the crate files
//! `native/generator-digest.sh` lists. The build selects the record of the
//! target, the sanitizer and the install's flags, with the install's include
//! root normalized so the same install at another prefix selects the same
//! record, then checks the record's header digest, which it takes of the
//! install with its prefix replaced by the record's, and the output's
//! generator digest. The generated-file test checks every output's generator
//! digest on any host, so a change to those crate files needs a regeneration
//! on a host of each install.
//!
//! The layout tests compare named structures' size, alignment and field
//! offsets, plus the listed reservation and status enums' size and alignment,
//! with the values the C compiler reports for the shim.
//!
//! # Updating the pinned SPDK release
//!
//! 1. The configure options: `CONFIGURE` of `native/install.sh` and the
//!    manual `./configure` line under "Prerequisite install". The pinned
//!    `configure` reports `Unrecognized option`, names the option, and
//!    exits with status 1 when it encounters an unknown option.
//! 2. The programs and Python modules of `make`: `HOST_PROGRAMS` of
//!    `native/install.sh` and the module `elftools` that `README.md` names.
//!    Use the new release's `scripts/pkgdep.sh` to install build
//!    dependencies. The lookups of the new release's DPDK configuration,
//!    `config/meson.build` and `lib/vhost/meson.build`: `HOST_HEADERS`,
//!    `HOST_LIBRARIES` and `HOST_PACKAGES` of `native/install.sh` name the
//!    ones that the host of each install record answers with "found", and
//!    `HOST_LOOKUPS` of the tools crate's `tests/rust_lane_native.rs` is a
//!    copy of the lines of `config/meson.build` that look the build host's
//!    libraries up, the five that the install does not require among
//!    them.
//!    A lookup the new release adds enters one of the two.
//! 3. The install step: `make install setup_cmd=true` of
//!    `native/install.sh`. The install step of the pinned `python/Makefile`
//!    runs `$(setup_cmd)`.
//! 4. The patches of `native/patches`. Remove patches whose fixes the new
//!    release includes. Port patches for defects that persist in the new
//!    release. When porting a patch, verify that its archive still
//!    satisfies the symbol or instruction check listed under "Prerequisite
//!    install". The mark of the patch of the configuration's lookups shows
//!    that the patch was applied and nothing of the lookups themselves:
//!    read the new release's lookups against its hunks, and the new
//!    release's callers of `rte_firmware_read`, its
//!    `rte_string_fns.h` and the files that undefine `RTE_USE_LIBBSD`
//!    against the decision of 2027-01-02 on that patch's mark.
//! 5. The version pin: `SPDK_VERSION` of `native/metadata.rs` and the
//!    versions that `PREREQUISITE` of `build.rs` names.
//! 6. The header digest of the install's record under
//!    `src/generated/installs`, which `regenerate.sh` writes.
//! 7. The shims: `native/shim.c` includes the generated `layout.inc`, which
//!    names members by `offsetof`. An `offsetof` reference to a renamed or
//!    removed member causes shim compilation to fail. Run `regenerate.sh`
//!    to regenerate `layout.inc`.
//! 8. The tools of `regenerate.sh`: `bindgen 0.73.2`, `clang version 15.0.7
//!    (AWS 15.0.7-3.amzn2023.0.4)` and `rustfmt 1.10.0`.

#![no_std]

#[allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::all,
    clippy::pedantic,
    unsafe_op_in_unsafe_fn,
    missing_docs
)]
mod bindings {
    include!(concat!(env!("SPDK_SYS_GENERATED"), "/bindings.rs"));
}

pub use bindings::*;

use core::ffi::{c_int, c_void};

/// `spdk/nvme.h` defines the corresponding C typedef.
#[allow(non_camel_case_types)]
pub type spdk_nvme_req_reset_sgl_cb =
    Option<unsafe extern "C" fn(cb_arg: *mut core::ffi::c_void, offset: u32)>;

/// `spdk/nvme.h` defines the corresponding C typedef.
#[allow(non_camel_case_types)]
pub type spdk_nvme_req_next_sge_cb = Option<
    unsafe extern "C" fn(
        cb_arg: *mut core::ffi::c_void,
        address: *mut *mut core::ffi::c_void,
        length: *mut u32,
    ) -> core::ffi::c_int,
>;

/// `spdk/nvme.h` defines the corresponding C enumerator of `spdk_nvme_ctrlr_flags`.
pub const SPDK_NVME_CTRLR_SGL_SUPPORTED: u64 = 1 << 0;

pub const SPDK_MALLOC_DMA: u32 = 1;

unsafe extern "C" {
    pub safe fn spdk_nvme_kept_ctrlr_count() -> u64;

    /// The completion poll of `spdk_nvme_qpair_process_completions` that releases no submission on an I/O queue
    /// pair made with delayed submission (`delay_cmd_submit`), live through the call and polled by one thread,
    /// whose callbacks neither free the pair nor poll it again. The poll reaps the completion queue, runs the
    /// callbacks and writes the completion queue's head doorbell as any poll does, and it writes no submission
    /// doorbell: every entry written since the last ring stays unrung until the next call of
    /// `spdk_nvme_qpair_process_completions`, one the poll writes again for a completion the library retries
    /// among them. The library retries under a controller's `transport_retry_count`, and every connect of the
    /// shipped driver sets that count to 0, so on a controller the product connects no poll writes a command
    /// again. On a queue pair made without delayed submission each submit rings its own entry, a retry's
    /// inside this call among them, and the call does what `spdk_nvme_qpair_process_completions` does.
    ///
    /// # Safety
    ///
    /// The caller meets the requirements of `spdk_nvme_qpair_process_completions`. `qpair` stays live through
    /// the call and is polled by one thread, and no completion callback the poll runs frees `qpair` or polls it
    /// again: the call sets a bit on the queue pair ahead of its poll and clears it behind, a write to freed
    /// memory where a callback freed the pair, and a call inside a callback clears the bit of the call around
    /// it.
    pub fn spdk_nvme_qpair_reap_completions(
        qpair: *mut spdk_nvme_qpair,
        max_completions: u32,
    ) -> i32;

    /// # Safety
    ///
    /// The caller must keep `dev` valid for the duration of the call.
    pub fn spdk_pci_device_is_removed(dev: *mut spdk_pci_device) -> bool;

    /// # Safety
    ///
    /// The caller must meet the requirements `spdk/nvme.h` states for `spdk_nvme_ctrlr_cmd_iov_raw_with_md`.
    pub fn spdk_sys_nvme_ns_writev_whole(
        ns: *mut spdk_nvme_ns,
        qpair: *mut spdk_nvme_qpair,
        lba: u64,
        lba_count: u32,
        cb_fn: spdk_nvme_cmd_cb,
        cb_arg: *mut core::ffi::c_void,
        reset_sgl_fn: spdk_nvme_req_reset_sgl_cb,
        next_sge_fn: spdk_nvme_req_next_sge_cb,
    ) -> core::ffi::c_int;

    /// # Safety
    ///
    /// The caller must meet the requirements `spdk/nvme.h` states for `spdk_nvme_ctrlr_get_flags`.
    pub fn spdk_nvme_ctrlr_get_flags(ctrlr: *mut spdk_nvme_ctrlr) -> u64;

    /// # Safety
    ///
    /// The caller must meet the requirements `spdk/nvme.h` states for `spdk_nvme_ctrlr_get_max_sges`.
    pub fn spdk_nvme_ctrlr_get_max_sges(ctrlr: *const spdk_nvme_ctrlr) -> u16;

    pub fn rte_thread_register() -> c_int;

    pub fn rte_thread_unregister();

    pub fn spdk_nvme_ctrlr_get_numa_id(ctrlr: *mut spdk_nvme_ctrlr) -> i32;

    pub fn spdk_zmalloc(
        size: usize,
        align: usize,
        unused: *mut u64,
        numa_id: c_int,
        flags: u32,
    ) -> *mut c_void;

    pub fn spdk_free(buf: *mut c_void);

    pub fn spdk_sys_page_hold_set(
        hold: Option<unsafe extern "C" fn(addr: *mut c_void, len: usize) -> c_int>,
        release: Option<unsafe extern "C" fn(addr: *mut c_void, len: usize)>,
    ) -> c_int;

    /// # Safety
    ///
    /// The caller must keep `value` valid for a write for the duration of the call.
    pub fn spdk_sys_eth_register_read(port_id: u16, offset: u64, value: *mut u32) -> c_int;

    pub fn spdk_sys_eth_register_write(port_id: u16, offset: u64, value: u32) -> c_int;

    pub fn spdk_sys_eth_receive_completions(port_id: u16, len: usize) -> *mut c_void;

    pub safe fn spdk_sys_keep_pages() -> c_int;
}

/// The native build this crate links: the SPDK and bundled DPDK versions
/// and commits, the digest of the installed headers and the digest of the
/// generator files, each under its own label. The build checked the header
/// digest against the selected install record and the generator digest
/// against the selected output's bindings. The header digest is taken with
/// the install's prefix replaced by the record's: for an install under
/// another prefix it is the record's digest, which differs from the digest
/// of the install's raw bytes where the replacement changes a byte. A
/// bindings-only build names the record it read in their place.
pub const PINS: &str = env!("SPDK_SYS_PINS");

/// The patch set of the install this build linked: the digest on the
/// `Patches` line of the install's build record, `share/spdk-sys/build.txt`
/// under its prefix, which `native/install.sh build` writes with the digest
/// of the patches it applied, 64 lowercase hexadecimal digits. `None` where
/// the build found no usable record: no record under the install's prefix,
/// as a manual build into a new prefix leaves it; a record whose file
/// resolves, through a link at `share`, at `share/spdk-sys` or at
/// `build.txt`, outside the resolved prefix; a record or a linked archive
/// that does not open beneath the resolved prefix with no link followed, as
/// where a name of its resolved path was exchanged for a link behind the
/// resolution or the build host's `/proc` is not mounted; a build on a host
/// other than Linux on AArch64 or x86-64, or on one whose C library is
/// musl, which opens no file beneath a
/// directory; a record of more than
/// 1 MiB or without the one line of that form; a record whose `Archive: `
/// lines are other than the ones the lane that started the build measured
/// of the linked archives; an install whose printed
/// prefix is relative, or whose library directory is another than
/// that prefix and `/lib`; a library directory, a linked archive or an
/// entry in that directory under the archive name of a library the link
/// takes by a bare name that resolves, through links, outside the `lib` of
/// the resolved prefix; such an entry that is no regular file, whose copy
/// is not made or opens
/// with another magic than `!<arch>`, as a thin archive's does, or whose
/// lookup fails other than as not found; an entry `lib<name>.so` of such a
/// library in that directory; a library that the install's metadata names
/// both by its archive's path and bare; a record that holds `Archive: ` lines and
/// states, for a linked archive or such an archive, no line of the
/// archive's name with the SHA-256 of the build's copy, whatever the lane
/// states, or whose copy the build could not read, or that holds such a
/// line for a bare name's archive that does not stand, or two such lines
/// of one name, whatever archive the name is;
/// and a bindings-only
/// build, which reads no install. A record states the build that wrote it:
/// a manual install over a prefix that a controlled build made keeps that
/// build's record, and the constant states that build's patch set there
/// unless a clause above withholds it, as the record's rows of the
/// replaced archives do. The build
/// compared the digest with nothing.
pub const INSTALL_PATCHES: Option<&str> = {
    let stated = env!("SPDK_SYS_INSTALL_PATCHES");
    if stated.is_empty() {
        None
    } else {
        Some(stated)
    }
};

/// The patch set this build read: the digest the build took of the
/// `native/patches` of the checkout it ran in, by the rule that gives an
/// install's `Patches` line, the one `native-install patches` prints for
/// the crate's `native` directory, 64 lowercase hexadecimal digits. The
/// build reads files and no commit: the digest is the patch set of the
/// checkout's commit only where the checkout held that commit's patches and
/// no other. An executable that linked an install whose build record states
/// this patch set holds this value in [`INSTALL_PATCHES`] as well, unless a
/// clause of that constant's text withholds the install's value.
pub const COMMIT_PATCHES: &str = env!("SPDK_SYS_COMMIT_PATCHES");

/// The symbol that a patch of `native/patches` defines in the ENA driver's
/// object beside the driver's two reads of extended statistics. A driver
/// built from that patch returns the error of a failed admin command from
/// both reads and reads no value the command did not write. The mark is a
/// convention of the patch set, read in the driver's archive: it vouches for
/// no object that defines the name by other means. A later change of the
/// patched reads renames the mark, so that an install built from the earlier
/// text reads as unmarked.
pub const ENA_STATISTICS_MARK: &str = env!("SPDK_SYS_ENA_STATISTICS_MARK");

/// Whether the ENA driver this build linked defines [`ENA_STATISTICS_MARK`]:
/// the build read the symbols of the linked `librte_net_ena.a` for it.
/// `false` for an install built from a patch set that lacks the mark and for
/// a bindings-only build, which reads no install. A driver without the mark
/// that was built from a patch set of this
/// repository is one of an earlier set: behind a failed admin command its
/// read of every statistic at once answers with values the device did not
/// send, and its read by ID counts no metric, since the build refuses an
/// install without `0004-ena-report-failed-metrics-copy.patch`. That check
/// reads the `-EINVAL` of the patch's copy and not the read by ID's test of
/// the copy's result. A later change of the patched reads
/// renames the mark, in the patch and in the build, so `true` is read
/// against the patch set that defines the name this build looked for.
pub const ENA_STATISTICS_MARKED: bool = !env!("SPDK_SYS_ENA_STATISTICS_MARKED").is_empty();

/// The symbol that a patch of `native/patches` defines in the ENA driver's
/// object beside the reset of the driver's failed probe. A driver built from
/// that patch resets the device ahead of each free of memory whose address
/// the device holds on a probe's error paths, and frees none of that memory
/// behind a reset that did not complete. The mark is a convention of the
/// patch set, as [`ENA_STATISTICS_MARK`] is, and a later change of the
/// probe's error paths renames it.
pub const ENA_PROBE_MARK: &str = env!("SPDK_SYS_ENA_PROBE_MARK");

/// Whether the ENA driver this build linked defines [`ENA_PROBE_MARK`], read
/// as [`ENA_STATISTICS_MARKED`] is and `false` in the same two cases. The
/// driver's probe of an allowed device
/// runs inside the environment's initialization, ahead of every read of this
/// constant by a port: over a driver without the mark, a probe that fails
/// may free memory whose address the device still holds. A start that
/// attaches its port over such a driver says so in one line and is not
/// refused; a start that attaches no port, one whose probe failed among
/// them, notes nothing.
pub const ENA_PROBE_MARKED: bool = !env!("SPDK_SYS_ENA_PROBE_MARKED").is_empty();

/// The build checks the linked ENA driver archive for this symbol.
pub const ENA_START_MARK: &str = env!("SPDK_SYS_ENA_START_MARK");

/// `true` when the build finds [`ENA_START_MARK`] in the linked ENA driver archive.
pub const ENA_START_MARKED: bool = !env!("SPDK_SYS_ENA_START_MARKED").is_empty();

#[cfg(test)]
extern crate std;

#[cfg(all(test, not(spdk_sys_asan)))]
mod admin_copy_tests;

#[cfg(all(test, target_arch = "aarch64", target_os = "linux"))]
mod cpu_tests;

#[cfg(test)]
mod layout_table {
    include!(concat!(env!("SPDK_SYS_GENERATED"), "/layout_table.rs"));
}

#[cfg(all(test, not(spdk_sys_asan)))]
mod doorbell_tests;

#[cfg(all(test, spdk_sys_ena_probe_marked))]
mod ena_probe_tests;

#[cfg(all(test, spdk_sys_ena_start_marked))]
mod ena_start_tests;
#[cfg(test)]
mod ena_stop_tests;

#[cfg(all(test, not(spdk_sys_asan)))]
mod kept_tests;

#[cfg(all(test, not(spdk_sys_asan)))]
mod reap_tests;

#[cfg(all(test, not(spdk_sys_asan)))]
mod writev_tests;

#[cfg(test)]
#[path = "../../kestrike-tools/src/tools/native_install/reader.rs"]
mod answer;

#[cfg(test)]
mod answer_tests;

#[cfg(test)]
mod generated_tests;

#[cfg(test)]
mod generators_tests;

#[cfg(test)]
mod heap;

#[cfg(test)]
#[path = "../native/layout_table.rs"]
mod layout_generator;

#[cfg(test)]
mod layout_tests;

#[cfg(test)]
mod log_tests;

#[cfg(test)]
#[path = "../native/macro_closure.rs"]
mod macro_closure;

#[cfg(test)]
#[path = "../native/metadata.rs"]
mod metadata;

#[cfg(test)]
mod metadata_tests;

#[cfg(test)]
#[path = "../native/refusal.rs"]
mod refusal;

#[cfg(test)]
mod refusal_tests;

#[cfg(test)]
mod registry_tests;

#[cfg(test)]
#[path = "../native/select.rs"]
mod select;

#[cfg(test)]
mod select_tests;

#[cfg(test)]
mod shim_tests;

#[cfg(all(test, not(spdk_sys_asan)))]
mod sigbus_tests;
