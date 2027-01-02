//! The owner's store session: the store client of one owner host over the store its caller built and hands in,
//! checked against the watermark log of the locked state directory. The store is the one two owner hosts
//! read; the module names no store class and builds none, so a library case reaches it over the store's test
//! double and a lab build of the owner binary over the table it opened. The module compiles for tests and
//! under the lab cfg alone, and the door's five functions, under the lab cfg alone, are the one way a binary
//! reaches it. It constructs no gate and opens no device.
//!
//! Invariants:
//!
//! - LOG-UNDER-THE-LOCK: the watermark log is the file [`WATERMARK_NAME`] of the state directory the owner
//!   lock holds, named through the lock's descriptor of that directory. [`opened`], [`seeded`] and
//!   [`first_log`], the three that sweep or write the log, take the lock exclusively, and the client
//!   [`opened`] returns keeps that borrow for its life, so the log has one writer in the process and no
//!   first record is written beside a client. The file lock keeps every other process's writer out under
//!   the condition the lab door states of it.
//! - RESET-RECORDS-THE-LOG: a host records the empty watermark before its first client opens, and only
//!   then. [`first_log`] records it, where the log's name links nothing, and its one caller is the reset of
//!   a cycle's start, behind its emptying, for a configuration of one owner: a host that seeds nothing opens
//!   behind its reset as the host that seeds does. The reset of a drive that several owners share records
//!   none, since those owners keep the file store and open no session. No open records one: [`opened`] and
//!   [`seeded`] over a state directory with no
//!   watermark log are refused as an open over a lost log, whatever the store holds.
//! - MAPPING-BEFORE-STORE: [`opened`] and [`seeded`] refuse a mapping of a single reach, one the driver
//!   does not attach, and one that differs from the
//!   binding the locked directory's mappings record, in that order, ahead of the log's first read and of
//!   the store's first request. The first asks the mapping's reach alone and no device acceptance: an
//!   owner over the store that two hosts read fences by reservations, so the session takes the reach
//!   `Shared` and no other, on a thread that selected a single-reach kind as well. A seed's shard record
//!   states the mapping's reach, which is `Shared`.
//! - RULE-BEFORE-LOG: [`opened`], [`seeded`] and [`first_log`] reach the log through one function, which
//!   asks the owner lock's directory check first (`OwnerLock::check_authority_directory`, the check the
//!   soak store's client asks ahead of its own log). A session reads, sweeps and records no log in a state
//!   directory outside its rule.
//! - LAYOUT-READS-ALONE: [`recorded_layout`] sends the store one read of the volume's record, with no client
//!   and no watermark, takes no lock and writes nothing: what it returns is held to no mark, and its caller
//!   plans by it and serves nothing under it. The sequence's own read of the record, through the session's
//!   client, is the one a tenure rests on.

use std::io;
use std::num::{NonZeroU16, NonZeroU32};
use std::os::fd::AsFd;

use crate::bind::{KEPT_ACT, KeptStaging, Mappings, NvmeBinding, OwnerLock};
use crate::failover::attachments::InstanceId;
use crate::failover::reconcile::Reconciler;
use crate::failover::records::{
    Ancestry, CoveragePage, ERA, EventKind, Host, Layout, Reach, Record, ShardRecord, VolumeId,
    VolumeRecord,
};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::soak::store::{Paced, attachable, reach};
use crate::storage::page_coverage::{ENTRY_LEN, fence_fits, page_len};
use crate::storage::store::{
    Client, FileLog, Key, Resends, Store, StoreError, Tallied, Tracked, Version, WatermarkLog,
};

/// The name of the session's watermark log in the state directory: a name of the owner's own
/// (`bind::OWNER_LOG_NAME`, which stands beside the other names of a state directory's records and says
/// why the log shares a name with no other watermark log).
pub(crate) const WATERMARK_NAME: &str = crate::bind::OWNER_LOG_NAME;

/// The shard of a lab cell's one volume.
const SHARD: u32 = 1;

