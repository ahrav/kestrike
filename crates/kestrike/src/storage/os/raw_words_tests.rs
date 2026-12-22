//! These tests check the kernel argument words for `storage::os` raw
//! system calls: `read_at` issues `pread64`, `LinuxPlatform::bind` issues
//! `mbind`, with `check_bound` as the control for the `bind` test, and
//! `LinuxPlatform::topology` and `LinuxPlatform::page_node` each issue
//! `get_mempolicy`.
//!
//! The case runs in a fresh process, and each row on a thread of its own,
//! joined before the next row starts, since a seccomp filter binds the
//! thread that installs it for that thread's life. Each row's filter
//! returns its errno before the system call's handler runs, for the
//! matching words and for the control's, whatever NUMA support the kernel
//! has. `topology` reads the sysfs node lists first; on a host without
//! them the case prints a skip line in the parent and the row returns.
//!
//! In the mask case, the filters match the `mbind` mask pointer from both
//! `bind` and `check_bound`.

use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use super::{
    LinuxPlatform, MAX_NODES, MEMORY_NODES_PATH, NodeMask, OsCode, POSSIBLE_NODES_PATH, Platform,
    read_at, read_node_list,
};
use crate::bind::tool_tests::{
    MATCHED, UNMATCHED, answer_compared_words, answer_words, assert_unmatched, on_own_thread,
    thread_filters,
};
use crate::bind::{Word, raw};
use crate::exact_child;

/// Bounds the case's fresh process from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// `get_mempolicy` flags of `linux/mempolicy.h`: the node of the page at an
/// address, and the nodes the task may allocate from.
const MPOL_F_NODE: Word = 1 << 0;
const MPOL_F_ADDR: Word = 1 << 1;
const MPOL_F_MEMS_ALLOWED: Word = 1 << 2;

/// `mbind` flag of `linux/mempolicy.h`: refuse a range that holds a page
/// outside the mask.
const MPOL_MF_STRICT: Word = 1 << 0;

/// The bit count `mbind` and `get_mempolicy` take for a `NodeMask`: its
/// width plus one.
const MAXNODE: Word = MAX_NODES as Word + 1;

/// Truncating `OFFSET` to 32 bits makes `read_at` read from offset 3.
const OFFSET: u64 = (1 << 32) + 3;

/// `QUERIED` lies outside the set of assigned Linux error numbers.
const QUERIED: libc::c_int = 3000;

#[unit_fixture]
/// Returns the first missing node list in `topology`'s pre-query read
/// order, or `None` if both paths exist.
///
/// # Panics
///
/// `absent_node_list` panics if `Path::try_exists` returns an error for
/// either path.
fn absent_node_list() -> Option<&'static CStr> {
    [POSSIBLE_NODES_PATH, MEMORY_NODES_PATH]
        .into_iter()
        .find(|list| {
            !Path::new(OsStr::from_bytes(list.to_bytes()))
                .try_exists()
                .unwrap_or_else(|error| panic!("premise: read the status of {list:?}: {error}"))
        })
}

/// Each row's filter compares the system call number and the argument
/// words the row names: all six for `read_at` and `mbind`, and five for
/// each `get_mempolicy` query, whose filter matches any nonzero word in
/// the slot of the callee's own buffer. The match answer, [`MATCHED`] or
/// [`QUERIED`] for `topology`, confirms that each unused word is zero. Each
/// row has a control that passes 1 as its sixth word and receives
/// [`UNMATCHED`]: `check_bound`'s strict flag for the `mbind` row, and
/// [`assert_unmatched`] for the others. Each `get_mempolicy` row also
/// passes 0 in its buffer's slot and receives [`UNMATCHED`].
#[test]
fn each_storage_call_reaches_the_kernel_with_its_number_and_six_words_unused_ones_zero() {
    if let Some(list) = absent_node_list() {
        eprintln!("skipped: the topology row: the host has no node list {list:?}");
    }
    exact_child::run(
        "storage::os::raw_words_tests::each_storage_call_reaches_the_kernel_with_its_number_and_six_words_unused_ones_zero",
        CHILD_DEADLINE,
        || {
            let before = thread_filters();
            on_own_thread("read_at", read_at_row);
            on_own_thread("mbind", mbind_row);
            on_own_thread("topology", topology_row);
            on_own_thread("page_node", page_node_row);
            assert_eq!(
                thread_filters(),
                before,
                "the rows add no filter to the case's thread"
            );
        },
    );
}

