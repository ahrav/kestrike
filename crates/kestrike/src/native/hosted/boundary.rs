//! The C boundary of the hosted client: the records of `kestrike.h`, the checks of what a C caller passes, the token tables and one function for each exported call. The C interface's crate holds the exported items alone, each one guarded call of a function here.
//!
//! The boundary adds no meaning to the handle's calls but in one place, in a start: a start whose places for each entry the boundary could not reserve returns the number of `entries`, which otherwise names the handle's own refusal of that field (THE PLACES STAND AHEAD OF THE NATIVE BRING-UP in `calls`). A call returns [`OK`], [`REFUSED`] for an argument the boundary itself refused, or [`PANICKED`]; a start alone returns more, its start error's number, under that reading for `entries`. Whether a start returns a runtime, a refusal or a containment is the handle's own decision, which the boundary neither makes nor repeats: where the hosted start ends with its network function in reach, or its release is contained, the hosted start returns contained, and the boundary's call returns [`START_CONTAINED`] with the stages that start holds written and no token. The version call is the one exception: it returns the ABI's generation, [`VERSION`], and zero where its body panicked, a number no generation holds, so its answer is no status. What else a call of the handle answers is a member of the call's out-record: an optional value under a presence member, an enumeration under its number. Each submodule states the invariants it owns: the layouts and the numbers, the checks, the build of the handle's configuration, the reads behind a caller's pointer, the tables, the lifecycle calls and the request calls.
//!
//! A configuration record whose two head words are not the library's own is refused as the configuration's start error, under [`START_CONFIG_RECORD`]: the boundary writes no other number for that mismatch, and a start refused there has read the two words alone.
//!
//! NOT KEPT, of the paragraph on what the boundary adds, that a start alone returns more than the three: a stop of a runtime that a containment was told of ahead of the call returns [`STOP_CONTAINED`], in `native::hosted::boundary::calls_tests::ok_from_a_stop_says_that_the_stop_read_its_release`. [`STOP_CONTAINED`] is the one number more that a stop returns: it says that the stop returned on a containment's notice, with its report written.

mod abi;
mod calls;
#[cfg(all(test, not(loom)))]
mod calls_tests;
mod checks;
mod configuration;
#[cfg(all(test, not(loom)))]
mod configuration_tests;
mod reads;
mod requests;
#[cfg(all(test, not(loom)))]
mod requests_tests;
mod tables;

#[cfg(kani)]
mod verification {
    //! The proofs of the boundary's checks, each over every value of the words and the address a C caller can pass.
    //!
    //! `one_size_and_one_version_are_admitted_the_library_s_own` holds the head words' check and the counters' size check to equalities: the library's own pair is admitted, and any two admitted pairs are one pair. `an_enumerator_word_numbers_one_member_or_nothing_and_zero_numbers_nothing` holds the five enumerations a caller passes in, both ways: a word that numbers a member is that member's own number, every member's number names it, zero numbers nothing, and a presence member is never zero. Of the supervisors it builds the parking one alone, since the controller one holds two open files: a word that numbers the controller supervisor is held to be neither zero nor the parking one's number and to be the one word that numbers it, and the cases hold it to the controller's own. `a_list_is_read_from_a_placed_pointer_within_its_cap_and_an_empty_one_from_any` holds the count a list is read with: zero for a count of zero at any address, the stated count where it is within the cap and the address is neither null nor off the element's alignment, and no read otherwise. It is proved at four element types, one of each alignment the boundary passes a pointer at: a byte's one, a peer's two, a pool's four and a client's eight; the out-records and the configuration record stand on four or on eight. No other instance is proved.
    //!
    //! Each of these three harnesses holds a cover on each branch its assertions guard, the admitted ones among them, so a passing run shows that each assertion ran.
    //!
    //! Bounds of the checks' three proofs: no unwinding bound is set. Each check is a function of at most three words, and the proofs hold three loops, each over a fixed list of an enumeration's members, six pool kinds, two page sizes and one key function, which the solver unwinds whole. The proofs read no memory behind an address: the reads the checks admit are the interpreter lane's cases.
    //!
    //! The proofs of the token tables run a history against a shadow model. `a_loan_s_token_names_its_loan_until_it_is_spent_and_nothing_after` holds a handle's loans: a loan is held in a free place under a generation that is never zero and that no earlier loan of the place carried; a token takes its loan out, puts it back and spends it exactly while it names the place's own generation, a loan that is out is neither taken out nor spent again, and a spent token names nothing, also once its place holds a later loan. `a_kept_value_is_released_once_by_its_own_ticket_and_by_no_other` holds the kept completions: a value is kept in the empty place of its ticket's entry, is handed back for an entry outside the table or a place that holds one, and is released once, by the generation it was kept under and by no other. Each of the two holds covers of the histories its property turns on, and not of each asserted branch: for the loans, that a place held a second loan under a later generation, that a spent token was tried on that later loan, that a token which differs from a held loan's in its high half alone was tried, and that a spent token's `back` met its place's later loan while that loan was out; for the kept values, that a ticket of another generation released nothing kept and that a second value was handed back for a place that held one. The two run one thread over a table's own steps: the lookup of a runtime's and of a handle's token ahead of a table is the lifecycle calls', held by their cases, and what a second call meets while a loan is out under the tables' lock is the request cases'. Each builds its table through the table's one constructor, which returns the allocator's refusal, and a run in which that gives no table ends there; the covers witness histories behind a table that was built, and the refusal itself is the cases'.
    //!
    //! Bounds of the two: two places; [`LOAN_STEPS`] symbolic steps for the loans and [`STEPS`] for the kept values, each harness at an unwinding of its steps plus one; a token's slot and a ticket's entry range one past the table, since a wider index names no place, and a generation over every value of its 64 bits, so a history reaches a place's second loan, a stale token of its first and a token whose low half alone is a held loan's. The loans' fifth step lets a spent token's `back` meet its place's later loan while that loan is out, which four steps reach only while the later loan is held. The record array the loans stand on has proofs of its own, of its generations and its retirement; a loan's place is not retired within these bounds. Six checks of each of the two read unreachable, each an overflow check inside the standard library's own code (a vector's growth, the allocator's, a pointer's alignment test, an absolute difference and a format's arguments) and none an assertion of a harness.

