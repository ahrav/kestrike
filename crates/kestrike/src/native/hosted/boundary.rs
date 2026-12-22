//! The C boundary of the hosted client: the records of `kestrike.h`, the checks of what a C caller passes, the token tables and one function for each exported call. The C interface's crate holds the exported items alone, each one guarded call of a function here.
//!
//! The boundary adds no meaning to the handle's calls but in one place: a start whose refused stage's release is held in the device's reach holds its calling thread and returns nothing, where the handle's start returns that refusal to a Rust caller, who reads its release (HELD IN REACH, NO RETURN in `calls`). A call returns [`OK`], [`REFUSED`] for an argument the boundary itself refused, or [`PANICKED`]; a start alone returns more, its start error's number. The version call is the one exception: it returns the ABI's generation, [`VERSION`], and zero where its body panicked, a number no generation holds, so its answer is no status. What else a call of the handle answers is a member of the call's out-record: an optional value under a presence member, an enumeration under its number. Each submodule states the invariants it owns: the layouts and the numbers, the checks, the build of the handle's configuration, the tables and the calls.
//!
//! A configuration record whose two head words are not the library's own is refused as the configuration's start error, under [`START_CONFIG_RECORD`]: the boundary writes no other number for that mismatch, and a start refused there has read the two words alone.

mod abi;
mod calls;
#[cfg(all(test, not(loom)))]
mod calls_tests;
mod checks;
mod configuration;
#[cfg(all(test, not(loom)))]
mod configuration_tests;
mod tables;

#[cfg(kani)]
mod verification {
    //! The proofs of the boundary's checks, each over every value of the words and the address a C caller can pass.
    //!
    //! `one_size_and_one_version_are_admitted_the_library_s_own` holds the head words' check and the counters' size check to equalities: the library's own pair is admitted, and any two admitted pairs are one pair. `an_enumerator_word_numbers_one_member_or_nothing_and_zero_numbers_nothing` holds the three enumerations a caller passes in, both ways: a word that numbers a member is that member's own number, every member's number names it, zero numbers nothing, and a presence member is never zero. `a_list_is_read_from_a_placed_pointer_within_its_cap_and_an_empty_one_from_any` holds the count a list is read with: zero for a count of zero at any address, the stated count where it is within the cap and the address is neither null nor off the element's alignment, and no read otherwise. It is proved at four element types, one of each alignment the boundary passes a pointer at: a byte's one, a peer's two, a pool's four and a client's eight; the out-records and the configuration record stand on four or on eight. No other instance is proved.
    //!
    //! Each harness holds a cover on each branch its assertions guard, the admitted ones among them, so a passing run shows that each assertion ran.
    //!
    //! Bounds: no unwinding bound is set. Each check is a function of at most three words, and the proofs hold two loops, each over a fixed list of an enumeration's members, six pool kinds and two page sizes, which the solver unwinds whole. The proofs read no memory behind an address: the reads the checks admit are the interpreter lane's cases.

    use super::abi::{self, Client, Config, CountersRecord, Peer, Pool, VERSION};
    use super::checks::{counted, head_words, placed, sized};
    use crate::storage::{HugepageSize, PoolKind};

    #[kani::proof]
    fn one_size_and_one_version_are_admitted_the_library_s_own() {
        let (size, version, other_size, other_version): (u32, u32, u32, u32) = kani::any();
        assert!(head_words(size_of::<Config>() as u32, VERSION));
        assert!(sized::<CountersRecord>(size_of::<CountersRecord>() as u32));
        if head_words(size, version) && head_words(other_size, other_version) {
            assert!(size == other_size && version == other_version);
        }
        if sized::<CountersRecord>(size) && sized::<CountersRecord>(other_size) {
            assert!(size == other_size);
        }
        kani::cover!(
            head_words(size, version) && head_words(other_size, other_version),
            "two pairs of head words are admitted"
        );
        kani::cover!(
            sized::<CountersRecord>(size) && sized::<CountersRecord>(other_size),
            "two sizes of the counters' record are admitted"
        );
        kani::cover!(!head_words(size, VERSION), "another size is refused");
        kani::cover!(
            !head_words(size_of::<Config>() as u32, version),
            "another version is refused"
        );
    }

