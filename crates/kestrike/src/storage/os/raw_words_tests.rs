//! The words each raw system call of `LinuxPlatform` hands the kernel: the
//! positioned read of `read_at`, the `mbind` of `bind` and `check_bound`,
//! and the two `get_mempolicy` queries of `topology` and `page_node`.
//!
//! The case runs in a fresh process, and each row on a thread of its own,
//! joined before the next row starts, since a seccomp filter binds the
//! thread that installs it for that thread's life. Each row's filter
//! returns its errno before the system call's handler runs, for the
//! matching words and for the control's, whatever NUMA support the kernel
//! has. `topology` reads the sysfs node lists first; on a host without
//! them its row prints a skip line and returns.

use std::time::Duration;

use super::{LinuxPlatform, MAX_NODES, NodeMask, OsCode, Platform, read_at};
use crate::bind::Word;
use crate::bind::tool_tests::{
    MATCHED, UNMATCHED, answer_compared_words, answer_words, assert_unmatched, on_own_thread,
    thread_filters,
};
use crate::exact_child;

/// Bounds the case's fresh process from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// `get_mempolicy` flags of `linux/mempolicy.h`: the node of the page at an
/// address, and the nodes the task may allocate from.
const MPOL_F_NODE: Word = 1 << 0;
const MPOL_F_ADDR: Word = 1 << 1;
const MPOL_F_MEMS_ALLOWED: Word = 1 << 2;

/// The bit count `mbind` and `get_mempolicy` take for a `NodeMask`: its
/// width plus one.
const MAXNODE: Word = MAX_NODES as Word + 1;

/// The node lists `topology` reads ahead of its query.
const NODE_LISTS: [&str; 2] = [
    "/sys/devices/system/node/possible",
    "/sys/devices/system/node/has_memory",
];

/// Each storage call meets a filter that compares its number and its six
/// argument words, and the filter's match answer, errno [`MATCHED`], shows
/// that each unused word is 0. A row's control changes the sixth word to 1
/// and reads [`UNMATCHED`]. The filter count checks that each row confines
/// its filter to its own thread.
#[test]
fn each_storage_call_reaches_the_kernel_with_its_number_and_six_words_unused_ones_zero() {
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

fn read_at_row() {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "os-raw-words", 0o700);
    let path = dir.join("file");
    std::fs::write(&path, b"0123456789").expect("premise: write the row's file");
    let file = std::fs::File::open(&path).expect("premise: open the row's file");
    std::fs::remove_dir_all(&dir).expect("premise: remove the row's directory");
    let mut bytes = [0_u8; 4];
    let words = [
        Word::from(std::os::fd::AsRawFd::as_raw_fd(&file)),
        bytes.as_mut_ptr().expose_provenance() as Word,
        bytes.len() as Word,
        3,
        0,
        0,
    ];
    answer_words(libc::SYS_pread64, words, MATCHED);
    assert_eq!(
        read_at(&file, &mut bytes, 3),
        None,
        "read_at under the filter"
    );
    let error = std::io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(MATCHED), "{error}");
    assert_eq!(bytes, [0; 4], "the filter answered ahead of the handler");
    let address = bytes.as_mut_ptr().expose_provenance() as Word;
    assert_eq!(address, words[1], "the buffer's address");
    // SAFETY: `file` stays open across the call, and the second word is the
    // address just exposed from `bytes`, which is writable for the third
    // word's count of bytes and lives across the call with no borrow.
    unsafe { assert_unmatched(libc::SYS_pread64, words) };
}

fn mbind_row() {
    let page = LinuxPlatform.page_size().expect("premise: the page size");
    let base = LinuxPlatform
        .map_inaccessible(page)
        .expect("premise: map the row's page");
    let mask = NodeMask::from_nodes(&[0]).expect("node 0 fits a mask");
    let words = [
        base.as_ptr().expose_provenance() as Word,
        page as Word,
        Word::from(libc::MPOL_BIND),
        mask.words().as_ptr().expose_provenance() as Word,
        MAXNODE,
        0,
    ];
    answer_words(libc::SYS_mbind, words, MATCHED);
    // SAFETY: `base..base + page` is the row's live mapping, which it unmaps
    // below.
    let bound = unsafe { LinuxPlatform.bind(base, page, &mask) };
    assert_eq!(bound, Err(OsCode(MATCHED)), "bind under the filter");
    // The strict check's sixth word is `MPOL_MF_STRICT`, 1 in
    // `linux/mempolicy.h`, so its call is the row's control.
    // SAFETY: `base..base + page` remains mapped through `check_bound`.
    let checked = unsafe { LinuxPlatform.check_bound(base, page, &mask) };
    assert_eq!(
        checked,
        Err(OsCode(UNMATCHED)),
        "check_bound under the filter"
    );
    // SAFETY: the mapping is the row's, and nothing refers to it after this
    // call.
    unsafe { LinuxPlatform.unmap(base, page) }.expect("premise: unmap the row's page");
}

fn topology_row() {
    if let Some(absent) = NODE_LISTS
        .iter()
        .find(|list| !std::path::Path::new(list).exists())
    {
        eprintln!("skipped: the topology row needs the node list {absent}");
        return;
    }
    let words = [
        Some(0),
        None,
        Some(MAXNODE),
        Some(0),
        Some(MPOL_F_MEMS_ALLOWED),
        Some(0),
    ];
    answer_compared_words(libc::SYS_get_mempolicy, words, MATCHED);
    let answer = LinuxPlatform.topology().map(drop);
    assert_eq!(answer, Err(OsCode(MATCHED)), "topology under the filter");
    let mut mask = NodeMask::default();
    let control = [
        0,
        mask.words_mut().as_mut_ptr().expose_provenance() as Word,
        MAXNODE,
        0,
        MPOL_F_MEMS_ALLOWED,
        0,
    ];
    // SAFETY: with `MPOL_F_MEMS_ALLOWED` and a null mode and address, the
    // kernel writes the allowed nodes into `mask`, whose `MAX_NODES` bits
    // `MAXNODE` covers.
    unsafe { assert_unmatched(libc::SYS_get_mempolicy, control) };
}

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
    let control = [
        (&raw mut node).expose_provenance() as Word,
        0,
        0,
        address,
        MPOL_F_NODE | MPOL_F_ADDR,
        0,
    ];
    // SAFETY: the fourth word is the start of the row's readable page, and
    // with `MPOL_F_NODE | MPOL_F_ADDR` the kernel accepts a null mask and
    // writes the page's node into `node`.
    unsafe { assert_unmatched(libc::SYS_get_mempolicy, control) };
    // SAFETY: the mapping is the row's, and nothing refers to it after this
    // call.
    unsafe { LinuxPlatform.unmap(base, page) }.expect("premise: unmap the row's page");
}