    use super::super::config::{KeyFunction, Supervision};
    use super::abi::{self, Client, Config, CountersRecord, Peer, Pool, VERSION};
    use super::checks::{counted, head_words, placed, sized};
    use super::tables::{Kept, Loans};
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
        if let Some(function) = abi::key_function_of(word) {
            assert!(abi::key_function(function) == word && word != 0);
        }
        let parking = abi::supervisor(&Supervision::Parking);
        if let Some(controlled) = abi::supervisor_of(word) {
            assert!(word != 0 && (word == parking) != controlled);
        }
        assert!(abi::supervisor_of(parking) == Some(false));
        let other: u32 = kani::any();
        if abi::supervisor_of(word) == Some(true) && abi::supervisor_of(other) == Some(true) {
            assert!(word == other);
        }
        kani::cover!(
            abi::supervisor_of(word) == Some(true) && abi::supervisor_of(other) == Some(true),
            "two words number the controller supervisor"
        );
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
        for function in [KeyFunction::KeyNumber] {
            // Names every key function with no catch-all arm, so a later member stops the proof's build until the list above holds it.
            match function {
                KeyFunction::KeyNumber => {}
            }
            assert!(abi::key_function_of(abi::key_function(function)) == Some(function));
        }
        let present: bool = kani::any();
        assert!(abi::no_iommu_of(abi::no_iommu(present)) == Some(present));
        assert!(abi::presence(present) != 0 && abi::presence(present) != abi::presence(!present));
        kani::cover!(abi::pool_kind_of(word).is_some(), "a word numbers a kind");
        kani::cover!(abi::page_of(word).is_some(), "a word numbers a page size");
        kani::cover!(abi::no_iommu_of(word).is_some(), "a word numbers a stand");
        kani::cover!(
            abi::key_function_of(word).is_some(),
            "a word numbers a key function"
        );
        kani::cover!(
            abi::supervisor_of(word) == Some(false),
            "a word numbers the parking supervisor"
        );
        kani::cover!(
            abi::supervisor_of(word) == Some(true),
            "a word numbers the controller supervisor"
        );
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

    /// Steps of one symbolic history of the kept values' table.
    const STEPS: usize = 4;

    /// Steps of one symbolic history of the loans' table: one more, so a spent token's `back` meets its place's later loan while that loan is out.
    const LOAN_STEPS: usize = 5;

    /// Places of a table.
    const PLACES: usize = 2;