    #[kani::proof]
    fn an_enumerator_word_numbers_one_member_or_nothing_and_zero_numbers_nothing() {
        let word: u32 = kani::any();
        if let Some(kind) = abi::pool_kind_of(word) {
            assert!(abi::pool_kind(kind) == word && word != 0);
        }
        if let Some(size) = abi::page_of(word) {
            assert!(abi::page(size) == word && word != 0);
        }
        if let Some(allowed) = abi::no_iommu_of(word) {
            assert!(abi::no_iommu(allowed) == word && word != 0);
        }
        for kind in PoolKind::ALL {
            assert!(abi::pool_kind_of(abi::pool_kind(kind)) == Some(kind));
        }
        for size in [HugepageSize::TwoMiB, HugepageSize::OneGiB] {
            // Names every page size with no catch-all arm, so a later size stops the proof's build until the list above holds it.
            match size {
                HugepageSize::TwoMiB | HugepageSize::OneGiB => {}
            }
            assert!(abi::page_of(abi::page(size)) == Some(size));
        }
        let present: bool = kani::any();
        assert!(abi::no_iommu_of(abi::no_iommu(present)) == Some(present));
        assert!(abi::presence(present) != 0 && abi::presence(present) != abi::presence(!present));
        kani::cover!(abi::pool_kind_of(word).is_some(), "a word numbers a kind");
        kani::cover!(abi::page_of(word).is_some(), "a word numbers a page size");
        kani::cover!(abi::no_iommu_of(word).is_some(), "a word numbers a stand");
        kani::cover!(present, "a value is present");
        kani::cover!(!present, "a value is absent");
        kani::cover!(abi::pool_kind_of(word).is_none(), "a word numbers no kind");
    }

    /// The assertions of the list's proof at the element `T`, and whether the address can hold one.
    fn a_list_of<T>(address: usize, count: u32, cap: u32) -> bool {
        let pointer = address as *const T;
        let whole = address != 0 && address % align_of::<T>() == 0;
        assert!(placed(pointer) == whole);
        match counted(pointer, count, cap) {
            Some(read) => {
                assert!(read == count as usize && (count == 0 || (count <= cap && whole)))
            }
            None => assert!(count != 0 && (count > cap || !whole)),
        }
        whole
    }

    #[kani::proof]
    fn a_list_is_read_from_a_placed_pointer_within_its_cap_and_an_empty_one_from_any() {
        let (address, count, cap): (usize, u32, u32) = kani::any();
        let bytes = a_list_of::<u8>(address, count, cap);
        let peers = a_list_of::<Peer>(address, count, cap);
        let pools = a_list_of::<Pool>(address, count, cap);
        let clients = a_list_of::<Client>(address, count, cap);
        let within = count > 0 && count <= cap;
        kani::cover!(within && clients, "a list is read at every alignment");
        kani::cover!(within && bytes && !peers, "a list of bytes alone is read");
        kani::cover!(within && peers && !pools, "a list off a pool's alignment");
        kani::cover!(
            within && pools && !clients,
            "a list off a client's alignment"
        );
        kani::cover!(count == 0 && address == 0, "an empty list at no address");
        kani::cover!(
            count == 0 && bytes && !peers,
            "an empty list off an alignment"
        );
        kani::cover!(count > cap && clients, "a placed list above its cap");
        kani::cover!(
            count > cap && address == 0,
            "a list above its cap at no address"
        );
    }
}

pub use abi::{
    ABSENT, Client, Config, CountersRecord, HandleToken, LIST_CAP, OK, PANICKED, PATH_CAP, PRESENT,
    Peer, Pool, REFUSED, RuntimeToken, START_CONFIG_RECORD, START_STARTED, Slot, StartResult,
    StopReport, VERSION, no_iommu, no_iommu_of, outcome, page, page_of, pool_kind, pool_kind_of,
    presence, release_stage, start_error,
};
pub use calls::{Guarded, counters, guarded, handle, now_us, start, stop, version};