/// Whether `name` is an entry of the session's watermark log in the state directory, in any ASCII case: the
/// log, its staging entry, or the entry a converting record displaces the log to. A reset removes each, and
/// the admission of a configuration's places refuses a file under one. A file named `watermark`, its
/// staging entry and its displaced entry are none of them. The rule of the three forms is
/// `bind::owner_log_entry`, which the soak receipt's admission asks as well.
pub(crate) fn log_entry(name: &[u8]) -> bool {
    crate::bind::owner_log_entry(name)
}

/// What an opened session names beside its client: the cell's one shard, and the lines of the log's staging
/// entries that the open's sweep removed.
type Named = (Shard, Vec<KeptStaging>);

/// The lab cell's one shard.
fn shard() -> Shard {
    Shard::new(SHARD).expect("nonzero shard")
}

/// The volume of `nvme` and the mappings record of the locked directory, behind the three refusals of
/// MAPPING-BEFORE-STORE, each as the text its caller prints. The first compares the mapping's reach with
/// `Shared` and asks nothing else.
fn mapped(lock: &OwnerLock, nvme: &NvmeBinding) -> Result<(VolumeId, Mappings), String> {
    let single = reach(nvme);
    if single != Reach::Shared {
        return Err(format!(
            "the mappings record kind {} on reach {single:?}, and the owner's store session takes the reach \
             Shared alone, since an owner over the table fences by reservations",
            nvme.kind
        ));
    }
    // The soak store's function names its own store in the one text it words itself; a session over the
    // owner's store says that text as the layout's read says it, and every other refusal as it stands, a
    // serial that holds those words among them.
    let volume = attachable(nvme).map_err(|refused| match refused.strip_prefix("soak store:") {
        Some(rest) => format!("owner store:{rest}"),
        None => refused,
    })?;
    let recorded = lock
        .mappings()
        .map_err(|error| format!("mappings: {error:?}"))?;
    if recorded.nvme.as_ref() != Some(nvme) {
        return Err(
            "owner store: the mappings of the locked state directory record another binding"
                .to_owned(),
        );
    }
    Ok((volume, recorded))
}

/// The watermark log of the locked state directory, behind the state directory's rule and the sweep of the
/// log's staging entries, with the lines of the entries the sweep removed. The rule is the owner lock's
/// directory check (`OwnerLock::check_authority_directory`), which the soak store's client asks ahead of
/// its own log: a private directory of this user on a file system that keeps its files (RULE-BEFORE-LOG).
///
/// # Errors
///
/// The state directory outside its rule, with nothing of the log read or swept; the log's name refused; and
/// a staging entry the sweep kept, with the directory and the act that follows.
fn log(lock: &OwnerLock) -> Result<(FileLog, Vec<KeptStaging>), String> {
    lock.check_authority_directory().map_err(|error| {
        format!(
            "owner store: the state directory must be {}: {error:?}",
            crate::bind::STATE_DIRECTORY_RULE
        )
    })?;
    let directory = lock.directory().as_fd();
    let log = FileLog::in_dir(directory, WATERMARK_NAME)
        .map_err(|error| format!("owner store: the watermark log: {error}"))?;
    let (removed, kept) = log.swept(directory);
    if !kept.is_empty() {
        let kept = KeptStaging::joined(&kept, lock.state_dir(), KEPT_ACT);
        return Err(format!("owner store: the watermark log: {kept}"));
    }
    Ok((log, removed))
}

/// The words of an open the watermark log refused.
fn unopened(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => {
            "owner store: the state directory holds no watermark log, and an open records none: a \
             reset records it (`reset --config FILE`), and a log that stood and is gone is a lost log, \
             behind which the cycle starts again at a reset"
                .to_owned()
        }
        _ => format!("owner store: the watermark log: {error}"),
    }
}