#[unit_fixture]
fn read_at_row() {
    // A `pread64` whose handler runs on `/dev/zero` writes zeros over the
    // buffer's nonzero bytes.
    let file = File::open("/dev/zero").expect("premise: open /dev/zero");
    let unwritten = [0xa5_u8; 4];
    let mut bytes = unwritten;
    let words = [
        Word::from(std::os::fd::AsRawFd::as_raw_fd(&file)),
        bytes.as_mut_ptr().expose_provenance() as Word,
        bytes.len() as Word,
        Word::try_from(OFFSET).expect("the offset fits a word"),
        0,
        0,
    ];
    answer_words(libc::SYS_pread64, words, MATCHED);
    assert_eq!(
        read_at(&file, &mut bytes, OFFSET),
        None,
        "read_at under the filter"
    );
    let error = std::io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(MATCHED), "{error}");
    assert_eq!(bytes, unwritten, "the filter answered ahead of the handler");
    // `read_at` preserves `errno` when it rejects an offset above
    // `Word::MAX`.
    assert_eq!(
        read_at(&file, &mut bytes, u64::MAX),
        None,
        "read_at at an offset above a word"
    );
    let error = std::io::Error::last_os_error();
    assert_eq!(
        error.raw_os_error(),
        Some(MATCHED),
        "an offset above a word leaves the last error as it was: {error}"
    );
    let address = bytes.as_mut_ptr().expose_provenance() as Word;
    assert_eq!(address, words[1], "the buffer's address");
    // SAFETY: `words[0]` is the descriptor of `file`, open across the call,
    // and `words[1]` points to `bytes`, a range writable for `words[2]`
    // bytes. The kernel takes the offset by value and writes at most
    // `words[2]` bytes through `words[1]`.
    unsafe { assert_unmatched(libc::SYS_pread64, words) };
}

#[unit_fixture]
fn mbind_row() {
    let page = LinuxPlatform.page_size().expect("premise: the page size");
    let base = LinuxPlatform
        .map_inaccessible(page)
        .expect("premise: map the row's page");
    // A length of 4 GiB and one page has a nonzero upper 32 bits. The row
    // maps the first page of `base..base + len`.
    let len = (1_usize << 32)
        .checked_add(page)
        .expect("premise: the row's length fits a usize");
    let mask = NodeMask::from_nodes(&[0]).expect("node 0 fits a mask");
    let words = [
        base.as_ptr().expose_provenance() as Word,
        len as Word,
        Word::from(libc::MPOL_BIND),
        mask.words().as_ptr().expose_provenance() as Word,
        MAXNODE,
        0,
    ];
    answer_words(libc::SYS_mbind, words, MATCHED);
    // SAFETY: `bind` uses `base` and `len` solely as syscall words. The
    // filter returns `MATCHED` before the `mbind` handler runs.
    let bound = unsafe { LinuxPlatform.bind(base, len, &mask) };
    assert_eq!(bound, Err(OsCode(MATCHED)), "bind under the filter");
    // The strict check's sixth word is `MPOL_MF_STRICT`, 1 in
    // `linux/mempolicy.h`, so its call is the row's control.
    // SAFETY: `check_bound` uses `base` and `len` solely as syscall words.
    // The filter returns `UNMATCHED` before the `mbind` handler runs.
    let checked = unsafe { LinuxPlatform.check_bound(base, len, &mask) };
    assert_eq!(
        checked,
        Err(OsCode(UNMATCHED)),
        "check_bound under the bind filter"
    );
    // Where two filters return `SECCOMP_RET_ERRNO`, the kernel takes the
    // data of the newer one, so the strict filter answers `check_bound`
    // with `MATCHED` only when the sixth `mbind` argument is 1.
    let mut strict = words;
    strict[5] = MPOL_MF_STRICT;
    answer_words(libc::SYS_mbind, strict, MATCHED);
    // SAFETY: `check_bound` uses `base` and `len` solely as syscall words.
    // The strict filter returns `MATCHED` before the `mbind` handler runs.
    let checked = unsafe { LinuxPlatform.check_bound(base, len, &mask) };
    assert_eq!(
        checked,
        Err(OsCode(MATCHED)),
        "check_bound under the strict filter"
    );
    // SAFETY: the mapping is the row's, and nothing refers to it after this
    // call.
    unsafe { LinuxPlatform.unmap(base, page) }.expect("premise: unmap the row's page");
}

