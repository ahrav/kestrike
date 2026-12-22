//! A capture pass emits the t0 membership once, saves removed unvisited members in the bounded side list, and
//! is abandoned by an overflow of that list.
//!
//! A slot belongs to a capture pass's snapshot exactly when its step is nonzero and at most `t0`; the walk's
//! emitted entries plus the side list equal that membership; and a removal that needs saving and would pass
//! the side list's bound of entries or of extent words abandons the pass, which keeps what it saved and
//! refuses every progress call `Abandoned` until `finish` hands the saved entries over.
//!
//! Every test drives the capture core (`Capture`) beside a membership table kept here. The table gives each
//! insertion the next step, as the storage's `insert_step` does, and every expected value is computed from the
//! table: the snapshot is the table's members with a step in `1..=t0` when the pass starts, a removal is
//! expected to be saved exactly when its member is in that snapshot and the cursor has not passed its slot,
//! and the side list's expected content is the saved removals in the order they were made.
//!
//! - The membership, walked slot by slot (`visit`) and in runs (`batch`, `advance`, with the caller's emission
//!   rule applied here): members inserted before and after `t0`, a slot reused after `t0`, and removals of a
//!   snapshot member ahead of the cursor, at the cursor, behind the cursor, and of a member inserted after
//!   `t0`. Emitted plus saved equals the snapshot, each entry once.
//! - The entry bound: a side list of two entries takes two removals and stays live; the third removal that
//!   needs saving abandons the pass. The word bound: a side list of three extent words takes removals of two
//!   words and one word and stays live; the next removal's word abandons the pass while the list holds fewer
//!   entries than its entry bound. One removal whose own words pass the bound abandons a pass that saved
//!   nothing. After each overflow `submission_allowed`, `batch`, `advance`, `take_saved`, `side_len` and
//!   `visit` refuse `Abandoned`, a later removal is not saved, and `finish` returns exactly the entries saved
//!   before the overflow.
//!   Controls: the same removals under a bound one entry or one word larger save every removal, keep the pass
//!   live and end with emitted plus saved equal to the snapshot.

use super::super::extent::ExtentLocator;
use super::capture::{Capture, CaptureEntry, CaptureEpoch, CaptureError, SideCap};
use super::capture_tests::entry;

/// The membership the pass captures: each slot's step and entry, and the step the last insertion took.
struct Table {
    slots: Vec<Option<(u64, CaptureEntry)>>,
    clock: u64,
}

impl Table {
    fn new(slots: usize) -> Self {
        Self {
            slots: vec![None; slots],
            clock: 0,
        }
    }

    #[unit_fixture]
    /// Inserts a member with `words` extent words into the empty `slot` at the next step, which is also its
    /// incarnation, so a slot's second member differs from its first.
    fn insert(&mut self, slot: usize, words: usize) -> CaptureEntry {
        assert!(self.slots[slot].is_none(), "premise: slot {slot} is empty");
        self.clock += 1;
        let mut member = entry(slot, self.clock as u32, 0);
        member.extents = (0..words)
            .map(|word| {
                ExtentLocator::new((slot * 16 + word) as u64, 1)
                    .expect("premise: a small locator")
                    .bits()
            })
            .collect();
        self.slots[slot] = Some((self.clock, member.clone()));
        member
    }

    /// The members with a step in `1..=t0`, in slot order.
    fn snapshot(&self, t0: u64) -> Vec<CaptureEntry> {
        self.slots
            .iter()
            .flatten()
            .filter(|(step, _)| *step != 0 && *step <= t0)
            .map(|(_, member)| member.clone())
            .collect()
    }
}

/// One pass over a table: the core, the table, and what the table's rule expects of the pass.
struct Pass {
    capture: Capture,
    table: Table,
    t0: u64,
    /// The snapshot: the table's members with a step in `1..=t0` at the start.
    snapshot: Vec<CaptureEntry>,
    /// Slots the walk has passed.
    cursor: usize,
    /// Entries the walk emitted, in order.
    emitted: Vec<CaptureEntry>,
    /// Removals expected in the side list, in order.
    saved: Vec<CaptureEntry>,
}

impl Pass {
    /// Starts a pass at the table's current step over all its slots.
    fn start(table: Table, cap: SideCap) -> Self {
        let t0 = table.clock;
        let snapshot = table.snapshot(t0);
        let slots = table.slots.len();
        let mut capture = Capture::default();
        assert_eq!(
            capture.start(
                (t0, CaptureEpoch::default()),
                slots,
                snapshot.len(),
                slots,
                true,
                cap
            ),
            Ok(1),
            "premise: the pass starts"
        );
        Self {
            capture,
            table,
            t0,
            snapshot,
            cursor: 0,
            emitted: Vec::new(),
            saved: Vec::new(),
        }
    }

