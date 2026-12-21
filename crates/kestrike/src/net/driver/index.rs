//! What lets a turn step the operations its poll and the clock reached and no others: the pending operations' deadlines with the least first, the operations every turn steps, and the entry behind each of the engine's GET slots.
//!
//! Invariants owned by this module:
//!
//! - BOUNDED: every vector here is allocated once, at [`Index::new`], at the sizes [`Index::bytes`] counts, and no call grows one: the heap and the list of engaged operations hold an entry at most once, a turn's visit list holds each engaged operation, each due one and each slot a receive batch named, and its list of moved entries holds those and each entry of the waiting queue once.
//! - THE HEAP HOLDS WHAT ITS CALLER SET: an entry stands in the heap from [`Deadlines::set`] to [`Deadlines::clear`] under the deadline last set, and [`Deadlines::least`] and [`Deadlines::due`] read those alone. Which operations stand there is the driver's to keep.

/// The mark of an entry outside the heap, and of a GET slot no entry stands behind.
const NONE: u32 = u32::MAX;

/// Entries by deadline, the least first: a binary heap of entries with each entry's place in it, so an entry leaves from any place.
pub(super) struct Deadlines {
    /// The entries in heap order by `deadline_us`.
    heap: Vec<u32>,
    /// Each entry's index in `heap`, [`NONE`] outside it.
    place: Box<[u32]>,
    deadline_us: Box<[u64]>,
}

impl Deadlines {
    /// The bytes the allocator is asked for a heap of `entries`.
    fn bytes(entries: usize) -> usize {
        entries.saturating_mul(2 * size_of::<u32>() + size_of::<u64>())
    }

    fn new(entries: usize) -> Self {
        Self {
            heap: Vec::with_capacity(entries),
            place: vec![NONE; entries].into_boxed_slice(),
            deadline_us: vec![0; entries].into_boxed_slice(),
        }
    }

    /// Puts `entry` in the heap under `deadline_us`, or moves it there to that deadline.
    pub(super) fn set(&mut self, entry: u32, deadline_us: u64) {
        let at = match self.place[entry as usize] {
            NONE => {
                self.heap.push(entry);
                self.heap.len() - 1
            }
            at => at as usize,
        };
        self.deadline_us[entry as usize] = deadline_us;
        self.place[entry as usize] = at as u32;
        let at = self.rise(at);
        self.sink(at);
    }

    /// Takes `entry` out of the heap; an entry outside it stays outside.
    pub(super) fn clear(&mut self, entry: u32) {
        let at = self.place[entry as usize];
        if at == NONE {
            return;
        }
        self.place[entry as usize] = NONE;
        let last = self.heap.pop().expect("a placed entry stands in the heap");
        if last != entry {
            self.heap[at as usize] = last;
            self.place[last as usize] = at;
            let at = self.rise(at as usize);
            self.sink(at);
        }
    }

    /// Empties the heap.
    fn reset(&mut self) {
        for entry in self.heap.drain(..) {
            self.place[entry as usize] = NONE;
        }
    }

    /// The least deadline in the heap.
    pub(super) fn least(&self) -> Option<u64> {
        self.heap
            .first()
            .map(|&entry| self.deadline_us[entry as usize])
    }

    /// Appends to `into` each entry whose deadline is at or before `now_us`. The entries at or before a time form the top of the heap, so the walk reads those and their children alone.
    pub(super) fn due(&self, now_us: u64, into: &mut Vec<u32>) {
        let is_due = |at: usize| {
            (self.heap.get(at)).filter(|&&entry| self.deadline_us[entry as usize] <= now_us)
        };
        let mut next = into.len();
        into.extend(is_due(0));
        while let Some(&entry) = into.get(next) {
            next += 1;
            let at = self.place[entry as usize] as usize;
            into.extend(is_due(2 * at + 1));
            into.extend(is_due(2 * at + 2));
        }
    }

    fn key(&self, at: usize) -> (u64, u32) {
        let entry = self.heap[at];
        (self.deadline_us[entry as usize], entry)
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.heap.swap(a, b);
        self.place[self.heap[a] as usize] = a as u32;
        self.place[self.heap[b] as usize] = b as u32;
    }

    /// Moves the entry at `at` toward the top while it stands before its parent, and returns its place.
    fn rise(&mut self, mut at: usize) -> usize {
        while at > 0 {
            let parent = (at - 1) / 2;
            if self.key(parent) <= self.key(at) {
                break;
            }
            self.swap(parent, at);
            at = parent;
        }
        at
    }

    /// Moves the entry at `at` away from the top while a child stands before it.
    fn sink(&mut self, mut at: usize) {
        loop {
            let least = [2 * at + 1, 2 * at + 2]
                .into_iter()
                .filter(|&child| child < self.heap.len())
                .min_by_key(|&child| self.key(child));
            match least {
                Some(child) if self.key(child) < self.key(at) => {
                    self.swap(child, at);
                    at = child;
                }
                _ => break,
            }
        }
    }
}