    /// One place of a handle's loans as the shadow model holds it.
    #[derive(Clone, Copy, PartialEq)]
    enum Place {
        Free,
        Held(u8),
        Out,
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn a_loan_s_token_names_its_loan_until_it_is_spent_and_nothing_after() {
        let Some(mut loans) = Loans::<u8>::try_new(PLACES as u32) else {
            return;
        };
        // Each place with the generation its loan carries, or its next loan will.
        let mut shadow = [(Place::Free, 1u64); PLACES];
        let (mut again, mut stale, mut aliased, mut returned) = (false, false, false, false);
        for _ in 0..LOAN_STEPS {
            let (slot, generation, value): (u32, u64, u8) = kani::any();
            kani::assume(slot <= PLACES as u32);
            let step: u8 = kani::any();
            let named = shadow.get(slot as usize).copied();
            let named = named.filter(|(_, carried)| *carried == generation);
            let held = named.and_then(|(place, _)| match place {
                Place::Held(loan) => Some(loan),
                Place::Free | Place::Out => None,
            });
            let out = named.is_some_and(|(place, _)| place == Place::Out);
            // The generation of the loan the token's place holds, where it holds one.
            let later = shadow
                .get(slot as usize)
                .and_then(|(place, carried)| matches!(place, Place::Held(_)).then_some(*carried));
            if step != 0 {
                // A step that takes the token. One of an earlier loan of its place was issued there and spent; one that differs from the held loan's in its high half alone was never issued.
                stale |= later.is_some_and(|carried| generation != 0 && generation < carried);
                aliased |= later.is_some_and(|carried| {
                    generation != carried && generation as u32 == carried as u32
                });
                // A spent token's `back`, while its place's later loan is out for a write.
                returned |= step == 2
                    && generation != 0
                    && shadow.get(slot as usize).is_some_and(|(place, carried)| {
                        *place == Place::Out && generation < *carried
                    });
            }
            match step {
                0 => match loans.hold(value) {
                    Ok((slot, generation)) => {
                        let place = &mut shadow[slot as usize];
                        assert!(
                            place.0 == Place::Free,
                            "a loan held in a place that is not free"
                        );
                        assert!(place.1 == generation && generation != 0);
                        again |= generation > 1;
                        place.0 = Place::Held(value);
                    }
                    Err(back) => {
                        assert!(back == value);
                        assert!(shadow.iter().all(|(place, _)| *place != Place::Free));
                    }
                },
                1 => {
                    assert!(loans.out(slot, generation) == held);
                    if held.is_some() {
                        shadow[slot as usize].0 = Place::Out;
                    }
                }
                2 => match loans.back(slot, generation, value) {
                    Ok(()) => {
                        assert!(out, "a loan put back into a place whose loan is not out");
                        shadow[slot as usize].0 = Place::Held(value);
                    }
                    Err(back) => assert!(back == value && !out),
                },
                _ => {
                    assert!(loans.spend(slot, generation) == held);
                    if held.is_some() {
                        shadow[slot as usize] = (Place::Free, generation + 1);
                    }
                }
            }
        }
        kani::cover!(
            again,
            "a place holds a second loan under a later generation"
        );
        kani::cover!(stale, "a spent token is tried on its place's later loan");
        kani::cover!(
            aliased,
            "a token that differs from a held loan's in its high half alone is tried"
        );
        kani::cover!(
            returned,
            "a spent token's back meets its place's later loan while that loan is out"
        );
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn a_kept_value_is_released_once_by_its_own_ticket_and_by_no_other() {
        let Some(mut kept) = Kept::<u8>::try_new(PLACES as u32) else {
            return;
        };
        let mut shadow: [Option<(u64, u8)>; PLACES] = [None; PLACES];
        let (mut other, mut twice) = (false, false);
        for _ in 0..STEPS {
            let (entry, generation, value): (u32, u64, u8) = kani::any();
            kani::assume(entry <= PLACES as u32);
            let place = shadow.get(entry as usize).copied();
            if kani::any() {
                match kept.keep(entry, generation, value) {
                    Ok(stands) => {
                        assert!(*stands == value && place == Some(None));
                        shadow[entry as usize] = Some((generation, value));
                    }
                    Err(back) => {
                        assert!(back == value && !matches!(place, Some(None)));
                        twice |= place.is_some();
                    }
                }
            } else {
                let own = place.flatten().filter(|(under, _)| *under == generation);
                assert!(kept.release(entry, generation) == own.map(|(_, value)| value));
                other |= own.is_none() && place.flatten().is_some();
                if own.is_some() {
                    shadow[entry as usize] = None;
                }
            }
        }
        kani::cover!(
            other,
            "a ticket of another generation releases nothing kept"
        );
        kani::cover!(
            twice,
            "a second value is handed back for a place that holds one"
        );
    }
}

pub use abi::{
    ABSENT, CANCEL_ENDED, CANCEL_NOTHING, Client, Completion, Config, CountersRecord, HandleToken,
    LIST_CAP, LendResult, LoanToken, OK, PANICKED, PATH_CAP, PRESENT, Peer, PeerRow, Pool, Put,
    REFUSED, RekeyResult, RuntimeToken, STAGES, START_CONFIG_RECORD, START_CONTAINED,
    START_STARTED, STOP_CONTAINED, Slot, StartResult, StopReport, SubmitResult, TAKEN_DONE,
    TAKEN_GONE, TAKEN_PENDING, Taken, Ticket, VERSION, admitted, cancelled, cause, key_function,
    key_function_of, no_iommu, no_iommu_of, outcome, page, page_of, pool_kind, pool_kind_of,
    presence, rekeyed, release_stage, session_state, start_error, supervisor, supervisor_of, taken,
};
pub use calls::{Guarded, counters, counters_peers, guarded, handle, now_us, start, stop, version};
pub use requests::{
    cancel, completion_release, get, invalidate, lend, lent_put, lent_release, lent_write, rekey,
    take, wait,
};
