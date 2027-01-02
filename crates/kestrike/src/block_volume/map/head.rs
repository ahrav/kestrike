//! One selected head owns its applied log cursor, map root and written count. A failed path replacement moves none of them.

use super::entry::{Error, Mapping, Op, Place, Refused, Stored};
use super::pages::{PageId, Pages};
use super::tree::{ChangedPages, PageChange, Tree};
use crate::block_volume::format::MAX_BLOCKS;
use crate::block_volume::layout::LEAF;

/// One whole entry from a volume's decided log, with writes bound to payload places.
pub enum Edit<'a> {
    /// The first block, the view in which the entry was appended, and the stored place of each block.
    Write(u64, u64, &'a [Stored]),
    Discard(u64, u8),
    /// An entry that changes no block, such as an attach. The cursor passes it, so a birth stays the index of its log entry.
    Pass,
}

struct Head {
    op: u64,
    root: Option<PageId>,
    written: u64,
}

impl Head {
    fn selected(blocks: u64, cut: Op, root: Option<PageId>, written: u64) -> Result<Self, Refused> {
        if written > blocks || (written > 0) != root.is_some() {
            return Err(Refused::Limits);
        }
        Ok(Self {
            op: cut.0,
            root,
            written,
        })
    }
}

/// The releases and head-path changes of one completed apply.
#[derive(Debug, Eq, PartialEq)]
pub struct Applied<'a> {
    pub retired: &'a [Place],
    changes: ChangedPages,
}

impl Applied<'_> {
    /// Returns child-first changes to the edited head's paths.
    pub fn page_changes(&self) -> &[PageChange] {
        self.changes.as_slice()
    }
}

/// The applied head of one volume on one member.
pub struct Map {
    tree: Tree,
    head: Head,
    retired: Vec<Place>,
}

impl Map {
    /// Opens from the caller's selected root without reading a page and books the head's release list: no later call allocates on behalf of the head itself. `blocks` is the booked capacity, not the size currently in force, and `cut` is the log index of the last entry applied to it. The store must resolve this root and its children to their immutable versions.
    ///
    /// # Errors
    /// Refuses an invalid booking, a count past that booking, a count without a map page or a map page without a count, and a failed memory reservation.
    pub fn open(blocks: u64, cut: Op, root: Option<PageId>, written: u64) -> Result<Self, Refused> {
        let head = Head::selected(blocks, cut, root, written)?;
        let tree = Tree::new(blocks)?;
        let mut retired = Vec::new();
        retired
            .try_reserve_exact(LEAF)
            .map_err(|_| Refused::Memory)?;
        Ok(Self {
            tree,
            head,
            retired,
        })
    }

    /// Selects a new root in the existing single-head reservation. This reads no page and gives no place back.
    ///
    /// # Errors
    /// Refuses the same head, count and pointer combinations as [`open`](Self::open), leaving the old head unchanged.
    pub fn rebind(&mut self, cut: Op, root: Option<PageId>, written: u64) -> Result<(), Refused> {
        self.head = Head::selected(self.tree.blocks, cut, root, written)?;
        Ok(())
    }

    pub fn written(&self) -> u64 {
        self.head.written
    }

    pub fn map_root(&self) -> Option<PageId> {
        self.head.root
    }

    /// Looks up the selected version; a hole reads as zeros at the caller.
    ///
    /// # Errors
    /// Refuses an address outside the booking and propagates an unreadable map path.
    pub fn read<P: Pages>(
        &self,
        pages: &mut P,
        address: u64,
    ) -> Result<Option<Mapping>, Error<P::Fault>> {
        let mut entry = None;
        self.tree.read(
            pages,
            self.head.root,
            address,
            std::slice::from_mut(&mut entry),
        )?;
        Ok(entry)
    }