/// Records the empty watermark of the session under `lock`, the watermark log's first record, where the
/// log's name links nothing (RESET-RECORDS-THE-LOG). Its caller is the reset of one owner, behind its removal of the log
/// that stood. It takes the lock's exclusive borrow, which a client keeps for its life, so its sweep of the
/// log's staging entries and its write run beside no client of this process (LOG-UNDER-THE-LOCK).
///
/// # Errors
///
/// As the text its caller prints to its operator: the state directory outside its rule (RULE-BEFORE-LOG),
/// the log's name refused, a staging entry the sweep kept,
/// and the record's own failure, a log that stands among them.
pub(crate) fn first_log(lock: &mut OwnerLock) -> Result<(), String> {
    let (mut log, _) = log(lock)?;
    log.seed()
        .map_err(|error| format!("owner store: the watermark log's first record: {error}"))
}

/// The store session of the owner under `lock`: the client over `store`, checked against the watermark log
/// of the locked state directory, with the shared view of the lock, the cell's one shard and the lines of
/// the log's staging entries that the open's sweep removed. The client keeps the lock's exclusive borrow for
/// its life, so a lock has one client at a time and outlives it (LOG-UNDER-THE-LOCK).
///
/// The call reads the mappings record, sweeps the log's staging entries, loads the watermark, writes its
/// bytes back and syncs them, so the watermark the client works under is durable ahead of its first request.
/// It sends the store no request.
///
/// # Errors
///
/// Each as the text its caller prints to its operator: the three refusals of MAPPING-BEFORE-STORE; the state
/// directory outside its rule (RULE-BEFORE-LOG); a staging
/// entry of the log that the sweep kept; no watermark log (RESET-RECORDS-THE-LOG); and a log that
/// `Client::open` refuses.
pub(crate) fn opened<'l, S: Store>(
    lock: &'l mut OwnerLock,
    nvme: &NvmeBinding,
    store: S,
) -> Result<
    (
        &'l OwnerLock,
        Client<S, impl WatermarkLog + Send + use<'l, S>>,
        Named,
    ),
    String,
> {
    let lock: &'l OwnerLock = lock;
    mapped(lock, nvme)?;
    let (log, swept) = log(lock)?;
    let client = Client::open(store, log).map_err(|error| unopened(&error))?;
    Ok((lock, client, (shard(), swept)))
}

/// What a seed writes beside the mapping's volume: the host the shard's record names owner, with the instance
/// its first attach binds, the layout of the volume's record, and the count of keys the shard's coverage
/// pages hold intervals for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seed {
    pub(crate) owner: (Host, InstanceId),
    pub(crate) layout: Layout,
    pub(crate) keys: u64,
}

/// The fewest entries of a coverage page for each entry a key takes. A key's entries stand on one page, and
/// the lead of the fullest page over the mean grows as a page takes fewer entries.
const PAGE_FLOOR: usize = 426;

/// The fewest coverage pages of one cap, and that cap, that a creator sizes for `intervals` intervals of
/// each of `keys` keys and that the create of a shard's record admits (`ShardRecord::creation`). The
/// creator's rule: the keys' entries stand at or under three quarters of the entries the pages take in sum,
/// which leaves the fullest page its lead over an even spread, and a page takes [`PAGE_FLOOR`] entries or
/// more for each of a key's intervals. The create's bounds: each page's cap inside the least of `limit`
/// over the pages' numbers, the store's limit on each page's value; the count of pages inside the fence's
/// span (`fence_fits`); and the entries the pages take in sum, the count of pages times one page's entries,
/// at or under the coverage ceiling. `None` where no count of pages gives such pages.
fn paged(
    keys: u64,
    intervals: usize,
    limit: impl Fn(u16) -> usize,
) -> Option<(NonZeroU16, NonZeroU32)> {
    let entries = usize::try_from(keys).ok()?.checked_mul(intervals)?;
    let (allowance, floor) = (
        entries.checked_mul(4)?.div_ceil(3),
        PAGE_FLOOR.checked_mul(intervals)?,
    );
    let ceiling = usize::try_from(super::plan::coverage_ceiling()).unwrap_or(usize::MAX);
    let mut least = usize::MAX;
    for count in 1..=u16::MAX {
        let pages = NonZeroU16::new(count)?;
        if !fence_fits(pages) {
            return None;
        }
        least = least.min(limit(count - 1));
        let most = least.checked_sub(page_len(0))? / ENTRY_LEN;
        // One page's entries are held to the limit ahead of their length in bytes, which no check bounds.
        let each = allowance.div_ceil(usize::from(count)).max(floor);
        if each <= most && each.checked_mul(usize::from(count))? <= ceiling {
            let cap = u32::try_from(page_len(each)).ok()?;
            return Some((pages, NonZeroU32::new(cap)?));
        }
    }
    None
}