/// A mask with a nonzero word directly behind it in memory.
#[repr(C)]
struct Neighbored {
    mask: NodeMask,
    behind: u64,
}

/// A kernel with the `get_nodes` indexing defect reads mask word
/// `(MAXNODE - 1) / 64` first and returns `EINVAL` if that word is nonzero.
/// The filters match the `mbind` mask pointer from both `bind` and
/// `check_bound` against the start of a [`Neighbored`], so the word at that
/// index from the start is the word such a kernel reads.
#[test]
fn mbind_receives_a_zero_word_behind_the_node_words_of_a_mask_a_nonzero_word_follows() {
    exact_child::run(
        "storage::os::raw_words_tests::mbind_receives_a_zero_word_behind_the_node_words_of_a_mask_a_nonzero_word_follows",
        CHILD_DEADLINE,
        || {
            let before = thread_filters();
            on_own_thread("mask", mask_row);
            assert_eq!(
                thread_filters(),
                before,
                "the row adds no filter to the case's thread"
            );
        },
    );
}

#[unit_fixture]
fn mask_row() {
    let page = LinuxPlatform.page_size().expect("premise: the page size");
    let base = LinuxPlatform
        .map_inaccessible(page)
        .expect("premise: map the row's page");
    let layout = Neighbored {
        mask: NodeMask::from_nodes(&[0]).expect("node 0 fits a mask"),
        behind: u64::MAX,
    };
    assert_eq!(
        std::mem::offset_of!(Neighbored, behind),
        size_of_val(layout.mask.words()),
        "premise: the nonzero word stands directly behind the mask's words"
    );
    let start = std::ptr::from_ref(&layout);
    assert_eq!(
        layout.mask.words().as_ptr().addr(),
        start.addr(),
        "premise: the mask's words start the layout"
    );
    let words = [
        base.as_ptr().expose_provenance() as Word,
        page as Word,
        Word::from(libc::MPOL_BIND),
        start.expose_provenance() as Word,
        MAXNODE,
        0,
    ];
    answer_words(libc::SYS_mbind, words, MATCHED);
    // SAFETY: `bind` uses `base` and `page` solely as syscall words. The
    // filter returns `MATCHED` before the `mbind` handler runs.
    let bound = unsafe { LinuxPlatform.bind(base, page, &layout.mask) };
    assert_eq!(
        bound,
        Err(OsCode(MATCHED)),
        "bind passes the layout's start as its mask"
    );
    let mut strict = words;
    strict[5] = MPOL_MF_STRICT;
    answer_words(libc::SYS_mbind, strict, MATCHED);
    // SAFETY: `check_bound` uses `base` and `page` solely as syscall words.
    // The strict filter returns `MATCHED` before the `mbind` handler runs.
    let checked = unsafe { LinuxPlatform.check_bound(base, page, &layout.mask) };
    assert_eq!(
        checked,
        Err(OsCode(MATCHED)),
        "check_bound passes the layout's start as its mask"
    );
    let scanned = usize::try_from(MAXNODE - 1).expect("the bit count fits a usize") / 64;
    let read = layout
        .mask
        .words()
        .iter()
        .chain([&layout.behind])
        .nth(scanned);
    assert_eq!(
        read,
        Some(&0),
        "word {scanned} from the address mbind received"
    );
    // SAFETY: the row owns the mapping and unmaps it after its final use.
    unsafe { LinuxPlatform.unmap(base, page) }.expect("premise: unmap the row's page");
}