    /// Applies the next decided entry and returns its data releases and head-path changes.
    /// The caller supplies fresh, durable data places. Reuse waits until selectable roots,
    /// readers and replay no longer need a returned place.
    ///
    /// # Errors
    /// An invalid entry or page error leaves the applied state unchanged.
    /// The page store owns any children written before a later write failed.
    pub fn apply<P: Pages>(
        &mut self,
        pages: &mut P,
        op: Op,
        edit: Edit<'_>,
    ) -> Result<Applied<'_>, Error<P::Fault>> {
        if self.head.op.checked_add(1) != Some(op.0) {
            return Err(Refused::Order.into());
        }
        self.retired.clear();
        let changes = match edit {
            Edit::Write(first, view, blocks) => {
                self.tree.check_run(first, blocks.len(), MAX_BLOCKS)?;
                let mut next = [None; MAX_BLOCKS];
                for (entry, &stored) in next.iter_mut().zip(blocks) {
                    *entry = Some(Mapping {
                        stored,
                        birth: op,
                        view,
                    });
                }
                self.replace(pages, first, &next[..blocks.len()])?
            }
            Edit::Discard(first, blocks) => {
                let len = usize::from(blocks);
                self.tree.check_run(first, len, MAX_BLOCKS)?;
                self.replace(pages, first, &[None; MAX_BLOCKS][..len])?
            }
            Edit::Pass => ChangedPages::default(),
        };
        self.head.op = op.0;
        Ok(Applied {
            retired: &self.retired,
            changes,
        })
    }

    fn replace<P: Pages>(
        &mut self,
        pages: &mut P,
        first: u64,
        next: &[Option<Mapping>],
    ) -> Result<ChangedPages, Error<P::Fault>> {
        let head = &mut self.head;
        let mut old = [None; MAX_BLOCKS];
        self.tree
            .read(pages, head.root, first, &mut old[..next.len()])?;
        let mut written = head.written;
        for (&old, new) in old.iter().zip(next) {
            written = written
                .checked_sub(u64::from(old.is_some()))
                .ok_or(Error::Corrupt)?;
            written += u64::from(new.is_some());
            let Some(old) = old else { continue };
            if old.birth.0 > head.op {
                return Err(Error::Corrupt);
            }
            self.retired.push(old.stored.place);
        }
        if written > self.tree.blocks {
            return Err(Error::Corrupt);
        }
        let (root, changes) = self.tree.replace(pages, head.root, first, next)?;
        head.root = root;
        head.written = written;
        Ok(changes)
    }

    /// Sets up to one leaf's count of entries with their supplied births and views. The cursor stays where it is.
    ///
    /// It gives back the place of each entry that it replaces, except a place that the block's new entry still names: two places that differ in their marks alone are one place.
    ///
    /// # Errors
    /// Refuses an invalid span, a birth ahead of the cursor or an unrepresentable entry. Passes page errors on. The applied state is then as it was.
    pub fn lay<P: Pages>(
        &mut self,
        pages: &mut P,
        first: u64,
        entries: &[Option<Mapping>],
    ) -> Result<Applied<'_>, Error<P::Fault>> {
        self.tree.check_run(first, entries.len(), LEAF)?;
        let head = &mut self.head;
        if entries
            .iter()
            .flatten()
            .any(|entry| entry.birth.0 > head.op)
        {
            return Err(Refused::Order.into());
        }
        let mut old = [None; LEAF];
        let old = &mut old[..entries.len()];
        self.tree.read(pages, head.root, first, old)?;
        let gone = old.iter().flatten().count() as u64;
        let kept = head.written.checked_sub(gone).ok_or(Error::Corrupt)?;
        let (root, changes) = self.tree.replace(pages, head.root, first, entries)?;
        head.root = root;
        head.written = kept + entries.iter().flatten().count() as u64;
        self.retired.clear();
        let gone = old.iter().zip(entries).filter_map(|(old, new)| {
            let place = old.as_ref()?.stored.place;
            let stays = new.is_some_and(|new| (new.stored.place.0 ^ place.0) << 2 == 0);
            (!stays).then_some(place)
        });
        self.retired.extend(gone);
        Ok(Applied {
            retired: &self.retired,
            changes,
        })
    }
}