/// The pages a seed of `keys` keys takes over `store`, or the refusal's text: the sizing that [`seeded`]
/// runs, asked with no write and no lock, so its caller can ask it ahead of an act that removes.
fn seed_pages<S: Store>(store: &S, keys: u64) -> Result<(NonZeroU16, NonZeroU32), String> {
    let limit = |page| store.limit(&Key::Page(shard(), page));
    paged(keys, super::plan::INTERVALS, limit).ok_or_else(|| {
        format!(
            "owner store: the store's limits on a coverage page and the bounds of a shard record's \
             create hold no pages for {keys} keys"
        )
    })
}

/// Seeds the session of the owner under `lock` over `store`: opens the client over the watermark log the
/// reset recorded and creates, each by a conditional create, the volume's record and the shard's with its empty
/// coverage pages (`Reconciler::create_first`). The shard's record names the cell's one shard at generation
/// 1 and `E = 0`, the mapping's volume as active, `seed`'s host as owner and the store's namespace; the
/// volume's record holds `seed`'s layout and that host's first attach, bound to its instance. Returns the
/// line for the caller's operator. A call that finds the shard's record at its first version and `E = 0`,
/// as a second seed over its own first state does, creates nothing and returns that record's line where it
/// names the same shard, generation, volume, owner, count of pages, page cap, namespace and reach: that
/// state is what this call's own create returns, nothing the call read tells the two apart, and its line
/// is the creating one. A record that reads above its first version or above `E = 0` is a record of a
/// cycle that used this table, and the seed ends with a no (USED-TABLE below). Behind the create the volume's record is read by the same session and
/// held to the seed, since a create that finds the shard's record reads none: the line is returned only
/// where that record stands, names the seed's shard and layout, holds the one attach of the seed's host
/// as its whole history where the shard's record reads `E = 0`, which is the first acquisition's rule
/// (`VolumeRecord::attached_once`), and binds the live attach of the seed's
/// host, its latest retained event where that event attaches it, to the seed's instance where such an
/// attach stands: one that binds another instance and one that binds none are each refused, in words that say which.
///
/// USED-TABLE: a table's name serves one lab cycle. No record names its cycle, and an exact-version write
/// is held to the version alone, so over records made anew in a table that a cycle used, a write of that
/// cycle that is still out can commit once the new record reaches the version it expects. The seed
/// therefore creates no cycle's records beside a shard's record that reads above its first version or
/// above `E = 0`: it ends with a no that names that version and `E`, and the new cycle takes a table that
/// no cycle used. Nothing in the program shows a table's name as new: a table that holds no record of the
/// volume reads the same whether a cycle used its name or none did.
///
/// FIRST-STATE: the seed returns its line only over a seed's own first state, and two kinds of item beside
/// the shard's record are held to it where that record reads its first version at `E = 0`. The volume's
/// record holds no enrollment of the seed's host (`VolumeRecord::enrolled`): a first acquisition enrolls
/// its host ahead of the shard's first bump, so an enrollment there is the mark of a start. And each
/// coverage page that the shard's record declares stands: the seed reads every declared page at every
/// seed, since nothing that it reads tells a record that it created from one that it found at its first
/// version, by the session's grouped read (`Reconciler::read_all_resent`), and ends none of the reads
/// early. In either state the seed says no, makes no page in an absent one's place and repairs nothing.
/// The reads raise the session's marks of the pages that stand, which one write of the watermark log makes
/// durable ahead of the seed's end.
/// The shard's record is held to the seed's own as well: `Reconciler::create_first` returns a record that
/// stands where the fields a create states match the seed's, and it reads no other field. So the seed
/// holds that record's spare, checkpoint, cut, ancestry, standby, label and binding to those of the record
/// it creates, which has none of them, and says no where one differs.
///
/// # Errors
///
/// Each as the text its caller prints to its operator: the three refusals of MAPPING-BEFORE-STORE; the
/// state directory outside its rule (RULE-BEFORE-LOG); a
/// staging entry of the log that the sweep kept; keys with no coverage pages inside the store's limits
/// and the create's bounds ([`paged`]); no
/// watermark log, since a seed follows a reset (RESET-RECORDS-THE-LOG), and a log that `Client::open`
/// refuses; the refusal of the create, whose line says that a record of the volume may stand, since the
/// volume's create runs ahead of the shard's: a record of the shard that names another owner or volume is
/// refused `Conflict`, and a volume's record that stands with no record of the shard, as a seed that
/// ended between its two creates leaves it, is refused `VolumeRecorded` by every later seed; a volume's
/// record that names another shard is refused so as well: no later seed completes such a table, and the
/// cycle takes a table's name that no cycle used; and, with no write behind the create's, a volume's record that is absent or does not read, that
/// names another shard or layout, that does not hold the one attach of the seed's host alone
/// under a shard record at `E = 0`, or that binds the live attach of the seed's host to another instance or to none,
/// each of which a seed over a standing shard record would otherwise pass; and last a shard's record above
/// its first version or above `E = 0` (USED-TABLE), with the writes the seed made: none where its first
/// read found that record, and otherwise the volume's record and each coverage page that did not stand,
/// which it created ahead of a create of the shard's record that the store turned down. And under a
/// shard's record at its first version and `E = 0` (FIRST-STATE), each with no further write: a shard's
/// record that holds a spare, a checkpoint, a cut, an ancestry, a standby, a label or a binding, by the
/// name of each such field; a volume's
/// record that holds an enrollment of the seed's host; the first declared coverage page, in the pages'
/// order, that is absent, by its number; and a declared page whose read fails otherwise, with that error.
pub(crate) fn seeded<S: Store>(
    lock: &mut OwnerLock,
    nvme: &NvmeBinding,
    store: S,
    seed: &Seed,
) -> Result<String, String> {
    let (volume, _) = mapped(lock, nvme)?;
    let (log, _) = log(lock)?;
    let shard = shard();
    let (host, instance) = seed.owner;
    let (pages, page_cap) = seed_pages(&store, seed.keys)?;
    let record = ShardRecord {
        shard,
        generation: ShardGeneration::new(1).expect("generation 1"),
        active: volume,
        owner: host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages,
        page_cap,
        namespace: store.namespace(),
        ancestry: Ancestry::default(),
        standby: None,
        reach: reach(nvme),
        label: None,
        binding: None,
    };
    let client = Client::open(store, log).map_err(|error| unopened(&error))?;
    let mut reconciler = Reconciler::new(client);
    let created = reconciler.create_first(record, seed.layout, ERA, Some(instance));
    // A create that the store turns down can stand behind the volume's own create, and a volume's record
    // with no record of the shard turns down every later seed, so the line names that record.
    let read = created.map_err(|error| {
        format!(
            "owner store: the seed of shard {SHARD} and of volume {}: {error:?}; a record of the volume \
             may stand in the table",
            volume.as_str()
        )
    })?;
    // A create that finds the shard's record returns it and reads no volume record, so the volume's record
    // is read here, by the same session, and held to the seed. A refusal here follows the create, whose
    // records stand where this call made them, so its line promises no further write and no more.
    let unfit = |what: &str| {
        format!(
            "owner store: behind the seed of shard {SHARD} the table's record of volume {} {what}; the \
             seed made no further write",
            volume.as_str()
        )
    };
    let held = match reconciler.read::<VolumeRecord>(Key::Volume(volume)) {
        Ok(held) => held,
        Err(StoreError::Absent) => return Err(unfit("is absent")),
        Err(error) => return Err(unfit(&format!("does not read: {error:?}"))),
    };
    let held = held.value();
    if (held.shard, held.layout) != (Some(shard), seed.layout) {
        return Err(unfit("names another shard or layout than the seed's"));
    }
    // At `E = 0` the first acquisition asks the host's one attach as the volume's whole history
    // (`VolumeRecord::attached_once`), and the seed asks it of a record it returns its line over.
    if read.value().attempts == 0 && !held.attached_once(host) {
        return Err(unfit(
            "does not hold the one attach of the seed's host alone",
        ));
    }
    // The seed's host is held to its live attach, its latest retained event where that event attaches it:
    // an attach under an instance since replaced stays in the record behind its end and refuses no seed.
    let live = held.latest(host).map(|(_, event)| event);
    let live = live.filter(|event| event.kind == EventKind::Attach);
    if live.is_some_and(|event| event.instance != Some(instance)) {
        let bound = live.and_then(|event| event.instance);
        let whom = bound.map_or("no instance", |_| "another instance than the seed's");
        return Err(unfit(&format!("binds the host's attach to {whom}")));
    }
    let (version, attempts) = (read.version(), read.value().attempts);
    // FIRST-STATE: a first acquisition enrolls its host ahead of the shard's first bump, so an enrollment
    // under a shard's record at its first version and `E = 0` is the mark of a start that a cycle made.
    if version == Version::FIRST && attempts == 0 && held.enrolled(host).is_some() {
        return Err(unfit(
            "holds an enrollment of the seed's host under a shard record at E = 0: a cycle used this \
             table, and a new cycle takes a table that no cycle used",
        ));
    }
    // USED-TABLE: this call's own create returns the first version at `E = 0`, so a record above either is
    // one a cycle left. A create that found the record at its first read sent no write. One that read no
    // record created the volume's record and each page that did not stand, and the store then turned down
    // its create of the shard's record, since another writer's stood: the client tallied that refusal.
    if version != Version::FIRST || attempts != 0 {
        let wrote = match reconciler.store_state().1.total(Tallied::Refused) {
            0 => "the seed made no write".to_owned(),
            _ => format!(
                "the seed created the table's record of volume {} and each coverage page that did not \
                 stand",
                volume.as_str()
            ),
        };
        return Err(format!(
            "owner store: the seed of shard {SHARD} found the table's record of the shard at version {}, \
             which reads E = {attempts}: a cycle used this table, and a new cycle takes a table that no \
             cycle used; {wrote}",
            version.get()
        ));
    }
    // FIRST-STATE: the create answers with a record that stands where the fields it states match, and
    // reads no other field of it. A field that a create leaves empty and this record fills is the mark of
    // a cycle that used the table.
    let first = read.value();
    let more = [
        (first.spare != record.spare, "a spare"),
        (first.checkpoint != record.checkpoint, "a checkpoint"),
        (first.cut != record.cut, "a cut"),
        (first.ancestry != record.ancestry, "an ancestry"),
        (first.standby != record.standby, "a standby"),
        (first.label != record.label, "a label"),
        (first.binding != record.binding, "a binding"),
    ];
    let more: Vec<&str> = (more.into_iter())
        .filter_map(|(differs, field)| differs.then_some(field))
        .collect();
    if !more.is_empty() {
        return Err(format!(
            "owner store: behind the seed of shard {SHARD} the table's record of the shard, at its first \
             version and E = 0, holds {}, where a create writes none: a cycle used this table, and a new \
             cycle takes a table that no cycle used; the seed made no further write",
            more.join(" and ")
        ));
    }
    // FIRST-STATE: a create that found the shard's record read none of the pages it declares. Every
    // declared page is read, and the first in their order that did not read ends the seed.
    let declared = read.value().pages.get();
    let keys: Vec<Key> = (0..declared).map(|page| Key::Page(shard, page)).collect();
    let bytes = usize::try_from(read.value().page_cap.get()).unwrap_or(usize::MAX);
    let reads = reconciler.read_all_resent::<CoveragePage>(&keys, bytes, &mut Resends::none());
    for (page, read) in (0..declared).zip(reads) {
        let unread = match read {
            Ok(_) => continue,
            Err(StoreError::Absent) => {
                "is absent: a new cycle takes a table that no cycle used; the seed made no page in \
                 its place and"
                    .to_owned()
            }
            Err(error) => format!("does not read: {error:?}; the seed made"),
        };
        return Err(format!(
            "owner store: behind the seed of shard {SHARD} the table's coverage page {page}, of the \
             {declared} that the shard's record declares, {unread} no further write"
        ));
    }
    Ok(format!(
        "shard {SHARD} at version {} names host {} owner of volume {}; coverage pages: {pages} of {page_cap} bytes",
        version.get(),
        read.value().owner.get(),
        volume.as_str()
    ))
}