#[unit_fixture]
fn topology_row() {
    if absent_node_list().is_some() {
        return;
    }
    // `topology` reads both lists ahead of its query and returns a failed
    // read's own errno. The row reads both lists in full before installing
    // the filter to verify that `topology` can reach `get_mempolicy`.
    for list in [POSSIBLE_NODES_PATH, MEMORY_NODES_PATH] {
        if let Err(code) = read_node_list(list) {
            panic!("premise: read the node list {list:?}: {code:?}");
        }
    }
    let words = [
        Some(0),
        None,
        Some(MAXNODE),
        Some(0),
        Some(MPOL_F_MEMS_ALLOWED),
        Some(0),
    ];
    answer_compared_words(libc::SYS_get_mempolicy, words, QUERIED);
    let answer = LinuxPlatform.topology().map(drop);
    assert_eq!(answer, Err(OsCode(QUERIED)), "topology under the filter");
    let mut mask = NodeMask::default();
    let mask_address = mask.words_mut().as_mut_ptr().expose_provenance() as Word;
    let control = words.map(|word| word.unwrap_or(mask_address));
    // SAFETY: with `MPOL_F_MEMS_ALLOWED` and a null mode and address, the
    // kernel writes `MAXNODE - 1` bits, rounded up to whole words, into
    // `mask`, whose `MAX_NODES` bits hold them.
    unsafe { assert_unmatched(libc::SYS_get_mempolicy, control) };
    // SAFETY: with `MPOL_F_MEMS_ALLOWED` and a null mode, mask and address,
    // the kernel returns only the syscall status.
    unsafe { assert_null_unmatched(words) };
}

#[unit_fixture]
/// Calls `get_mempolicy` with 0 in each `None` slot of `words` and asserts
/// that the thread's filter answers [`UNMATCHED`].
///
/// # Safety
///
/// `get_mempolicy` with those six words meets [`raw`]'s contract as if its
/// handler ran.
unsafe fn assert_null_unmatched(words: [Option<Word>; 6]) {
    let words = words.map(|word| word.unwrap_or(0));
    // SAFETY: the caller's contract covers the call with these words.
    let answer = unsafe { raw(libc::SYS_get_mempolicy, words) };
    let error = std::io::Error::last_os_error();
    assert_eq!(answer, -1, "get_mempolicy with {words:?}");
    assert_eq!(error.raw_os_error(), Some(UNMATCHED), "{error}");
}

#[unit_fixture]
fn page_node_row() {
    let page = LinuxPlatform.page_size().expect("premise: the page size");
    let base = LinuxPlatform
        .map_inaccessible(page)
        .expect("premise: map the row's page");
    // SAFETY: `base..base + page` is the row's live mapping.
    unsafe { LinuxPlatform.protect_read_write(base, page) }
        .expect("premise: make the row's page readable");
    let address = base.as_ptr().expose_provenance() as Word;
    let words = [
        None,
        Some(0),
        Some(0),
        Some(address),
        Some(MPOL_F_NODE | MPOL_F_ADDR),
        Some(0),
    ];
    answer_compared_words(libc::SYS_get_mempolicy, words, MATCHED);
    // SAFETY: `base` starts the row's readable page.
    let answer = unsafe { LinuxPlatform.page_node(base) };
    assert_eq!(answer, Err(OsCode(MATCHED)), "page_node under the filter");
    let mut node: libc::c_int = -1;
    let node_address = (&raw mut node).expose_provenance() as Word;
    let control = words.map(|word| word.unwrap_or(node_address));
    // SAFETY: the fourth word is the start of the row's readable page, and
    // with `MPOL_F_NODE | MPOL_F_ADDR` the kernel accepts a null mask and
    // writes only the page's node into `node`.
    unsafe { assert_unmatched(libc::SYS_get_mempolicy, control) };
    // SAFETY: the fourth word is the start of the row's readable page, and
    // with `MPOL_F_NODE | MPOL_F_ADDR`, a null node pointer and a null mask
    // the kernel returns only the syscall status.
    unsafe { assert_null_unmatched(words) };
    // The newer filter answers the row's words with 0 ahead of the handler,
    // so the call returns success and the callee's node integer keeps its
    // initial -1, which `page_node` reports as `EIO`.
    answer_compared_words(libc::SYS_get_mempolicy, words, 0);
    // SAFETY: `base` starts the row's readable page.
    let unwritten = unsafe { LinuxPlatform.page_node(base) };
    assert_eq!(
        unwritten,
        Err(OsCode(libc::EIO)),
        "page_node where the call succeeds and the node stays unwritten"
    );
    // SAFETY: the mapping is the row's, and nothing refers to it after this
    // call.
    unsafe { LinuxPlatform.unmap(base, page) }.expect("premise: unmap the row's page");
}