    #[unit_fixture]
    /// Whether the table's rule puts `slot`'s member in the snapshot and the walk has not passed it.
    fn expects_save(&self, slot: usize) -> bool {
        self.table.slots[slot]
            .as_ref()
            .is_some_and(|(step, _)| *step != 0 && *step <= self.t0 && slot >= self.cursor)
    }

    /// Removes `slot`'s member as the storage does: the entry goes to `removed` with its step before the
    /// slot empties. Returns the entry and whether the core said it needs saving.
    fn remove(&mut self, slot: usize) -> (CaptureEntry, bool) {
        let (step, member) = self.table.slots[slot]
            .take()
            .expect("premise: the slot holds a member");
        let asked = self.capture.needs_save(step, slot);
        self.capture.removed(step, member.clone());
        (member, asked)
    }

    #[unit_fixture]
    /// A removal the table's rule expects in the side list, checked against the core's answer.
    fn remove_saved(&mut self, slot: usize) {
        assert!(
            self.expects_save(slot),
            "premise: slot {slot} holds an unvisited snapshot member"
        );
        let (member, asked) = self.remove(slot);
        assert!(
            asked,
            "an unvisited snapshot member in slot {slot} needs saving"
        );
        self.saved.push(member);
    }

    #[unit_fixture]
    /// A removal the table's rule keeps out of the side list, checked against the core's answer.
    fn remove_unsaved(&mut self, slot: usize) {
        assert!(
            !self.expects_save(slot),
            "premise: slot {slot} holds a member inserted after t0 or already visited"
        );
        let (_, asked) = self.remove(slot);
        assert!(
            !asked,
            "the member in slot {slot} is outside the snapshot or already emitted, so it is not saved"
        );
    }

    /// Visits the cursor's slot and checks what the core emits against the table's rule.
    fn visit(&mut self) {
        let slot = self.cursor;
        let member = self.table.slots[slot].clone();
        let expected = member
            .clone()
            .filter(|(step, _)| *step != 0 && *step <= self.t0)
            .map(|(_, member)| member);
        let got = self.capture.visit(slot, member);
        assert_eq!(
            got,
            Ok(expected.clone()),
            "slot {slot} is emitted exactly when its step lies in 1..=t0"
        );
        self.emitted.extend(expected);
        self.cursor += 1;
    }

    /// Walks the next run of at most `max` slots as the storage's caller does: `batch` names the run and
    /// `t0`, the caller emits each member of the run with a step in `1..=t0`, and `advance` moves the cursor.
    fn run(&mut self, max: usize) {
        let end = (self.cursor + max).min(self.table.slots.len());
        let named = self.capture.batch(max);
        assert_eq!(
            named,
            Ok((self.t0, self.cursor..end)),
            "batch names t0 and the next run of at most {max} slots from the cursor"
        );
        let (t0, run) = named.expect("judged above");
        for slot in run {
            if let Some((step, member)) = &self.table.slots[slot]
                && *step != 0
                && *step <= t0
            {
                self.emitted.push(member.clone());
            }
        }
        assert_eq!(
            self.capture.advance(end),
            Ok(()),
            "advance moves the cursor past the run"
        );
        self.cursor = end;
    }

    #[unit_fixture]
    /// The end of a walk that passed every slot: the side list holds the saved removals in order, and emitted
    /// plus saved is the snapshot, each entry once.
    fn judge_membership(mut self) {
        assert_eq!(
            self.cursor,
            self.table.slots.len(),
            "premise: the walk passed every slot"
        );
        assert_eq!(
            self.capture.batch(1),
            Ok((self.t0, self.cursor..self.cursor)),
            "the run is empty once the cursor reached the slot count"
        );
        assert_eq!(
            self.capture.side_len(),
            Ok(self.saved.len()),
            "the side list holds one entry per saved removal"
        );
        let taken = self.capture.take_saved();
        assert_eq!(
            taken,
            Ok(self.saved.clone()),
            "take_saved returns the removed unvisited snapshot members"
        );
        let mut all = self.emitted.clone();
        all.extend(taken.expect("judged above"));
        all.sort_by_key(CaptureEntry::slot);
        assert_eq!(
            all, self.snapshot,
            "emitted plus saved equals the t0 membership, each entry once"
        );
        assert_eq!(
            self.capture.submission_allowed(),
            Ok(()),
            "a pass that stayed inside its side list is not abandoned"
        );
    }