/// The layout the store's record of `nvme`'s volume holds, or `None` where the store holds no such record
/// (LAYOUT-READS-ALONE).
///
/// # Errors
///
/// As the text its caller prints to its operator: a volume ID of the mapping that is no canonical name, a
/// read the store did not answer, and a record that does not decode or names another volume.
pub(crate) fn recorded_layout<S: Store>(
    store: &mut S,
    nvme: &NvmeBinding,
) -> Result<Option<Layout>, String> {
    const READ: &str = "owner store: the volume record ahead of the plan";
    let volume = VolumeId::new(&nvme.volume).ok_or("owner store: the mappings' volume ID")?;
    let key = Key::Volume(volume);
    let Some(item) = store
        .read(&key)
        .map_err(|_| format!("{READ}: the store returned no value"))?
    else {
        return Ok(None);
    };
    match VolumeRecord::decode(&item.value) {
        Ok(record) if record.names(&key) => Ok(Some(record.layout)),
        Ok(_) => Err(format!(
            "{READ}: the record names another volume than {}",
            nvme.volume
        )),
        Err(error) => Err(format!("{READ}: {error:?}")),
    }
}

/// [`opened`] for a lab build of the owner binary, which builds the store over its table and hands it in.
/// Each request of the client takes `call_us` microseconds or longer, on the thread that makes it
/// (STORE-PACED of the configuration): the requests the client sends in one call wait once.
///
/// Three functions are refused, each by the borrow the call takes: one that drops the lock ahead of its
/// client, one that opens a second session while the first client lives, and one that passes a shared borrow
/// of the lock, under which a second call would compile. The first two bind the client alone of the open's
/// result, so the client's own borrow of the lock refuses them and not the lock's view beside it. The
/// blocks are compiled where this item is, under the lab cfg alone, so a run of the documentation's cases
/// without that cfg holds none of them:
///
/// ```compile_fail,E0505
/// fn outlives<S: kestrike::storage::store::Store + Send>(
///     mut lock: kestrike::bind::OwnerLock,
///     nvme: &kestrike::bind::NvmeBinding,
///     store: S,
/// ) {
///     let Ok((_, client, _)) = kestrike::host::lab::lab_store(&mut lock, nvme, store, 0) else {
///         return;
///     };
///     drop(lock);
///     drop(client);
/// }
/// ```
///
/// ```compile_fail,E0499
/// fn twice<S: kestrike::storage::store::Store + Send>(
///     mut lock: kestrike::bind::OwnerLock,
///     nvme: &kestrike::bind::NvmeBinding,
///     stores: (S, S),
/// ) {
///     let Ok((_, first, _)) = kestrike::host::lab::lab_store(&mut lock, nvme, stores.0, 0) else {
///         return;
///     };
///     let second = kestrike::host::lab::lab_store(&mut lock, nvme, stores.1, 0);
///     drop(first);
///     drop(second);
/// }
/// ```
///
/// ```compile_fail,E0308
/// fn shared<S: kestrike::storage::store::Store + Send>(
///     lock: &kestrike::bind::OwnerLock,
///     nvme: &kestrike::bind::NvmeBinding,
///     store: S,
/// ) {
///     drop(kestrike::host::lab::lab_store(lock, nvme, store, 0));
/// }
/// ```
///
/// # Errors
///
/// Those of [`opened`].
#[cfg(kestrike_lab)]
pub fn lab_store<'l, S: Store + Send>(
    lock: &'l mut OwnerLock,
    nvme: &NvmeBinding,
    store: S,
    call_us: u64,
) -> Result<
    (
        &'l OwnerLock,
        Client<impl Store + Send + use<'l, S>, impl WatermarkLog + Send + use<'l, S>>,
        Named,
    ),
    String,
