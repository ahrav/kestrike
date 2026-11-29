//! `LinuxPlatform::check_bound` and the policy of the mapping it checks.
//!
//! `Platform::check_bound` checks that every resident page of a range lies on a node
//! of the mask already bound to it, in one kernel walk that moves nothing and leaves the bound policy
//! unchanged.
//!
//! The scenario runs `LinuxPlatform` on the real kernel, with no fixture platform. It maps four
//! pages with no access, binds them to the first node the task may allocate from, makes them
//! writable and populates them. It then reads the mapping's policy with `get_mempolicy(MPOL_F_ADDR)`,
//! a system call the test issues itself, and each page's node with `Platform::page_node`. It calls
//! `check_bound` with the bound mask and reads the policy and the pages' nodes again.
//!
//! The judgment is that the check answers `Ok`, that the policy read after it is the policy read
//! before it, mode `MPOL_BIND` over the bound mask, and that every page is on the node it was on. On a
//! host with a second allowed node the scenario then calls `check_bound` with that node's mask alone:
//! the check answers `EIO` and the policy read after it is still the bound one. A host with one
//! allowed node has no mask that refuses, so there the scenario judges the passing check alone, and
//! `Seen::refused` is `None`.
//!
//! The premises are what makes the history the one the property names: the mapping, the bind, the
//! protection change and the population succeed, the policy read before the step is `MPOL_BIND` over
//! the bound mask, and every page starts on the bound node.
//!
//! The counterpart runs the same steps without the check and passes: two readings of an untouched mapping
//! give the same policy. The control runs the same steps and, in place of the check, re-applies the
//! bound mask strictly under another mode, `MPOL_PREFERRED`, with the test's own `mbind`: the call
//! succeeds, and the second reading reports `MPOL_PREFERRED` where the first reported `MPOL_BIND`, so
//! the reading sees a policy a strict re-application replaced.
//!
//! A run decides what it saw into a `Seen` value, unmaps its pages and returns; the test asserts on
//! the value afterwards.

use std::ptr::NonNull;

use super::{LinuxPlatform, MAX_NODES, NodeMask, OsCode, Platform};

/// Pages the scenario maps, binds and populates.
const PAGES: usize = 4;

/// `get_mempolicy`'s flag for the policy of the mapping that holds an address.
const MPOL_F_ADDR: libc::c_long = 1 << 1;

/// `mbind`'s flag for a strict walk: the call fails when a present page lies outside the mask.
const MPOL_MF_STRICT: libc::c_long = 1 << 0;

/// The bit count the kernel reads or writes in a `NodeMask`, plus one, as `mbind` and `get_mempolicy` take it.
const MAXNODE: libc::c_long = MAX_NODES as libc::c_long + 1;

/// What a run does between its two readings of the policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// `LinuxPlatform::check_bound` with the bound mask.
    Check,
    /// Nothing.
    Rest,
    /// The test's own strict `mbind` of the bound mask under `MPOL_PREFERRED`.
    Replace,
}

/// A policy as `get_mempolicy` reports it: the mode and the node mask, or the kernel's code.
type Policy = Result<(i32, NodeMask), OsCode>;

/// What a refusing check on a host with a second allowed node answered, and the policy read after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refused {
    answer: Result<(), OsCode>,
    after: Policy,
}

/// What one run saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// The first node the task may allocate from, and the mask of that node alone.
    home: usize,
    mask: NodeMask,
    /// The policy and each page's node before the step.
    bound: Policy,
    nodes_before: [Result<usize, OsCode>; PAGES],
    /// The step's answer; `Ok` for a run that rests.
    answer: Result<(), OsCode>,
    /// The policy and each page's node after the step.
    after: Policy,
    nodes_after: [Result<usize, OsCode>; PAGES],
    /// The refusing check, on a host with a second allowed node after a `Step::Check`.
    refused: Option<Refused>,
}