/// The driver's index over its table.
pub(super) struct Index {
    /// The deadline of each pending operation.
    pub(super) deadlines: Deadlines,
    /// The entries every turn steps, each once: the operations that are not quiet, and behind a turn's last pass no others.
    pub(super) engaged: Vec<u32>,
    /// Whether an entry stands in `engaged`.
    listed: Box<[bool]>,
    /// The entry whose operation last held the engine's GET at each request slot, [`NONE`] before the first; a later operation of the slot replaces it, and a reader checks the operation it names.
    gets: Box<[u32]>,
    /// The entries one turn steps, in entry order.
    pub(super) visit: Vec<u32>,
    /// The entries the last turn stepped or took from the waiting queue, where that turn was narrow: every entry whose operation it admitted, ended or removed is among them.
    pub(super) moved: Vec<u32>,
    /// Whether the last turn stepped the whole table, or no turn ran yet: any entry may have moved.
    pub(super) whole: bool,
    /// The engine's count of decided GETs as the last turn left it.
    pub(super) decided: u64,
}

impl Index {
    /// The bytes the allocator is asked for the index of a table of `entries` over an engine of `slots` request slots whose poll receives `batch` datagrams.
    pub(super) fn bytes(entries: u32, slots: u32, batch: u32) -> usize {
        let (entries, slots, batch) = (entries as usize, slots as usize, batch as usize);
        Deadlines::bytes(entries)
            .saturating_add(entries.saturating_mul(size_of::<u32>() + size_of::<bool>()))
            .saturating_add(slots.saturating_mul(size_of::<u32>()))
            .saturating_add(Self::visits(entries, batch).saturating_mul(size_of::<u32>()))
            .saturating_add(Self::moves(entries, batch).saturating_mul(size_of::<u32>()))
    }

    /// The most entries one turn's visit list holds ahead of its sort: each engaged operation, each due one and each slot a receive batch named.
    fn visits(entries: usize, batch: usize) -> usize {
        entries.saturating_mul(2).saturating_add(batch)
    }

    /// The most entries one turn moves: those it visits and those its offers take from the waiting queue.
    fn moves(entries: usize, batch: usize) -> usize {
        Self::visits(entries, batch).saturating_add(entries)
    }

    pub(super) fn new(entries: u32, slots: u32, batch: u32) -> Self {
        let (entries, slots, batch) = (entries as usize, slots as usize, batch as usize);
        Self {
            deadlines: Deadlines::new(entries),
            engaged: Vec::with_capacity(entries),
            listed: vec![false; entries].into_boxed_slice(),
            gets: vec![NONE; slots].into_boxed_slice(),
            visit: Vec::with_capacity(Self::visits(entries, batch)),
            moved: Vec::with_capacity(Self::moves(entries, batch)),
            whole: true,
            decided: 0,
        }
    }

    /// Lists `entry` among the engaged operations, once.
    pub(super) fn engage(&mut self, entry: u32) {
        if !std::mem::replace(&mut self.listed[entry as usize], true) {
            self.engaged.push(entry);
        }
    }

    /// Keeps of the engaged operations those `engaged` still names.
    pub(super) fn keep(&mut self, mut engaged: impl FnMut(u32) -> bool) {
        let listed = &mut self.listed;
        self.engaged.retain(|&entry| {
            let keep = engaged(entry);
            listed[entry as usize] = keep;
            keep
        });
    }

    /// Records `entry` as the one behind the engine's GET at request slot `slot`.
    pub(super) fn hold(&mut self, slot: u16, entry: u32) {
        if let Some(held) = self.gets.get_mut(usize::from(slot)) {
            *held = entry;
        }
    }

    /// The entry last recorded behind request slot `slot`.
    pub(super) fn behind(&self, slot: u16) -> Option<u32> {
        (self.gets.get(usize::from(slot)).copied()).filter(|&entry| entry != NONE)
    }

    /// Forgets every deadline and every engaged operation, for a caller that reads the whole table again.
    pub(super) fn reset(&mut self) {
        self.deadlines.reset();
        for entry in self.engaged.drain(..) {
            self.listed[entry as usize] = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Deadlines;
    use crate::storage::seeded::SplitMix64;

    /// The heap against a plain list of the deadlines set and cleared: after each of 20,000 seeded sets, moves and clears over 97 entries, the least deadline and the set of due entries at a drawn time equal the list's.
    #[test]
    fn the_heap_reads_the_least_deadline_and_the_due_entries_of_what_was_set_and_not_cleared() {
        let mut rng = SplitMix64::new(0x0D1E);
        let mut heap = Deadlines::new(97);
        let mut plain: Vec<Option<u64>> = vec![None; 97];
        let mut due = Vec::with_capacity(97);
        for _ in 0..20_000 {
            let entry = (rng.next_u64() % 97) as u32;
            if rng.next_u64().is_multiple_of(3) {
                heap.clear(entry);
                plain[entry as usize] = None;
            } else {
                let deadline_us = rng.next_u64() % 64;
                heap.set(entry, deadline_us);
                plain[entry as usize] = Some(deadline_us);
            }
            assert_eq!(heap.least(), plain.iter().flatten().copied().min());
            let now_us = rng.next_u64() % 64;
            due.clear();
            heap.due(now_us, &mut due);
            due.sort_unstable();
            let expected: Vec<u32> = (0..97)
                .filter(|&entry| plain[entry as usize].is_some_and(|at| at <= now_us))
                .collect();
            assert_eq!(due, expected, "the entries due at {now_us}");
        }
    }
}