> {
    opened(lock, nvme, Paced::over(store, call_us))
}

/// [`seeded`] for a lab build's `reset --config FILE fresh`, behind the reset that removed the session's
/// watermark log: `owner` is the configuration's own host number with its instance, `layout` the plan's and
/// `keys` the configuration's `keys_max`. Each request of the seed's session takes `call_us` microseconds or
/// longer, as each request of [`lab_store`]'s client does (STORE-PACED of the configuration): the seed makes
/// a cycle's first records, so a file that states a pace has them made under it.
///
/// # Errors
///
/// Those of [`seeded`].
#[cfg(kestrike_lab)]
pub fn lab_seed<S: Store>(
    lock: &mut OwnerLock,
    nvme: &NvmeBinding,
    store: S,
    call_us: u64,
    owner: (Host, InstanceId),
    (layout, keys): (Layout, u64),
) -> Result<String, String> {
    let seed = Seed {
        owner,
        layout,
        keys,
    };
    seeded(lock, nvme, Paced::over(store, call_us), &seed)
}

/// The three refusals of MAPPING-BEFORE-STORE for `nvme` under `lock`, for a lab build's
/// `reset --config FILE fresh`, which asks them under the lock ahead of its reset: a mapping that the seed
/// refuses then loses no local record to a seed that cannot run. Behind them the one mappings record they
/// read is held to `host`, the instance and the boot the word read ahead of the lock
/// (`Mappings::check_current`): a record that another instance or another boot wrote since, with the same
/// entry, is refused in the words a start refuses such mappings by. The call reads the locked directory's
/// mappings record and nothing else: no log and no store.
///
/// # Errors
///
/// The three refusals, then the record of another instance or boot, each as the text its caller prints to
/// its operator.
#[cfg(kestrike_lab)]
pub fn lab_mapped(lock: &OwnerLock, nvme: &NvmeBinding, host: (&str, &str)) -> Result<(), String> {
    let (_, recorded) = mapped(lock, nvme)?;
    let current = recorded.check_current(host.0, host.1);
    current.map_err(|other| format!("the mappings are not this host's from this boot: {other:?}"))
}

/// Whether a seed of `keys` keys over `store` has pages that the create of its shard's record admits, for a
/// lab build's `reset --config FILE fresh`, which asks it ahead of the owner lock: a configuration whose
/// keys have no such pages then ends the word with nothing removed. The call reads the store's limits and
/// sends no request.
///
/// # Errors
///
/// The refusal's text, where no count of pages holds the keys' intervals inside the store's limits and the
/// create's bounds.
#[cfg(kestrike_lab)]
pub fn lab_paged<S: Store>(store: &S, keys: u64) -> Result<(), String> {
    seed_pages(store, keys).map(drop)
}

/// [`recorded_layout`] for a lab build's `run`, ahead of its plan.
///
/// # Errors
///
/// Those of [`recorded_layout`].
#[cfg(kestrike_lab)]
pub fn lab_layout<S: Store>(store: &mut S, nvme: &NvmeBinding) -> Result<Option<Layout>, String> {
    recorded_layout(store, nvme)
}

#[cfg(test)]
#[path = "owner_store_tests.rs"]
mod tests;