    #[unit_fixture]
    /// The state after an overflow: every progress call refuses `Abandoned`, a later removal is not saved, and
    /// `finish` hands over exactly the entries saved before the overflow.
    fn judge_abandoned(mut self, later: usize) {
        let capture = &mut self.capture;
        assert_eq!(
            capture.submission_allowed(),
            Err(CaptureError::Abandoned),
            "a removal past the side list's bound abandons the pass, so a submission is refused"
        );
        assert_eq!(
            capture.batch(2).map(|_| ()),
            Err(CaptureError::Abandoned),
            "batch fails Abandoned after the overflow"
        );
        assert_eq!(
            capture.advance(self.cursor),
            Err(CaptureError::Abandoned),
            "advance fails Abandoned after the overflow"
        );
        assert_eq!(
            capture.take_saved().map(|_| ()),
            Err(CaptureError::Abandoned),
            "take_saved fails Abandoned after the overflow"
        );
        assert_eq!(
            capture.side_len(),
            Err(CaptureError::Abandoned),
            "the side list is not read from an abandoned pass"
        );
        assert_eq!(
            capture.visit(self.cursor, None),
            Err(CaptureError::Abandoned),
            "the walk stops after the overflow"
        );
        assert_eq!(
            capture.check_counter(1),
            Ok(()),
            "premise: the abandoned pass is still the pass in flight"
        );
        assert!(
            self.expects_save(later),
            "premise: slot {later} holds an unvisited snapshot member"
        );
        let (_, asked) = self.remove(later);
        assert!(!asked, "an abandoned pass saves no later removal");
        assert_eq!(
            self.capture.submission_allowed(),
            Err(CaptureError::Abandoned),
            "the pass stays abandoned until finish"
        );
        assert_eq!(
            self.capture.finish(),
            self.saved,
            "finish hands over exactly the entries saved before the overflow"
        );
        assert_eq!(
            self.capture.submission_allowed(),
            Err(CaptureError::Idle),
            "finish ends the abandoned pass"
        );
    }
}

#[unit_fixture]
/// Eight slots: members in 0, 1, 2, 4 and 6 at steps 1 to 5, and slots 3, 5 and 7 empty.
fn eight_slots() -> Table {
    let mut table = Table::new(8);
    for slot in [0, 1, 2, 4, 6] {
        table.insert(slot, 1);
    }
    table
}

#[unit_fixture]
/// Six slots: members in 0 to 4 at steps 1 to 5, slot `s` holding `words[s]` extent words, and slot 5 empty.
fn six_slots(words: [usize; 5]) -> Table {
    let mut table = Table::new(6);
    for (slot, words) in words.into_iter().enumerate() {
        table.insert(slot, words);
    }
    table
}

const ROOMY: SideCap = SideCap {
    entries: 2,
    words: 8,
};

#[test]
fn a_slot_by_slot_walk_and_its_side_list_give_the_t0_membership_once() {
    let mut pass = Pass::start(eight_slots(), ROOMY);
    assert_eq!(
        (pass.t0, pass.snapshot.len()),
        (5, 5),
        "premise: five members at t0"
    );
    // A member inserted after t0 into a slot the walk has not reached.
    pass.table.insert(3, 1);
    // A snapshot member ahead of the cursor leaves: saved.
    pass.remove_saved(4);
    pass.visit();
    // A snapshot member the walk already emitted leaves: not saved again.
    pass.remove_unsaved(0);
    pass.visit();
    // The member inserted after t0 leaves, and its slot takes another after t0.
    pass.remove_unsaved(3);
    pass.table.insert(3, 1);
    pass.visit();
    pass.visit();
    pass.visit();
    pass.table.insert(5, 1);
    pass.visit();
    // A snapshot member leaves while the cursor stands at its slot: saved.
    assert_eq!(pass.cursor, 6, "premise: the cursor stands at slot 6");
    pass.remove_saved(6);
    pass.visit();
    pass.visit();
    assert_eq!(
        (pass.emitted.len(), pass.saved.len()),
        (3, 2),
        "premise: three members emitted and two saved"
    );
    pass.judge_membership();
}