/// The kernel's code for the calling thread's last failed call.
fn last_code() -> OsCode {
    OsCode(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

/// The policy the kernel holds for the mapping that contains `base`.
fn policy_at(base: NonNull<u8>) -> Policy {
    let mut mode: libc::c_int = -1;
    let mut mask = NodeMask::default();
    // SAFETY: `base` lies inside a live mapping of the caller's; the kernel writes one `c_int` and at most `MAX_NODES` bits of the mask, one fewer than the `maxnode` passed.
    let result = unsafe {
        libc::syscall(
            libc::SYS_get_mempolicy,
            &mut mode,
            mask.words_mut().as_mut_ptr(),
            MAXNODE,
            base.as_ptr(),
            MPOL_F_ADDR,
        )
    };
    if result == 0 {
        Ok((mode, mask))
    } else {
        Err(last_code())
    }
}

/// The node of each of the `PAGES` pages of `page` bytes from `base`.
///
/// # Safety
///
/// `base..base + PAGES * page` is a live, readable mapping of whole pages.
unsafe fn nodes_of(base: NonNull<u8>, page: usize) -> [Result<usize, OsCode>; PAGES] {
    std::array::from_fn(|i| {
        let address = base.map_addr(|start| start.saturating_add(i * page));
        // SAFETY: `address` is the start of page `i` of the caller's readable mapping.
        unsafe { LinuxPlatform.page_node(address) }
    })
}

/// The test's own `mbind(base, len, MPOL_PREFERRED, mask, MPOL_MF_STRICT)`.
///
/// # Safety
///
/// `base..base + len` is a live mapping.
unsafe fn prefer_strictly(base: NonNull<u8>, len: usize, mask: &NodeMask) -> Result<(), OsCode> {
    // SAFETY: the caller guarantees a live mapping at `base..base + len`; the kernel reads `MAX_NODES` bits of the mask, one fewer than the `maxnode` passed, and every argument is passed at register width.
    let result = unsafe {
        libc::syscall(
            libc::SYS_mbind,
            base.as_ptr(),
            len,
            libc::c_long::from(libc::MPOL_PREFERRED),
            mask.words().as_ptr(),
            MAXNODE,
            MPOL_MF_STRICT,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(last_code())
    }
}

/// Maps `PAGES` pages, binds them to the first allowed node, populates them, reads the policy and the
/// pages' nodes, takes `step`, and reads both again. The pages are unmapped before the run returns.
/// An `Err` names the setup call that failed, as a premise.
fn run(step: Step) -> Result<Seen, String> {
    let failed = |what: &str, code: OsCode| format!("premise: {what} failed with {code:?}");
    let page = LinuxPlatform
        .page_size()
        .map_err(|code| failed("the page size query", code))?;
    let len = PAGES * page;
    let topology = LinuxPlatform
        .topology()
        .map_err(|code| failed("the topology read", code))?;
    let mut allowed = topology.allowed.nodes();
    let home = allowed
        .next()
        .ok_or("premise: the task may allocate from no node")?;
    let other = allowed.next();
    let mask =
        NodeMask::from_nodes(&[home]).ok_or("premise: the first allowed node fits no mask")?;
    let base = LinuxPlatform
        .map_inaccessible(len)
        .map_err(|code| failed("the mapping", code))?;
    // SAFETY: `base..base + len` is a live mapping of whole pages that this run owns and unmaps below; the pages are readable from the protection change on, which precedes every page query.
    let seen = unsafe {
        let prepared = LinuxPlatform
            .bind(base, len, &mask)
            .map_err(|code| failed("the bind", code))
            .and_then(|()| {
                LinuxPlatform
                    .protect_read_write(base, len)
                    .map_err(|code| failed("the protection change", code))
            })
            .and_then(|()| {
                LinuxPlatform
                    .populate_write(base, len)
                    .map_err(|code| failed("the population", code))
            });
        prepared.map(|()| {
            let bound = policy_at(base);
            let nodes_before = nodes_of(base, page);
            let answer = match step {
                Step::Check => LinuxPlatform.check_bound(base, len, &mask),
                Step::Rest => Ok(()),
                Step::Replace => prefer_strictly(base, len, &mask),
            };
            let after = policy_at(base);
            let nodes_after = nodes_of(base, page);
            let refused = other.filter(|_| step == Step::Check).and_then(|other| {
                let wrong = NodeMask::from_nodes(&[other])?;
                Some(Refused {
                    answer: LinuxPlatform.check_bound(base, len, &wrong),
                    after: policy_at(base),
                })
            });
            Seen {
                home,
                mask,
                bound,
                nodes_before,
                answer,
                after,
                nodes_after,
                refused,
            }
        })
    };
    // SAFETY: `base..base + len` is the mapping this run created, and nothing refers to it after this call.
    unsafe { LinuxPlatform.unmap(base, len) }.map_err(|code| failed("the unmapping", code))?;
    seen
}

/// The failed premises of `seen` as lines, each starting with `premise:`.
fn premises(seen: &Seen) -> Vec<String> {
    let mut faults = Vec::new();
    if seen.bound != Ok((libc::MPOL_BIND, seen.mask)) {
        faults.push(format!(
            "premise: the policy before the step is MPOL_BIND over the bound mask, read {:?}",
            seen.bound
                .map(|(mode, mask)| (mode, mask.nodes().collect::<Vec<_>>()))
        ));
    }
    if seen.nodes_before != [Ok(seen.home); PAGES] {
        faults.push(format!(
            "premise: every page starts on node {}, read {:?}",
            seen.home, seen.nodes_before
        ));
    }
    faults
}

/// A check of the bound mask over four populated pages passes and leaves the mapping's policy as it
/// was, `MPOL_BIND` over that mask, with every page on its node. Where a second node is allowed, a
/// check of that node's mask answers `EIO` and installs nothing.
#[test]
#[cfg_attr(
    miri,
    ignore = "opens the sysfs node topology, which Miri's isolation refuses"
)]
fn a_passing_bound_check_leaves_the_bound_policy_and_a_refused_one_installs_nothing() {
    let seen = run(Step::Check);
    let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
    let faults = premises(&seen);
    assert!(faults.is_empty(), "{faults:#?}\n{seen:?}");
    assert_eq!(
        seen.answer,
        Ok(()),
        "the check of the bound mask refused pages on the bound node: {seen:?}"
    );
    assert_eq!(
        seen.after,
        Ok((libc::MPOL_BIND, seen.mask)),
        "a passing check replaced the bound policy: {seen:?}"
    );
    assert_eq!(
        seen.after, seen.bound,
        "a passing check changed the policy: {seen:?}"
    );
    assert_eq!(
        seen.nodes_after, seen.nodes_before,
        "a passing check moved a page: {seen:?}"
    );
    if let Some(refused) = seen.refused {
        assert_eq!(
            refused.answer,
            Err(OsCode(libc::EIO)),
            "the check of another node's mask did not refuse: {seen:?}"
        );
        assert_eq!(
            refused.after, seen.bound,
            "a refused check installed a policy: {seen:?}"
        );
    }
}

/// The same steps without the check: the two readings of the untouched mapping agree.
#[test]
#[cfg_attr(
    miri,
    ignore = "opens the sysfs node topology, which Miri's isolation refuses"
)]
fn without_a_check_the_two_policy_readings_agree() {
    let seen = run(Step::Rest);
    let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
    let faults = premises(&seen);
    assert!(faults.is_empty(), "{faults:#?}\n{seen:?}");
    assert_eq!(
        seen.after, seen.bound,
        "the policy changed with no step: {seen:?}"
    );
    assert_eq!(
        seen.nodes_after, seen.nodes_before,
        "a page moved with no step: {seen:?}"
    );
    assert_eq!(seen.refused, None);
}

/// The reading sees a replaced policy: a strict re-application of the bound mask under
/// `MPOL_PREFERRED` succeeds over the same pages, and the second reading then reports that mode
/// where the first reported `MPOL_BIND`.
#[test]
#[cfg_attr(
    miri,
    ignore = "opens the sysfs node topology, which Miri's isolation refuses"
)]
fn a_strict_reapplication_under_another_mode_is_read_back_as_that_mode() {
    let seen = run(Step::Replace);
    let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
    let faults = premises(&seen);
    assert!(faults.is_empty(), "{faults:#?}\n{seen:?}");
    assert_eq!(
        seen.answer,
        Ok(()),
        "the strict re-application refused pages on the bound node: {seen:?}"
    );
    assert_eq!(
        seen.after.map(|(mode, _)| mode),
        Ok(libc::MPOL_PREFERRED),
        "the reading did not report the replaced mode: {seen:?}"
    );
    assert_ne!(
        seen.after, seen.bound,
        "the reading did not change: {seen:?}"
    );
}
