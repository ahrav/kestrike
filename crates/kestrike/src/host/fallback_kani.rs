#[cfg(kani)]
mod verification {
    use super::super::fallback::{Account, Held, Verdict, decide};
    use crate::failover::serving::State;
    use crate::storage::{GateRefusal, LoadCause, LoadRefusal, MetadataOutcome, Slot};

    fn refusal() -> LoadRefusal {
        let refusal = match kani::any::<u8>() % 12 {
            0 => LoadRefusal::Limits,
            1 => LoadRefusal::Memory,
            2 => LoadRefusal::Bounds,
            3 => LoadRefusal::Key,
            4 => LoadRefusal::Slot,
            5 => LoadRefusal::Overlap,
            6 => LoadRefusal::Units,
            7 => LoadRefusal::Entries,
            8 => LoadRefusal::StaleWrite,
            9 => LoadRefusal::Unreadable,
            10 => LoadRefusal::Unrestorable,
            _ => LoadRefusal::OtherEncoding,
        };
        match refusal {
            LoadRefusal::Limits
            | LoadRefusal::Memory
            | LoadRefusal::Bounds
            | LoadRefusal::Key
            | LoadRefusal::Slot
            | LoadRefusal::Overlap
            | LoadRefusal::Units
            | LoadRefusal::Entries
            | LoadRefusal::StaleWrite
            | LoadRefusal::Unreadable
            | LoadRefusal::Unrestorable
            | LoadRefusal::OtherEncoding => refusal,
        }
    }

    fn outcome() -> MetadataOutcome {
        let slot = if kani::any() { Slot::A } else { Slot::B };
        let version: u16 = kani::any();
        let outcome = match kani::any::<u8>() % 17 {
            0 => MetadataOutcome::Bootstrapping,
            1 => MetadataOutcome::Unformatted,
            2 => MetadataOutcome::Open,
            3 => MetadataOutcome::SlotUnreadable { slot },
            4 => MetadataOutcome::Unsupported { slot, version },
            5 => MetadataOutcome::FormatMismatch,
            6 => MetadataOutcome::TiedRoots,
            7 => MetadataOutcome::StaleSession,
            8 => MetadataOutcome::Unfenced(GateRefusal::AuthorityLost),
            9 => MetadataOutcome::EntropyUnavailable,
            10 => MetadataOutcome::MetadataFailed,
            11 => MetadataOutcome::Collided,
            12 => MetadataOutcome::ForeignFormat { slot, version },
            13 => MetadataOutcome::OtherDevice,
            14 => MetadataOutcome::BlankDevice,
            15 => MetadataOutcome::RecordBehind,
            _ => MetadataOutcome::Unloadable(refusal()),
        };
        match outcome {
            MetadataOutcome::Bootstrapping
            | MetadataOutcome::Unformatted
            | MetadataOutcome::Open
            | MetadataOutcome::SlotUnreadable { .. }
            | MetadataOutcome::Unsupported { .. }
            | MetadataOutcome::FormatMismatch
            | MetadataOutcome::TiedRoots
            | MetadataOutcome::StaleSession
            | MetadataOutcome::RecordBehind
            | MetadataOutcome::Unfenced(_)
            | MetadataOutcome::EntropyUnavailable
            | MetadataOutcome::MetadataFailed
            | MetadataOutcome::Collided
            | MetadataOutcome::ForeignFormat { .. }
            | MetadataOutcome::OtherDevice
            | MetadataOutcome::BlankDevice
            | MetadataOutcome::Unloadable(_) => outcome,
        }
    }

    fn cause() -> Option<LoadCause> {
        let cause = match kani::any::<u8>() % 5 {
            0 => Some(LoadCause::Saved),
            1 => Some(LoadCause::Limit),
            2 => Some(LoadCause::Clock),
            3 => Some(LoadCause::Later),
            _ => None,
        };
        match cause {
            Some(LoadCause::Saved | LoadCause::Limit | LoadCause::Clock | LoadCause::Later)
            | None => cause,
        }
    }

    fn state() -> State {
        let state = match kani::any::<u8>() % 5 {
            0 => State::PreBoundary,
            1 => State::Recovering,
            2 => State::Serving,
            3 => State::Withdrawn,
            _ => State::Closed,
        };
        match state {
            State::PreBoundary
            | State::Recovering
            | State::Serving
            | State::Withdrawn
            | State::Closed => state,
        }
    }

    fn account() -> Account {
        Account {
            outcome: outcome(),
            cause: cause(),
            unread_units: kani::any(),
            failed_read: kani::any(),
            unread_blocks: kani::any(),
            authority: state(),
            identity: kani::any(),
            covered: kani::any(),
            cold_root: kani::any(),
            spent: kani::any(),
        }
    }

    fn failed(account: &Account) -> Option<Held> {
        if !matches!(account.outcome, MetadataOutcome::Unloadable(_)) {
            return Some(Held::Outcome);
        }
        if !matches!(account.cause, Some(LoadCause::Saved | LoadCause::Limit)) {
            return Some(Held::Cause);
        }
        if account.unread_units > 0 || account.failed_read || account.unread_blocks > 0 {
            return Some(Held::Unread);
        }
        if account.authority == State::Withdrawn || account.authority == State::Closed {
            return Some(Held::Authority);
        }
        if !account.identity {
            return Some(Held::Identity);
        }
        if !account.covered {
            return Some(Held::Coverage);
        }
        if !account.cold_root {
            return Some(Held::Root);
        }
        account.spent.then_some(Held::Spent)
    }

    #[kani::proof]
    #[kani::unwind(9)]
    fn the_decision_answers_as_the_reference_predicate() {
        let account = account();
        let verdict = decide(&account);
        let expected = match failed(&account) {
            Some(held) => Verdict::Hold(held),
            None => Verdict::Drop,
        };
        assert!(verdict == expected, "the verdict is the reference's");
        kani::cover!(
            verdict == Verdict::Drop && account.authority == State::PreBoundary,
            "a drop ahead of the fencing boundary"
        );
        kani::cover!(
            verdict == Verdict::Hold(Held::Unread)
                && account.unread_units == 0
                && !account.failed_read
                && account.unread_blocks > u64::from(u32::MAX),
            "a count of unread blocks above 32 bits holds alone"
        );
        kani::cover!(
            verdict == Verdict::Hold(Held::Outcome)
                && matches!(account.outcome, MetadataOutcome::Unfenced(_)),
            "a gate refusal holds"
        );
        kani::cover!(
            verdict == Verdict::Hold(Held::Spent),
            "a spent suffix holds alone"
        );
    }

    #[kani::proof]
    #[kani::unwind(9)]
    fn each_planted_account_differs_from_the_reference() {
        let account = account();
        let unread = Account {
            unread_blocks: u64::from(account.unread_blocks as u32),
            ..account
        };
        let unspent = Account {
            spent: false,
            ..account
        };
        kani::cover!(
            decide(&unread) == Verdict::Drop && failed(&account) == Some(Held::Unread),
            "a planted 32-bit count of unread blocks drops what the reference holds"
        );
        kani::cover!(
            decide(&unspent) == Verdict::Drop && failed(&account) == Some(Held::Spent),
            "a planted unspent suffix drops what the reference holds"
        );
    }
}