#[test]
fn a_walk_in_runs_and_its_side_list_give_the_t0_membership_once() {
    let mut pass = Pass::start(eight_slots(), ROOMY);
    pass.table.insert(5, 1);
    // A snapshot member ahead of the first run leaves: saved.
    pass.remove_saved(6);
    pass.run(4);
    // A snapshot member behind the cursor leaves, then a member inserted after t0 ahead of it: neither is saved.
    pass.remove_unsaved(1);
    pass.table.insert(7, 1);
    pass.remove_unsaved(7);
    // A snapshot member leaves while the cursor stands at its slot, where the next run starts: saved.
    assert_eq!(pass.cursor, 4, "premise: the cursor stands at slot 4");
    pass.remove_saved(4);
    pass.run(3);
    pass.run(3);
    assert_eq!(
        (pass.emitted.len(), pass.saved.len()),
        (3, 2),
        "premise: three members emitted and two saved"
    );
    pass.judge_membership();
}

#[unit_fixture]
/// The removals of both overflow cases: slot 0 is emitted, then the members of slots 1, 2 and 3 leave
/// ahead of the cursor. Returns the pass with the first two saved and the third removal made.
fn three_removals(words: [usize; 5], cap: SideCap) -> (Pass, CaptureEntry, bool) {
    let mut pass = Pass::start(six_slots(words), cap);
    pass.visit();
    pass.remove_saved(1);
    pass.remove_saved(2);
    assert_eq!(
        (pass.capture.submission_allowed(), pass.capture.side_len()),
        (Ok(()), Ok(2)),
        "two saved removals inside both bounds keep the pass live"
    );
    assert!(
        pass.expects_save(3),
        "premise: slot 3 holds an unvisited snapshot member"
    );
    let (third, asked) = pass.remove(3);
    (pass, third, asked)
}

#[test]
fn a_removal_past_the_entry_bound_abandons_the_pass_and_finish_keeps_what_was_saved() {
    let cap = SideCap {
        entries: 2,
        words: 64,
    };
    let (pass, _, asked) = three_removals([1; 5], cap);
    assert!(asked, "premise: the third removal needs saving");
    assert_eq!(pass.saved.len(), cap.entries, "premise: the list is full");
    pass.judge_abandoned(4);
}

#[test]
fn a_removal_past_the_word_bound_abandons_the_pass_and_finish_keeps_what_was_saved() {
    let cap = SideCap {
        entries: 5,
        words: 3,
    };
    let (pass, third, asked) = three_removals([1, 2, 1, 1, 1], cap);
    assert!(asked, "premise: the third removal needs saving");
    let held: usize = pass.saved.iter().map(|saved| saved.extents.len()).sum();
    assert!(
        pass.saved.len() < cap.entries && held == cap.words && third.extents.len() == 1,
        "premise: the list holds its word bound in fewer entries than its entry bound"
    );
    pass.judge_abandoned(4);
}

#[test]
fn a_removal_whose_own_words_pass_the_bound_abandons_a_pass_that_saved_nothing() {
    let cap = SideCap {
        entries: 5,
        words: 3,
    };
    let mut pass = Pass::start(six_slots([1, 1, 4, 1, 1]), cap);
    pass.visit();
    assert!(
        pass.expects_save(2),
        "premise: slot 2 holds an unvisited snapshot member"
    );
    let (wide, asked) = pass.remove(2);
    assert!(asked, "premise: the removal needs saving");
    assert!(
        pass.saved.is_empty() && wide.extents.len() > cap.words,
        "premise: one entry of more words than the bound, and nothing saved"
    );
    pass.judge_abandoned(3);
}

#[unit_fixture]
/// The control's end: the third removal was saved, the pass is live, and the rest of the walk gives the
/// snapshot.
fn judge_saved(mut pass: Pass, third: CaptureEntry, asked: bool) {
    assert!(asked, "premise: the third removal needs saving");
    pass.saved.push(third);
    assert_eq!(
        (pass.capture.submission_allowed(), pass.capture.side_len()),
        (Ok(()), Ok(3)),
        "a removal inside both bounds is saved and the pass goes on"
    );
    pass.run(2);
    pass.run(8);
    assert_eq!(
        (pass.emitted.len(), pass.saved.len()),
        (2, 3),
        "premise: two members emitted and three saved"
    );
    pass.judge_membership();
}

#[test]
fn sibling_the_same_removals_inside_the_entry_bound_are_all_saved() {
    let cap = SideCap {
        entries: 3,
        words: 64,
    };
    let (pass, third, asked) = three_removals([1; 5], cap);
    judge_saved(pass, third, asked);
}

#[test]
fn sibling_the_same_removals_inside_the_word_bound_are_all_saved() {
    let cap = SideCap {
        entries: 5,
        words: 4,
    };
    let (pass, third, asked) = three_removals([1, 2, 1, 1, 1], cap);
    judge_saved(pass, third, asked);
}
