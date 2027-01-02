use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::channel::{Call, Desk, Replied, Reply, Server, Stamp};
use super::inputs::{Base, Launch, Reader, Workload};
use super::ledger::{Book, Header, Ledger, Line};
use super::ops::{Local, Op, Ops, Request};
use super::owner::{
    CellRig, Cpus, Cut, FORM, OpenRecord, Opened, OwnerFile, Shape, Tenure, clean_stop, stop,
};
use super::pattern::{Act, DEFAULT_KEYS, Pattern};
use super::rules::{
    Answer, Arm, Boundary, CLOCK_MARK, Case, Clock, Composition, Event, Former, Opening, Peer,
    Said, Stood, UNREAD, unwritten,
};
use super::state;
use crate::storage::warm_cycle::{Patience, Rig};

pub(crate) const USAGE: &str = "\
owner, start, fill, stop, check: one exercise cycle on a bound EBS volume.
The owner runs from the kestrike test build or the measure binary; no shipped binary serves here. Two compositions of the owner
stand, each reached by its own cases: the fixture owner of the cases cell::commands::owner and start, which
runs under a fixture authority with harness-saved coverage and whose open records name fixture and harness,
and the cache's own owner of the cases gated::commands::owner and start, which run the cache's recover,
bring-up and serve under the test build's gate over the soak store, whose open records name gated and store.
Each pair of words names the boundary of one volume on one host. fill, stop and check serve both and read the
owner from the open record; where the last start left none and its gated start's record cell-gated.<ordinal>
stands whole, the refusal of fill and check names the owner that record names, and where that record is
refused it carries the record's refusal. The gated cases exit 2 ahead of the launch where their sizing refuses
the pattern, the workload's largest class or a class under eight bytes, and the default key count is always
refused there. A gated owner's state directory holds a host-local record of the fixture pair for this
instance and volume, or its open is refused with local or pair. Behind a warm or cold gated open, fill and
check exit 2 where cell-gated.<ordinal> is absent, malformed, names another owner or states another seed or key
count than the command's, and behind a refused one where it stands so; its first_publish is null or the
writer's object beside a refused open, whose cause reads time-ceiling or, for a start whose store named no
checkpoint, cold-open, and that object with a turn_us of a non-negative integer
beside a warm or cold one.
A refused gated open may carry a word of the cache's fall back as its fallback (dropped, held,
dropped-log-error, unknown, refused), and fill, stop and check read it as a refused open; a warm or cold gated
open carries a null fallback.
Run each ignored case as root in the host's PID namespace:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::commands::<case> --nocapture
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::gated::commands::<case> --nocapture
  <binary> <case>
where <binary> is the measure binary, whose subcommands owner, start, fill, stop and check run the cases of
cell::commands.
start runs the case owner as the transient unit <run>-<cycle>-<ordinal> and prints OPEN; fill writes the
pattern and the ledger; stop ends the unit, releases the device and prints RELEASE; check reads every key,
holds each answer to the seven rules and prints RESULT and CLOCK. Behind a cold open that rule 3 admits,
check refills each key that missed and whose last ledger line is a fill, appends each acknowledged refill to
the ledger and reads those keys again, so a later check reads the ledger an earlier one extended. Behind a warm
gated open whose record names the clock segment with an untrusted reading, check writes again each key that
missed and whose last ledger line is a fill of another session than the open's, but for the key of the
pattern's first unwritten act, and reads those keys again. Rule 3 then asks that the record's load states 0
installed entries and no refusal class and, behind a clean stop, an omitted count of at least the keys whose
last line below the open's session is a fill of the session 2 below it; that each key whose last ledger line
is a fill has that line under the open's session and answers a hit; and that every other key answers no hit.
The key of the first unwritten act passes where it answers no hit, or where the last pattern line stands
under the open's session. Under such a reading the cache keeps no entry of an earlier process, so a hit of
such an entry fails rule 3, and so do a refill that misses and a miss of a fill that the open itself
acknowledged. Behind a warm open whose record names segment with a trusted reading and an omitted count above
0, check exits 1 with no RESULT ahead of its first request: entries were saved without a deadline, and no rule
judges them. A trusted reading with an omitted count of 0, and a record that names no clock, leave rule 3 as
it stands. Under segment RESULT carries the record's clock and load members. An owner
whose session is below the ledger's last row's gets no refill. Where such an owner's open was accepted, a check
with no event, of a cut or of a replace exits 1, and so does the control arm of a check of a return or of a
successor.
Ahead of the first key that it fills, check writes cell-missed.<ordinal>: the run, the cycle, the judged ordinal,
the open's session and the keys whose last ledger line is a fill and whose read missed. Behind such a fill a read
no longer shows what the start lost. Where an entry stands at the judged start's name as check's requests
begin, whatever it holds, a fill by an earlier check cannot be excluded: check fills no key, and its rules read
each fill that it leaves out as acknowledged and hit, and the hit of a key that the entry names as one of such a
fill. A rule that fails then is printed as at a first check, and the entry's path is told beside it. Where the
rules hold, check exits 1 with no RESULT, tells that path and leaves an earlier report. A check that cannot write
the entry fills no key, is judged in the same way and tells the write that failed.
Behind its connection and ahead of its first read, check reads the last start again: where another start stands,
it reads and fills no key and exits 1 with no RESULT.
check publishes its report cell-check.<ordinal> ahead of RESULT: the run, the cycle, the judged ordinal, the
arm that judged it (event or control), the RESULT object and the count of filled keys that missed behind a
start with no clean stop on record; a check whose report cannot be published exits 1 and prints no RESULT.
Under the event replace, a start of the gated owner of the kinds nvme and hdd in the test build puts another
disk in the former's place, where the identity record is of this run, cycle and size and names another serial
than the device's. The device's node name decides nothing, and a device below KESTRIKE_CELL_BYTES and one
block is refused as at any start. The start changes no generation: the zone loop alone does, in the case
gated_loop, which hardware_tests/gated/guide.md states. Ahead of its bind, under the lifecycle lock and the
owner lock, start exits 2 with no record of the cycle added or changed unless each of these holds: no
cell-generation record stands, and no entry at the staging name of the identity record or of this start's
cell-intent record; the probe reads no mappings record and no custody mark of this boot; the last start's open
record reads warm or cold, its end record reads status 0 and its tenure record stands; the device's kind states
its volume ahead of the bind, as nvme and hdd do; the state directory holds the store directory; and the
store's shard record states single reach, this host as owner, a committed label, the cache's name as its active
volume and the generation and attempts of that open record's session. The store's client reads that record, and
its open can seed a missing watermark and sweep staging files of the store. start then publishes
cell-intent.<ordinal>: the run, the cycle, both serials, and the former's generation, owner, attempts, active
volume and label. It reads the identity record once more, exits 1 and leaves it where it names another serial
than the former's, and else replaces it with the device's. Its owner opens the disk under the cache's name.
While such a record stands with no cell-generation record of its former disk, each fill and check exits 2, a
start under the event replace on the intent's disk goes on with no new record ahead of its bind, and each other
start exits 2; stop reads no such record. Every other start under replace on another disk exits 2, the fixture
owner's among them: its open publishes no entry for the zone loop to read.
Behind a generation change, a fill whose event is replace or return writes the cycle's second pattern once:
where cell-generation.<ordinal> stands with a successor generation one above its former's and no successor
attempt, the cycle's pattern record stands, the last start's open is accepted under that
successor generation, and the ledger holds a prefix of the first pattern's acts, all under earlier generations.
The second pattern starts one version above the highest among those rows and the first pattern's next act,
and its rows go to the same ledger under the open's session. Every other ledger that holds an act is exit 2,
a ledger that a check refilled among them. A check whose event is replace or return reads a ledger of both as
the first pattern's written acts followed by the second pattern, whose first version is that of the first row
behind them, and exits 2 where that version stands at or below a version of the first pattern; rows that
refill the first pattern are no second pattern. Such a fill and such a check exit 2 where
cell-generation.<ordinal> stands and is refused or two such records stand. A fill and a check of another
event read no generation record.
Under the event return, a start in the test build takes the former disk of the cycle's generation change
again: where the identity record is of this run, cycle and size and names another serial than the device's,
the cycle's one cell-generation record names the device's serial former and the identity record's serial
successor, and the device holds KESTRIKE_CELL_BYTES and 4096 more. Ahead of its bind, under both locks, that
start exits 2, changing no record's bytes, where the generation record is refused or its successor generation
is not one above its former's, an entry stands at the identity record's staging name, or a mappings record or
a custody mark of this boot stands. It then replaces the identity record with the device's and goes on as any
start; a failed replacement is exit 1. It writes no generation record and no record of the store:
cell-generation.<ordinal> keeps naming the former disk and its successor, the identity record names the
former disk from then on, and a later start on the successor in that directory is refused.
Under another event and in the measure binary, start refuses a device of another serial as a state directory
of another identity.
A check of a replace reads the open record of the start before the judged one and cell-generation.<ordinal>
of the judged start, or of the first of the starts ahead of it that left neither an open record nor a
tenure record, ahead of its connect, and exits 2 where either stands and is refused, or where one of those
starts holds no start record. It reads the generation
record's nine members by name and value, and the record may hold further members. In either arm check
exits 2 ahead of its first request where cell-check.<ordinal> of the judged start stands, so a start is
checked once and the first report stays, and in the event arm where the ledger does not hold the pattern's
whole fill, holds a row under a session that no accepted open of the cycle names, or leaves no key invalidated or no key live. Each key whose last ledger line is
an invalidation and whose first read missed is read once more behind the last refill, and rules 1 and 2
judge a hit there. In the event arm the check reads check:4 where rules 1 to 4 hold and one of these does:
the generation record is absent; its successor generation is not its former generation and one, its
successor attempts are not 0, its two owners differ or its two serials are equal; its former generation and
attempts are not that open record's generation and session; its successor generation is not the judged
open's, or the judged open's session is not the first of that generation; the identity record names another
serial than its successor's; under report open that open record is not the start the record names, or is not
refused with the code the record names, or that code is not the loss the record states: BlankDevice, or
OtherDevice where the record names the volume whose label the disk carries, each behind MetadataOutcome:: in a
record of the gated owner, whose refused open names the tenure ahead of its own bump; under report harness that
open record does not read warm or cold; a key's first read answers a hit and
the ledger holds no fill of that key under the judged open's session, so the new disk did not start empty;
or a key whose last ledger line is a fill answers no intact hit at that version behind its refill. The
control arm reads both records and judges none of these. Under the fixture
owner, which keeps no coverage, a pass shows that the new disk answers no invalidated key; it does not show
that an invalidation outlives the disk.
A check of a return judges the last start as the return of an owner behind a later one. The event is the
caller's statement that a later owner took the volume, and rule 5 rests on that statement: it passes a refused
open that answers no key with a hit and whose reason code is its owner's code of such a start, and it fails
every other refused open and every accepted one. The fixture owner's code is StaleSession, which the volume's
cold attach gives where a root on the medium stands at or above the open's session; a session store that was
lost gives the same code. The cold attach validates the root pair ahead of that comparison, so a pair that its
validation refuses gives that refusal's code, whatever sessions its roots hold, and fails rule 5. The gated
owner's role read judges the bound volume's record ahead of the shard record's hosts. Its codes are
Recovery::Waits, where that volume's record reads provisioning or fresh under a shard record that names
another volume, or the shard record names that volume, another host its owner and this host in no role;
Exit::Retired, where that volume's record names another shard, reads retired or deleted, or reads active under
a shard record that names another volume; Exit::Retire restart::Check::NotHolding, where the restart refuses
its first Report on the registrants it observed, as where a pair that the volume record does not admit holds
the device or is registered, or the device is held under another reservation type than type 2; and
MetadataOutcome::StaleSession. A start whose shard record names its host the
standby ends Exit::Stopped, the code of a start that was stopped, and fails rule 5, also where a later owner
took the volume. A
store error (StoreError::...) and a device that nobody holds and whose registrants the volume record admits, as
behind a reboot of the instance (Exit::Refused Restart(Unheld)), are refusals for another cause and fail rule 5.
Beside a pass of rule 5, RESULT carries the member order: shown where the ledger holds a line of a later
generation than the open record's, so that the record's session stands below that line's, and unshown where
the ledger holds no such line or the record states no generation. A refused open of the fixture owner
records the session its open drew. A refused open of the gated owner records the generation g and the session
g * 2^32 + 2E of the tenure that the shard record named when the start read its role, and null for both where
the start read no shard record, read E = 0 or E above 2^31 - 2, or read a generation of 2^32 - 1 or above.
A return is judged at the first start behind the change. A store that is new over a used medium reads
MetadataOutcome::StaleSession at each start whose session stands at or below the highest root on the medium,
and its first start above that root opens cold: where that root stands at the session of the store's first
start, that start is refused and the second opens cold. A gated cell's own commands make
two returns, and neither reads order shown: the store they seed stands at generation 1 and, in a cycle with no
replace, they flip no tenure, so the ledger they write holds no line of a later generation. Where such a
return passes rule 5 its order is
unshown, and an accepted open fails rule 5 and carries no order. A store directory that is removed is such a new
store. A store
directory that is set back to an earlier copy of itself is accepted by the store, which compares its records
with nothing outside the directory, and the next start opens where the copy's records lead it: a warm open
meets no refusal that marks the return, and a cold open is held to the roots on the medium as a new store's
is. A takeover and a foreign holder need a writer of the store or of the device's reservation
that a gated cell has not got. A flip has one in the gated case replace, which runs in a cycle of the event
replace on a volume that several hosts can reach; hardware_tests/gated/guide.md states it.
Behind a generation change the store refuses the former disk's draw ahead of a session and of the attach: its
shard record names the successor's volume active. The gated owner reads the same record as its role and ends its
open refused, ahead of its connect; its open record names the tenure of the shard record, which is the
successor's.
Rule 5 takes store-superseded as the fixture owner's second code of a return, and no start of this build
records it. The gated owner's code of a returned disk is Exit::Retired. Behind a generation change the
event arm of a check of a return passes one history alone: the judged open reads its owner's code with the
former's generation and session, or for the gated owner with those of the successor's accepted open, the identity record names the generation record's former serial, the first start at
or behind the record's ordinal left an accepted open at the successor generation and each later one a refused
open of that code, the first pattern stands whole in the ledger under the session of the last
accepted open ahead of that ordinal, at generation g, and the second pattern stands whole behind it under the
session of the successor's open. A start is passed over in these readings where its start record reads whole
and it left no tenure, open, ready, took, end, endings, pending, fence, overwrite, readback, late, instant,
loaded, successor, returned or gated record, no gated owner's record of its last status and no hold record of the
fixture owner's, as a start refused at its bind does. RESULT then
reads order shown. Every other check of a return behind a generation change reads check:5, whatever rule
fails: an accepted open of the former disk, a hit beside its refusal and a pass under StaleSession among them.
That arm exits 2 where no pattern record stands behind a generation change. An open refused by that code with no
generation record reads check:5 as well. The return's start exits 1, and so does the stop behind it. On a disk
that holds a label, a store that lost its records draws a session and its open answers OtherDevice ahead of
the comparison of sessions, so StaleSession is no code of a return there. A run on a host reads no byte of the
former disk, so a pass states nothing of its bytes. The premise of these readings: the cell runs one command
at a time in a state directory of root's alone, so no other hand changes the store or a record between two
reads of one command.
The control arm drops the event's rule and keeps the event's inputs. A control pass of a successor shows
rules 1 to 3 over the successor's own answers. Rule 1 holds a hit to the successor's last fill of the key, or to
the former's last fill where the successor has none, and it credits the former's fills only where the former's
open record reads accepted. A stale hit by the successor, at a version that the former owner filled and then
invalidated, fails rule 1 in both arms where that last fill stands at a later version or where the former's
fills are not credited; elsewhere an intact hit fails rule 2 in both arms behind a boundary record, and with
no boundary record it is rule 6's to find, and the control arm leaves it unjudged.
The unit's stop timeout is half of KESTRIKE_CELL_LIMIT_S: the owner drains for at most a quarter of the limit,
which leaves it a quarter for its clean stop before the service manager kills it, and stop waits one whole
limit for the unit's end. The owner's release of the device behind its stop has no deadline of its own: it
starts once the driver has stopped, whatever that timeout leaves. The owner's parting behind its stop has an
end one sixteenth of the limit ahead of the unit's stop timeout, counted from the owner's first reading of the
stop request while it serves. The end has no time left where the owner reads the stop request first ahead of
its serve or behind it, and is unread where the clock cannot be read. Behind its release the owner reads the
returned block node until that end. The owner attempts to publish status 1 and exits 1 where the clock is
unread, time runs out before a whole read, or the read returns fewer than 4096 bytes or fails. The end entry
can be missing or belong to another writer if publication fails. A resolution already in flight can delay
the owner past that end. An open or read still held by the kernel stays on a thread of its own; the owner
stops waiting at the end and attempts to publish status 1. An owner that fails ahead of its serve
hands the device back by the same release. The hand-back opens a node-read window of one whole limit
when release returns and requires a whole read inside it. A resolution already in flight can delay
hand-back past the window. If the service manager ends the owner before it publishes, no end record
is written. A release the owner left undone is the stop case's,
storage::device::spdk::hardware_tests::cell::commands::stop.
Required variables:
  KESTRIKE_CELL_RUN          the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CYCLE        the cycle, a whole number
  KESTRIKE_CELL_DEVICE       the volume's block node, /dev/<name>
  KESTRIKE_CELL_BYTES        the bytes the owner may write: a multiple of 4096, sizes.volume_gib * 2^30,
                             and at least 4096 below the device's size
  KESTRIKE_CELL_STATE        the state directory: mode 0700 under root-only ancestors, outside /run and
                             /var/run as spelled and as resolved;
                             its path spelled as its components, with no parent step, no final link,
                             no white space;
                             its path with /owner.sock fits a Unix socket address, 107 bytes at most;
                             for start, on a file system that gives an unnamed file (O_TMPFILE), with
                             /proc mounted: start links the identity record from such a file and takes
                             its lifecycle lock through /proc/thread-self/fd; start also holds it, behind
                             the owner lock and ahead of the device probe, to the soak store's rule for
                             its state directory, outside the volatile roots by identity and on a file
                             system whose type reads other than tmpfs and ramfs, and the owner's store
                             holds it to that rule at each draw; stop, fill and check apply no such rule
                             of their own;
                             a scan of its records counts each of its entries but its two lock files,
                             cell-lifecycle.lock and bind.lock, and refuses past 16384:
                             start, fill and check then exit 2, and stop exits 1 behind the unit's end
                             and the release, a refused release included; start, fill and check also
                             exit 2, leaving no record, where
                             the entries and the command's reserve (64 for start, 8 for fill, 8 for
                             check) pass 16384, and each refusal may leave the lifecycle lock
                             file; the owner refuses its entry with the code history
                             where the entries and its reserve of 13 (the tenure, took, open, ready
                             and end records, the custody mark, the owner socket, the owner file,
                             its scope record, the release's handoff directory and the soak-store
                             directory of its authority's draw, with a staging name for the tenure
                             record and one for the publishes behind it), with one more for each
                             record that a gated start leaves ahead of its tenure record, its
                             takeover's form and its instant, pass 16384, and refuses
                             behind its attach where the entries and the 11 of
                             that reserve it has yet to write pass 16384; its
                             check at its handback that its start is still the last reads the start
                             records with no such bound, so that an owner that stopped cleanly past
                             the bound still clears its custody mark and hands the device back.
                             stop accepts control characters that are not white space in the state path
                             for recovery; other commands refuse them.
                             Commands other than stop refuse Unicode noncharacters in the state path, and
                             start refuses one, and a control character, in any value that it passes to
                             its unit.
                             start opens the state directory once and, from its lifecycle lock on, reads
                             and writes its records in that directory, whatever the path names later.
                             It hands its owner two more variables: KESTRIKE_CELL_LAUNCH, 32 hexadecimal
                             digits drawn for this start, and KESTRIKE_CELL_STATE_ID, the device and
                             inode of that directory. The owner refuses its entry unless the directory
                             at its state path has that identity, reads and writes its records in the
                             directory it opened there, and states the identifier as the member launch
                             of its open record and its ready record. start's wait refuses a ready or
                             an open record of another launch or of none; fill, check and stop read the
                             records of any launch. The owner's entry holds the owner lock through its
                             tenure record, and takes the one step that its command gave it ahead of that
                             record: a gated owner leaves the record of its takeover's form there, and no
                             other owner gives a step.
  KESTRIKE_CELL_LIMIT_S      seconds of CLOCK_MONOTONIC each wait of a command may take, 1 to 604800. start
                             and the owner refuse a limit whose eighth is below twice its rig's patience, one
                             for a checkpoint's last write and one for the close:
                             below 160 on a bound volume
  KESTRIKE_CELL_WC_MANIFEST  the write-combining manifest a bind checks
  KESTRIKE_CELL_WORKLOAD     the workload file, for its sizes and weights: a regular file of 1 MiB at most.
                             Keep the file unchanged from start's read through the owner's open: an owner
                             that reads a file of another digest than start read refuses ahead of its entry.
                             The owner records the SHA-256 of the file it loaded in its ready record, which
                             stays pending until the owner confirms it. start's wait fails on a confirmed
                             record of another digest than the file start read, and fill and check
                             refuse a file of another digest than the last start's owner recorded
  KESTRIKE_CELL_SEED         the pattern's seed
Optional:
  KESTRIKE_CELL_KEYS         the pattern's key count, 1 to 16777216; 2048 where unset. The owner lays out
                             twice the count, and a count whose layout prefix reaches KESTRIKE_CELL_BYTES
                             is refused
  KESTRIKE_CELL_EVENT        replace, return, successor or cut: the rule of 4 to 7 that check adds
  KESTRIKE_CELL_ARM          event, or unset, has check add the event's rule; control has check read the
                             event's inputs and judge the cycle with no rule of 4 to 7; start, the owner,
                             fill and check refuse another word with exit 2, and stop reads no arm
  KESTRIKE_CELL_EXERCISE     volume-in-service, or unset: the start of that exercise opens a volume of the kind
                             ebs that a build of the binding file's start form stopped, whose owner line
                             states no format ID. start and the fixture owner refuse another word, and the
                             word on a volume of another kind, with exit 2; no other command reads it
  KESTRIKE_CELL_PEER_OPEN, KESTRIKE_CELL_PEER_LEDGER
                             the peer's open record and ledger, with the event successor and no other;
                             a successor takes no peer beside the boundary record of a refused
                             successor, stated below, and is refused with neither a peer nor a
                             boundary record;
                             fill and check refuse a peer whose open record names another run or
                             cycle than this cell's open record;
                             a successor's event arm reads check:6 wherever its check reaches rule 6
                             with no takeover boundary; the gated start and the gated owner take no
                             successor and exit 2 with
                             `KESTRIKE_CELL_EVENT: unsupported: successor under the gated owner`,
                             the gated start ahead of its launch and the gated owner ahead of its tenure
                             record and every custody step; fill and check behind a gated open record
                             take a successor with the peer and the takeover boundary, and exit 2 ahead
                             of any connect where the boundary is unset, with
                             `KESTRIKE_CELL_BOUNDARY: unset: a successor under the gated owner is judged by its takeover boundary`
  KESTRIKE_CELL_BOUNDARY     the takeover boundary's record, with the event successor and no other: a
                             copy of the former owner's cell-boundary.<ordinal> as its probe left it,
                             one line, which the gated guide states. check holds the record to this
                             cell's run and cycle, to this host's instance ID, to the two opens' sessions
                             and to the peer's ledger, and exits 2 where one of them differs, where the
                             record names no successor session and where it holds fewer than its two
                             replies with no word silent. The successor's session may be that of an
                             earlier accepted open of this cell in the cycle. Behind the record rule 6
                             judges the former owner: it reads check:6 where a reply is an
                             acknowledgment, a hit or a mismatched read, where the peer's ledger holds a
                             line behind last_seq, where the record's last acknowledgment bears an instant
                             behind the second listing's, and check:6-silent where the record states silent,
                             which shows no reply and no acknowledgment, with one silence excepted: a
                             former owner that the product ended on the request for its device. The
                             record shows it where nobody listened at mark and at probe and its
                             former_end states the cause Exit::Rerun(ControllerEvent): DeviceRequest,
                             the words of the tenure's end and the kind of the event its driver held,
                             at an instant at or behind the last acknowledgment's and the detach's ask
                             and ahead of the second listing's; every other end reads check:6-silent: a
                             cause that states no kind, another kind or a requested stop, and a former
                             with no end record. RESULT's member former states which way rule 6 judged
                             the former: judged answered with its replies, or judged ended with the
                             cause and the instant. It stands under the event arm where the check
                             passes or reads check:6; under check:6-silent, under the control arm and
                             behind a failure of rules 1 to 3 RESULT holds no such member, and
                             neither under a check:6 of a former that left an ask unanswered
                             where the record states no such end. A pass by
                             the former's end shows that the former's last recorded acknowledgment is
                             not behind its end, whose instant the record gives, that the product
                             ended its tenure on the request for its device, which the kind states,
                             and that its ledger holds no line behind last_seq; it shows no former
                             owner that lives on behind the takeover, and the end record does not say
                             whether the driver's stop was proven. The record states
                             the store as carried: rule 2 then holds a hit to the former's lines at or
                             below last_seq ahead of the cell's own, and at the open that took the store
                             over rule 3 owes a warm open and a hit of each key whose last such line is
                             a fill, and check refills no key. Behind CLOCK check prints one line
                             INVALIDATED for each invalidation the former acknowledged at or below
                             last_seq: its key, its version and this cell's answer, miss, later or
                             stale. Beside them RESULT carries the member inherited: owed, the count of
                             keys whose last line at or below last_seq is a fill and that this cell's
                             ledger names in no line, hit, how many of them answered a hit, and missed
                             and excused, the others by number, excused where the key is that of the
                             former's first unrecorded act. A check behind this cell's own fill owes
                             none, so the first check alone shows what the former acknowledged; the
                             report's missed_fills counts the missed and excused keys too. fill reads
                             the record's form, run and cycle alone, and exits 2 on a record of the
                             second form.
                             The record has a second form, which the gated case refused leaves on the
                             owner's host of a volume of attached reach: excluded_by reads refused and
                             store reads one-host; refusals holds the provider's error code VolumeInUse
                             with the instant the attach was asked and the volume, and the product's
                             variant SingleReach; probe names the key and the version of the fill the
                             case asked for and the seq of the ledger line it appended behind the
                             acknowledgment, or null; the successor's session is null; and the record
                             holds neither the detach, the listings nor the invalidations. check takes
                             it with the event successor and no peer, on the owner's own cell, and
                             exits 2 where it is given beside a peer, is another text than the highest
                             cell-boundary.<ordinal> at or below the last start in the state directory, names
                             another run, cycle or former cell than this cell's and this host, a
                             successor session, another code or another variant, or holds no reply and
                             no word silent; where the state directory's mappings record names another
                             volume, states no volume of attached reach or does not stand; behind a
                             gated open; and where a record of the first form is given with no peer.
                             Behind it rule 6 judges the owner's service: it reads check:6 unless the
                             two replies are an acknowledged fill and a hit, the judged open stands
                             under the record's former session, the ledger holds at the probe's seq a
                             fill of the probe's key and version under that session, and no ledger
                             line stands under a later session; a record that states silent reads
                             check:6-silent. While the ledger lacks the probe's line check refills no
                             key. Rules 1 to 3 judge the owner as a check with no event does, and
                             check prints no line INVALIDATED
                             The record has a third form, which the gated mark leaves on the former
                             owner's host in the takeover's forms foreign and refused: excluded_by reads
                             preempt and form states the word. The gated check takes it with the event
                             successor and the peer, behind a start that was given that word, and exits
                             2 behind any other start. It holds no detach and no listing, so rule 6
                             compares no instant. The gated guide states its members, the causes of a
                             former's end that pass and the rules that the gated check adds
  KESTRIKE_ALLOW_NO_IOMMU=1  on a host with no guest IOMMU. There the owner starts its environment only where
                             every hugepage of the host stands in a reserved pool: it refuses, with a reason
                             that starts with hugepages, an overcommit setting or a size's overcommit or
                             surplus count that reads above 0 or as no count. There it also refuses, with
                             a reason that starts with registration: Frames:, a host whose kernel can move
                             a huge page by itself: a host with no IOMMU needs cma=0 with no numa_cma= on
                             its kernel's command line and vm.enable_soft_offline=0. Behind a stop that
                             exits 1 there, the next start of the boot is admitted over the standing
                             binding, and its owner starts only behind its proof that the volume's
                             controller is quiet while it cannot write memory; where the proof is refused,
                             reboot the host before the next bind.
Set by start for the owner alone:
  KESTRIKE_CELL_ORDINAL      the start's ordinal, which names its records and its unit
  KESTRIKE_CELL_WORKLOAD_SHA256
                             the SHA-256 of the workload file as start read it and chose the owner by, 64
                             lowercase hexadecimal digits. The owner exits 2 where the variable is unset, is
                             not 64 lowercase hexadecimal digits or differs from the SHA-256 of the workload
                             file the owner read. It refuses ahead of its entry, so it writes no record of
                             the start, binds and attaches nothing, opens nothing and leaves the owner file
                             as it stood; start's wait then ends on a unit with no open record or at its limit
  KESTRIKE_CELL_IMAGE_SHA256 the SHA-256 of the executable start ran from, read through the exe link of
                             start's own process under /proc, 64 lowercase hexadecimal digits. The owner
                             exits 2 where the variable is unset, is
                             not 64 lowercase hexadecimal digits or differs from the SHA-256 of the owner's
                             own executable, read the same way. It refuses ahead of its workload's read and
                             its entry, as above, so a file put at the executable's path between start's
                             read and the unit's start takes no step of an owner; a build published at that
                             path in between is refused as well
Every command exits 2 for this text, a refused input or a state directory of another identity.
An input file (the workload, the manifest, the peer's two files, the boundary record) whose path lies in the
state directory or passes through an entry of it is refused with exit 2 by each command that reads it.
A clean stop publishes cell-owner-scope, one line that holds the run, the cycle, KESTRIKE_CELL_BYTES and the
SHA-256 of the owner line, ahead of the owner file cell-owner. The owner line holds 128 bits drawn at that stop:
a later clean stop draws its own 128 bits, so its owner line differs from an earlier one's unless the two draws
are equal. A failed draw cuts the stop with `owner-nonce` ahead of the warm-envelope charge and of the
checkpoint's writes: the owner file, its scope line and the authorization stay as they stood. The stop still
runs the volume's shutdown.
A shape has a warm guard where the bitmaps a warm
load keeps take at most 2^26 bytes, as the measure's usage text sizes them; for such a shape the clean stop first
charges the warm attach of its checkpoint against the budget of one attach, 2^28 bytes, and, where that charge
is refused, ends with `warm-envelope` and the refusal named, writing and publishing nothing. For an owner file
that is not canonical or names another device, an open goes on to a cold attach and removes the file ahead of
it. An open refuses a canonical owner file naming this device whose cell-owner-scope is absent or not canonical
(owner-unbound), cannot be read (owner-file) or names another digest, run, cycle or byte count (owner-scope),
with nothing attached, the owner file kept and cell-owner-scope kept where it stands. A zeroing removes the owner
file, and the measure command zeroes
ahead of its serve stretch and its refill. No command here zeroes: such a file stands, and each later start is
refused the same way, until the operator empties the state directory.
The fixture owner's open gives its warm load one limit: the wait's end stands one limit past a reading of that
owner's clock ahead of the open.
Each turn of the load's wait starts with a reading of that clock, and the load is polled in that turn while the
reading stands under that end. At a reading at or past it with the load still running, the open shuts the warm
volume and attaches cold as the fallback with the reason Bootstrapping. Where the warm volume's shut fails behind
that reading, the open starts no fallback and reads refused with the reason Bootstrapping beside the failed stop
step, and the owner file stands. At such a reading with the load verified and its replay still pending, the open
starts no fallback and reads refused with the reason Replay, and the owner file stands. Where a reading in that
wait fails, or the reading ahead of the open gave no end, the open shuts the warm volume and reads refused with
the reason warm-wait, and the owner file stands.
start's wait for the open record is one limit of its own, counted from start's reading behind the launch, so it
can end ahead of the owner's.
The owner reads the unit's stop request ahead of each turn of that wait and ahead of the fallback's attach.
Where the request is set, the open shuts the warm volume where it still stands, starts no attach and reads
refused, with the reason warm-wait in the wait and attach ahead of the fallback, and keeps the owner file. A
poll in flight ends ahead of that reading.
A clean stop also publishes, ahead of cell-owner-scope, the device's authorization of its warm open: one line in
the device directory /var/lib/kestrike-cell, outside every state directory, under the hex SHA-256 of the volume's
serial, holding the serial and the SHA-256 of the owner line. An open loads an owner file only where that line
names it; any other owner file that passes those checks and fits the shape's layout opens cold as the fallback with
the reason Unauthorized, and an unreadable line refuses the open (owner-file). A device directory that is no
directory of mode 0700 of the cell's user refuses an open, a clean stop and a zeroing alike (device-directory).
A state directory at, inside or holding the device directory is
refused (state-directory), by its spelling or by its resolved path, or by its device and inode where a bind mount
gives one directory two names, as is one at or inside a staging name /var/lib/.kestrike-cell.staging.<pid>, and each
command refuses such a KESTRIKE_CELL_STATE ahead of any act. These checks read the two directories and their
ancestors alone: a mount of the device directory below the state directory is read by none of them, and the host's
layout must not make one. Where a check cannot read the device directory or /var/lib, for a cause other than an
absent entry, each command but stop exits 2 (`device-directory view <kind>`). stop goes on there to end the unit
and release the device, unless the checks that need no such read show such a KESTRIKE_CELL_STATE.
Every tenure must see the host's device directory: an open, a clean stop or a zeroing whose mount namespace, root,
/var/lib or /var/lib/kestrike-cell is not the one process 1 of the host sees, or cannot be compared with it, or whose
/var/lib or an ancestor of it is owned by a user other than root or writable by its group or others, is refused
(device-directory) ahead of any use of the device directory; the caller's root must be the same mount as process
1's root, by its mount id. A device directory that is a symbolic link, or that holds an entry that is itself a
directory, is refused the same
way (device-directory). An open, a clean stop and a zeroing each open the device directory once, with no link
followed at its name, read its type, owner and mode on that descriptor, and read, remove and write the line
through it. The open's descriptor lives as long as its tenure, and the tenure's first fill or invalidation
revokes the line through it. A directory put at /var/lib/kestrike-cell behind such an open answers no read and
takes no removal and no write of that open, stop or zeroing. A device directory that is moved away between two
tenures takes its line along, and the next open goes cold (Unauthorized). A directory that was moved away or
replaced must not be put back once a tenure or a zeroing ran without it: that tenure or zeroing revoked nothing
in it, and the line it kept would name an owner file of an earlier tenure again. The holds cover an exchange
during one open, clean stop, zeroing or tenure, and no time between two tenures. One that is moved away or replaced
between a tenure's open and its clean stop cuts the stop (`device-directory moved`) ahead of the owner file's
retirement and of the checkpoint's writes: the owner file, its scope line and the line stay as they stood, and
the stop writes no line elsewhere. A clean stop makes the device directory only where its tenure's open found
none and none stands at the stop. The operator's precondition: /var/lib and its ancestors stay in place and
visible during each tenure and between successive tenures of the device, across reboots too, with no host mount
that redirects or hides /var/lib or the device directory. The cell does not detect a breach of that precondition,
and the claim holds only while it is kept. Every build that runs a tenure on the device must hold the
authorization: a tenure that a build without it runs in another state directory revokes nothing, and the first
directory's next open then attempts a warm load behind it; the load's own checks of the session and of the
checkpoint it reads from the medium decide whether that open is warm, with its check of the format's ID. A clean
stop writes into the owner line the ID of its volume's format, 16 random bytes that each format draws and writes
into both root blocks, and a warm open compares that ID with the one its volume read. Another ID, or a device
that holds none, shuts the warm volume and opens cold as the fallback with the reason OtherDevice, on a volume of
the kind ebs as on nvme and hdd, whose root gate answers that word for another label. The ID states which format
of the volume wrote the line, and so which run, since each measured run zeroes its device first; the session and
the checkpoint state which tenure of that format. An owner line without the ID, as an earlier build wrote it,
opens cold once with the reason Unauthorized, and the clean stop behind it writes a line with the ID. The start
under KESTRIKE_CELL_EXERCISE=volume-in-service alone loads such a line where the device's authorization names it,
and its open record's member format_id says that the line stated none and gives the ID that the volume read. A
build of the binding file's start form writes no ID and compares none; it loads a line that states one by the
line's digest, which holds the ID. A load that its root gate or its checkpoint refuses keeps that refusal's reason,
whatever ID its volume read. A build ahead of the ID reads a line that states one as no canonical owner line
and opens cold as the fallback with the reason OwnerFile. The first clean stop creates the device
directory at the staging name /var/lib/.kestrike-cell.staging.<pid> of its own process, while it holds the lock of
the file /var/lib/.kestrike-cell.staging.lock, which it creates with mode 0600 and leaves in place, and removes
only that staging name, where it is an empty directory of the cell's user; a file or a non-empty directory there,
or a lock file that is no private regular file of the cell's user, cuts the stop (owner-authorization). A creator
tries the lock up to 100 times and pauses 10 ms between a try that finds it held and the next; where the
hundredth try still finds it held, the clean stop is cut with `owner-authorization WouldBlock`. A
staging directory a process left when it ended stays until the
operator removes it with `rmdir /var/lib/.kestrike-cell.staging.<pid>`, or until a later process given the same ID
removes it at a first creation of its own, while it stands empty.
A cold open, a tenure's first fill or invalidation, a clean stop and a zeroing
revoke the line durably ahead of their first write. The state directory's owner lock holds one user of the device
from the line's read through each revocation inside that directory; no lock spans two state directories, so the
claim covers tenures of one device that run one after another and none that overlap. A tenure on another host
revokes nothing here, and a medium and line rolled back together, or a line restored from a copy, lie outside
the claim.
start exits 0 for a warm or cold open it reports successfully, 1 for a refused open or a unit that ended
with no open record, 2 if a unit of the cycle is still active or the state directory's lifecycle lock is held.
One rule holds the lifecycle lock for fill and check. fill, behind its connect, and a check that finds no
ledger take that lock without waiting, count their reserve again under it and hold it through the writes that
add their entries: fill's ledger and pattern record, check's ledger. A check over a standing ledger takes no
lock. Each exits 2, with no ledger and no pattern record added, while a start, a stop, a fill, a check or a
measure command holds the lock and where the entries and its reserve then pass 16384, and exits 1 where the
lock file cannot be opened or locked for another reason, an open that would block included. check reads the
ledger's absence again
under the lock and exits 2 where an entry took the ledger's name behind its first read. Where check's creation
fails ahead of the link of the ledger's name, or at that link, check exits 2 and has added no ledger. Where it
fails behind the link of the ledger's name, its outcome is unknown: check exits 1 and names the entry, which
may stand. Ahead of a refusal fill may have repaired a torn tail of a standing ledger, and each may have
created the lock file.
start exits 1 if writing or flushing its OPEN line fails. start waits one limit for standard output to take
that line, and a line that standard output has not taken at that limit is a failed write: start ends its unit
and releases the device as behind a failed wait, and waits one limit as well for that release's RELEASE line.
start exits 1 too where the units' listing,
the start record, the bind, the custody check, the launch or the wait for the
open record fails, where an identity record that start wrote stays behind a failed sync of the state
directory, where the entry at the identity's name is unread behind start's link, and where the claim's mark
cell-identity.tmp held start's line under a second link (an earlier claim that ended unresolved or stopped
before the mark's removal), stood as no regular file or unread, or had an unproven removal behind a claimed
verdict or by the admission; a refusal of the identity record comes first, exit 2. Where the state directory's
sync for a standing identity record of start's line fails, the state directory is refused, exit 2, and so it is
for a mark under a second link that holds another line and for
an identity's name that holds another entry than the one start linked, behind that link or behind a failed sync.
While cell-identity.tmp holds start's line under a second link, each later start of that run, cycle, size and
device that reaches the mark exits 1 the same way, until the operator on the rig at rest removes the entry of the
mark's device and inode number at cell-identity or at cell-identity.<pid>.aside and then the mark. A sync of the
state directory goes between the two removals: without it a loss of power can bring the entry back with no mark
beside it. A cell-identity of another device or inode number stays, and where a mappings record of this boot
stands the operator removes the mark alone: a start that finds a bound volume and no identity record exits 2.
Ahead of a one-link mark's removal, and where no mark stands, start lists the state directory, at most 16384
entries, and exits 2 while an entry cell-identity.<pid>.aside stands that is another file than the mark, an
identity that a removal took from cell-identity and did not return, and where that listing fails or holds more
entries; the mark and the entry stay until the operator on the rig at rest removes that entry.
start exits 1 where the test executable's path is unreadable or not UTF-8.
start's wait for the open record fails where the owner's confirmed ready record holds another digest than the
SHA-256 of the workload file as start read it; start then prints no OPEN line and exits 1.
Behind a failed launch or wait, start releases the device only
where its unit never started or is shown ended; else it releases nothing, names the unit and exits 1, and
stop ends the unit and releases. start refuses a state directory that does not exist with exit 2
and creates none. fill exits 0 at the pattern's end, 2 where the ledger already holds an
act (a cycle's pattern is written once, and a cut fill leaves its cycle to check), 2 where the cycle's pattern
record stands over a ledger with no act (an earlier fill connected, and the owner may count one acknowledgment
more than the ledger holds rows; fill then sends no act of the pattern, also where it finds that record only
behind its connect, and the second fill of a returned host alone is sent over a standing record), and 1 where
the owner refuses, answers under another session than its open record's, the channel ends, or a ledger or a
pattern record that fill finds behind its connect refuses it. fill
and check exit 2 where a record of the cycle that they read is refused: an
open, end, tenure, took, ready, endings, pending, fence, overwrite, readback, late, instant, loaded, successor, returned
or gated record, a gated owner's record of its last status or a hold record of the fixture owner's above the
last start; the last start's start, open, tenure or ready
record, an open record of the last start with no tenure record, and a warm or cold open with no ready record;
and, where the last open names no owner file, a record of an earlier start. check exits 2 too behind a warm
or cold open with no pattern record, which it reads ahead of the end record; a check that is given the takeover
boundary holds the peer's ledger to the cell's seed and key count and judges a successor ahead of that cell's
own fill, with no pattern record and no ledger. fill and check exit 2 too where the
pattern record that they read ahead of the ledger cannot be read or names another workload, seed or key count.
stop exits 0 in three cases, each with the device released before the limit:
stop ended the unit now and the last start's end record reads status 0; it found no unit and that end record
reads status 0; or no start of the cycle left an open record and stop ended no unit now. stop exits 1
while a custody mark of this boot stands, and while any mark stands where the boot id is unreadable: the
owner writes it ahead of its attach where KESTRIKE_ALLOW_NO_IOMMU=1 is set and
behind an unproven driver stop, a registration that failed with its error retained or a registration's undo
that failed, on every host, and a proven stop of the cycle's last start removes it behind its read of the
start history and its removal of its took record. start carries a well-formed mark of this boot, untouched,
through its admission, its bind step and its read ahead of its launch to its owner. Under such a mark start
goes on only with the reuse of the standing binding: any other step is refused by the mark's standing line,
so no bind runs under the mark, and a release under it is refused by its own read. The owner reads the mark ahead of its environment, and that
read removes the mark only behind a proof that the volume's
controller is quiet
while it cannot write memory: under the owner lock and the lock of the controller's address it holds the PCI
pair of the function at the recorded address to the record's pair, reads the
hugepage counts, opens the function by its config file, refuses a function that has a function-level reset,
opens the function's device file through its group, at which the kernel clears bus mastering, reads the
command register and the controller's registers, disables an enabled controller and reads the disable back
with bus mastering still clear and no request of the function pending, and closes every descriptor. That proof alone removes the mark, by its bytes:
no variable, option or word does. Where a step is refused the owner refuses with the mark kept, nothing mapped
and no environment, in a line that names the step, and the host is rebooted, by a platform reset and no kexec,
before the next bind; a release, a bind and a measure under the mark stay refused. The proof undoes no write that the controller
made before it: from a kill to the close of the dead
owner's device file the controller can still write the memory the owner held, which an IOMMU alone closes.
Where
the stop mark cannot be written behind an unproven stop, the owner does not end: it keeps the owner lock and
writes the mark again each second, and ending it there is a killed owner. Where a start's attach refuses with
its controller still attached, the owner does not end either: its thread parks behind the attach's refusal,
and ending it there is a killed owner. From an unproven stop until its mark
stands, the owner asks the service manager to extend its unit's stop timeout, once at the stop and again each
second, or each quarter of that timeout where that is shorter. While the manager takes the asks, a stop of the
unit by stop or by a failed start reaches that command's limit with the owner running: the command releases
nothing and exits 1. A reload of the service manager during that stop can end the owner at its unit's own stop
timeout, which is a killed owner. The owner's queue holds each Rust
line sent through `said` until the mark stands. The owner and the measure command hold the lines that SPDK
and DPDK log in a buffer of 65536 bytes until the queue is written, and write them behind it with the count
of the lines a full buffer refused; where the mark's write fails, a thread of its own writes the lines held
so far. The hold takes the lines of SPDK's log and of DPDK's log stream alone: a native library's own write to
standard error is not held, and a stalled write there can hold the mark. The owner installs the mark by a
link of a file it wrote with no name and holds that file open. A file that another writer puts at
cell-unstopped stays: an owner that finds one at its install refuses its tenure, a proven stop removes the mark only where
the name still holds the file the owner installed, and the write behind an unproven stop takes a file that
holds this boot's id as the mark and fails on any other. One file is excepted: a stale mark, the well-formed
id of another boot, is removed ahead of an owner's install and ahead of the write behind an unproven stop,
whoever wrote it. A record that stop reads and
refuses ends stop with 1 behind the unit's end and the release, a refused release included: stop reads the
names of the start, open, end,
tenure, took, ready, endings, pending, fence, overwrite, readback, late, instant, loaded, successor, returned and gated
records, of the gated owners' records of their last status and of the fixture owner's hold records, each tenure
record, the open
record of each ready, hold, pending, fence, overwrite, readback and late record, and the last start's
start, open and end records. Over a state directory of another
identity stop ends its units of the cycle and releases nothing: it exits 1 where it ended a unit now, a unit's
end failed or it left a unit running, and 2 where it ended none and no custody mark holds it at 1.
Over a mappings file that reads whole and that the kind's read of a standing record refuses, such as one that
records an ENI, another original driver than nvme or a device of another kind than ebs,
or that records an ebs volume of another serial than the identity record's, stop exits 2 and ends no unit, a
standing custody mark included. stop makes that read when it begins, where a refusal takes no lock, and again
under the lifecycle lock.
While another command holds the state directory's lifecycle lock, stop ends no unit and retries taking the
lock within one limit. If stop cannot take the lock within that limit, it exits 1 and releases nothing. A
command that keeps the lock holds each stop at exit 1 with its unit running until that command returns or is
ended. Under
that lock, which a start holds from ahead of its bind through its wait for its owner's open, stop reads its
kind's standing record ahead of its first unit's stop.
The measure command takes that lock ahead of its admission and keeps it until its tenure holds the owner lock,
or until it has handed the device back where no tenure does. A stop beside it ends no unit and releases nothing
while the measure command keeps the lock, and its release is refused at the owner lock while the tenure runs.
stop opens the state directory once: it takes its lock, reads its records and releases in that directory,
whatever the path names later. stop ends a listed unit of the cycle only where the unit's environment holds
exactly one KESTRIKE_CELL_STATE_ID and that entry names the directory stop opened. Every other listed unit stays
running: a unit that names another state directory, a unit that states no such entry or more than one, and a
unit whose environment stop could not read. stop names each such unit that its last listing may still show, with
its reason, makes its release where the state directory's identity admits one, and exits 1. End such a unit with
a stop over its own state directory, or by its name through the service manager. stop's read of a unit and its
stop request are two calls: a unit that ends between them, and whose name a start over another state
directory takes in that interval, receives the request.
stop waits one limit for standard output to take its RELEASE line, and start does so for the RELEASE line of
a release ahead of its unit's launch: a line that standard output has not taken at that limit is a failed
write, and the command exits 1.
stop exits 1 otherwise. At a stop the owner drains its operations in flight for a
quarter of the limit and admits each step of its checkpoint ahead of three eighths of it; that deadline bounds
the admission of a step, and a step admitted ahead of it may complete behind it.
A status-0 end record counts toward stop's exit 0 only beside a warm or cold open record of the last start. Where
stop ended no unit now and the last start's end record claims no clean stop, stop makes a final scan. In its final
scan, stop reads the listed open records up to the first it refuses, including one its read finds gone.
check exits 0 where it printed both RESULT and CLOCK, whether RESULT's ok reads true or false: a rule that
fails stands in RESULT's reason_code and leaves the exit at 0. Behind inputs it took, check exits 1, with no RESULT
unless standard output took RESULT and refused CLOCK: the last start's end record's contents are unreadable or
malformed; behind a warm or cold open with a pattern record, the last start's owner has ended; behind a refused
open, an end record that claims a clean stop stands, the socket's
probe fails or an owner listens and the connect fails; no owner
answers within the limit, the channel ends or a wait reaches the limit; the owner answers another run or cycle,
answers an accepted open under another session than its open record's, refuses or fails the read of a key,
acknowledges a read or answers a refill with anything but an acknowledgment; the ledger's lines are not the
pattern's; a check with no event, of a cut or of a replace finds its accepted open under a session below the
ledger's last
line's; the control arm of a check of a return or of a successor finds its accepted open under such a session;
a check of a cut or of a replace finds a pattern line under its accepted open's session; a ledger append fails;
another start stands behind check's connection; the record cell-missed.<ordinal> cannot be written, or stood
ahead of check's first request, so that a fill by an earlier check cannot be excluded, where no rule fails that
check's first reads decide; or
standard output refuses RESULT or CLOCK. A ledger whose rows the reader refuses is a refused input; a row under
a session below the session of the row before it, or under a session no tenure activated, is such a row.
fill and check read the pattern record and the last start's end record ahead of the ledger, so each exit behind
those reads leaves the ledger as it stood: fill's exit 1 behind a refused open, an ended owner or an end record
whose contents are unreadable or malformed, and check's exit 1 behind an end record whose contents are unreadable
or malformed, an owner that ended behind a warm or cold open, or an end record that claims a clean stop beside a
refused open. Beside a refused open, a failed end record leaves check going on to the ledger and the probe. An
end record's name whose entry is no regular file exits 2 ahead of
those reads. A ledger that the reader would refuse is not reached there.
first_hit_ms runs from the start's reading to the owner's reading of the first counted hit. refill_s, behind a
cold open that rule 3 admits or a warm open under an untrusted reading of the clock segment, runs from the
start's reading to check's own reading at the last counted hit. A
hit counts where its bytes are the pattern's at the version of its key's last ledger fill, and a refill counts
through the hit that reads its key again. Each span is null unless all of these hold: the open is warm or a
cold open that rule 3 admits; check and each reading the span subtracts were in the host's time namespace of
one boot (start records its boot id and whether it read its clock in the host's time namespace, the owner states
the same of the reading in each hit reply, and check tests its own); for first_hit_ms, the first counted hit
carries a reading no earlier than check's reading ahead of its request and no later than check's reading at its
receipt; and, for refill_s, check read its clock at the last counted hit and every key whose last ledger line is
a fill answers a counted hit. A kernel with no time namespaces counts as the host's.";

#[cfg(test)]
thread_local! {
    pub(crate) static SNAPSHOTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub(crate) const WORKLOAD_BYTES: u64 = 1 << 20;

pub(crate) const GATED_SUCCESSOR: &str =
    "KESTRIKE_CELL_EVENT: unsupported: successor under the gated owner";

#[cfg(test)]
pub(crate) fn supported(composition: Composition, event: Event, peer: bool) -> Result<(), String> {
    match composition {
        Composition::Cache { .. } if event == Event::Successor || peer => {
            Err(GATED_SUCCESSOR.to_owned())
        }
        Composition::Cache { .. } | Composition::Fixture => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exercise {
    pub(crate) base: Base,
    pub(crate) workload: PathBuf,
    pub(crate) seed: u64,
    pub(crate) keys: u64,
    pub(crate) event: Event,
    pub(crate) arm: Arm,
    pub(crate) peer: Option<(PathBuf, PathBuf)>,
    pub(crate) boundary: Option<PathBuf>,
}

impl Exercise {
    pub(crate) fn read(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let reader = Reader(var);
        let base = reader.base()?;
        Reader::socketed(&base.state)?;
        let (workload, seed) = (reader.path("WORKLOAD")?, reader.number("SEED")?);
        let once = |text: String| move |_: &str| Some(OsString::from(text.clone()));
        let keys = match reader.set("KEYS")? {
            Some(text) => Reader(&once(text)).number("KEYS")?,
            None => DEFAULT_KEYS,
        };
        let event = reader.set("EVENT")?;
        let rule = "replace, return, successor or cut, or unset";
        let event = Event::parse(event.as_deref())
            .ok_or_else(|| Reader::refused("EVENT", event.as_deref().unwrap_or(""), rule))?;
        let arm = reader.set("ARM")?;
        let arm = Arm::parse(arm.as_deref())
            .ok_or_else(|| Reader::refused("ARM", arm.as_deref().unwrap_or(""), Arm::WORDS))?;
        let successor = event == Event::Successor;
        let lone = |short: &str, record: &str| {
            let name = Reader::name(short);
            format!("{name} is not set: the event successor takes the peer's {record}")
        };
        let stray = |short: &str, path: &str, record: &str| {
            let rule = format!("the peer's {record} beside the event successor alone");
            Reader::refused(short, path, &rule)
        };
        let boundary = super::boundary::BOUNDARY;
        let boundary = match (successor, reader.set(boundary)?) {
            (true, Some(record)) => Some(Reader(&once(record)).path(boundary)?),
            (_, None) => None,
            (false, Some(_)) => return Err(Reader::name(boundary)),
        };
        let peer = match (
            successor,
            reader.set("PEER_OPEN")?,
            reader.set("PEER_LEDGER")?,
        ) {
            (true, Some(open), Some(ledger)) => Some((
                Reader(&once(open)).path("PEER_OPEN")?,
                Reader(&once(ledger)).path("PEER_LEDGER")?,
            )),
            (false, None, None) => None,
            (true, None, None) if boundary.is_some() => None,
            (true, None, _) => return Err(lone("PEER_OPEN", "open record")),
            (false, Some(open), _) => return Err(stray("PEER_OPEN", &open, "open record")),
            (true, Some(_), None) => return Err(lone("PEER_LEDGER", "ledger")),
            (false, None, Some(ledger)) => {
                return Err(stray("PEER_LEDGER", &ledger, "ledger"));
            }
        };
        Ok(Self {
            base,
            workload,
            seed,
            keys,
            event,
            arm,
            peer,
            boundary,
        })
    }

    pub(crate) fn header(&self) -> Header {
        Header::new(&self.base.run, self.base.cycle, self.seed, self.keys)
    }

    /// A successor's version-0 hit can come from the former's fill.
    #[cfg(test)]
    pub(crate) fn supported_under(&self, composition: Composition) -> Result<(), String> {
        supported(composition, self.event, self.peer.is_some())
    }

    pub(crate) fn snapshot(&self) -> Result<Vec<u8>, String> {
        #[cfg(test)]
        SNAPSHOTS.set(SNAPSHOTS.get() + 1);
        let unread = |error: std::io::Error| {
            let rule = format!(
                "a regular file of at most {WORKLOAD_BYTES} bytes: the read gave {:?}",
                error.kind()
            );
            Reader::refused("WORKLOAD", &self.workload.display().to_string(), &rule)
        };
        super::binding::read_bytes(&self.workload, WORKLOAD_BYTES, |_| true).map_err(unread)
    }

    #[cfg(test)]
    pub(crate) fn loaded(&self) -> Result<(Pattern, Shape), String> {
        self.shaped(&self.snapshot()?, None)
    }

    pub(crate) fn shaped(
        &self,
        bytes: &[u8],
        cpus: Option<Cpus>,
    ) -> Result<(Pattern, Shape), String> {
        (self.kinded(bytes, cpus)).map(|(_, pattern, shape)| (pattern, shape))
    }

    /// `kinded` returns the workload's kind word with the pattern and shape, all from one parse of `bytes`.
    pub(crate) fn kinded(
        &self,
        bytes: &[u8],
        cpus: Option<Cpus>,
    ) -> Result<(String, Pattern, Shape), String> {
        let workload = Workload::parse(bytes)
            .map_err(|error| format!("{}: {error}", Reader::name("WORKLOAD")))?;
        let classes = workload.classes();
        let pattern = Pattern::new(self.seed, self.keys, classes.clone(), workload.weights())
            .map_err(|error| format!("{}: {error}", Reader::name("KEYS")))?;
        let rule = format!("a count whose double is at most {}", u64::MAX);
        let doubled = self.keys.checked_mul(2);
        let shape = Shape {
            bytes: self.base.bytes,
            keys: doubled.ok_or_else(|| Reader::refused("KEYS", &self.keys.to_string(), &rule))?,
            classes,
            concurrency: 1,
            record: None,
            cpus,
        };
        let volume = workload.volume_bytes();
        let rule = format!("the workload's volume size, {volume} bytes");
        Reader::held("BYTES", self.base.bytes, &rule, self.base.bytes == volume)?;
        let prefix = shape.prefix();
        if prefix
            .as_ref()
            .is_ok_and(|&prefix| prefix >= self.base.bytes)
        {
            return Err(format!(
                "{}: the prefix fills the volume",
                Reader::name("KEYS")
            ));
        }
        prefix.map_err(|why| format!("{}: {why}", Reader::name("KEYS")))?;
        Ok((workload.kind, pattern, shape))
    }
}

/// `identity_serial` returns the identity record's serial only if the record matches `base`.
pub(crate) fn identity_serial(dir: &Path, base: &Base) -> Result<String, String> {
    let text = state::read(dir, super::record::IDENTITY)
        .map_err(|error| format!("the identity record: {:?}", error.kind()))?
        .ok_or("the state directory holds no identity record")?;
    let value: Value = serde_json::from_str(&text).map_err(|_| "the identity record")?;
    let serial = value["serial"].as_str().ok_or("the identity record")?;
    let recorded = value["namespace"].as_str().ok_or("the identity record")?;
    if super::record::identity(base, serial, recorded) != text {
        return Err("the state directory is of another run, cycle or size".to_owned());
    }
    Ok(serial.to_owned())
}

/// `serial_held` returns the identity record's serial only if the record matches `base` and a mappings record
/// in `dir`, if present, names the same NVMe serial. The mappings record is one the binding file's
/// `exercise_serial` admits, of whichever device kind `start` bound. With no mappings record, the serial is one
/// the binding file's `serial_admitted` accepts, the form `start` takes a device's serial in, or one of the
/// bytes A-Z a-z 0-9 - alone; that read holds the serial's form and names no live device.
pub(crate) fn serial_held(dir: &Path, base: &Base) -> Result<String, String> {
    let serial = identity_serial(dir, base)?;
    match super::binding::exercise_serial(dir)? {
        None if super::binding::serial_admitted(&serial) => Ok(serial),
        recorded => serial_named(serial, recorded),
    }
}

pub(crate) fn serial_named(serial: String, recorded: Option<String>) -> Result<String, String> {
    match recorded {
        None if !formed(&serial) => {
            return Err(
                "the identity record's serial is empty or holds a byte outside A-Z a-z 0-9 -"
                    .to_owned(),
            );
        }
        None => {}
        Some(recorded) if recorded == serial => {}
        Some(_) => return Err("the mappings record names another device".to_owned()),
    }
    Ok(serial)
}

fn formed(serial: &str) -> bool {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    !serial.is_empty() && serial.bytes().all(word)
}

pub(crate) fn record_name(kind: &str, ordinal: u64) -> String {
    format!("cell-{kind}.{ordinal}")
}

/// Kinds of records that the cell's owner of a start writes behind that start's tenure record, and that no
/// other command of the cell writes: the open record, accepted or refused; the ready record, behind an
/// accepted open; the took record, once the owner holds the device; the end record, behind the tenure's
/// return; the endings record, which a gated owner whose start's words arm it creates behind its open
/// record, at the first fill or invalidation it ends; the pending, fence, overwrite and readback records, which a
/// gated owner's recording disk writes when a command asks, behind an accepted open, and the late record, which that
/// disk writes with no ask of its own as the tenure hands its driver back ([`DISK`]); the
/// instant record, which a serving gated owner writes at its hold or at a command's ask; the loaded record, which
/// each gated owner writes ahead of its accepted open, with the checkpoint that its warm load was given; the successor
/// record, which an owner that takes a volume over or restarts behind that takeover writes ahead of its open record; the
/// returned record of an owner whose volume another host took over, behind its tenure's return; the gated record,
/// which a gated owner first writes ahead of its open record; the status record, a gated owner's record of its
/// last status, which a thread of that owner writes inside its tenure from the status that a turn takes ahead of
/// its look for an accepted open, and which the owner writes once more at its tenure's end, behind a refused open
/// too, so it shows an entered tenure and no more; and the hold record, which the fixture owner alone writes, at
/// the state of a fill that its start's words name, behind an accepted open. An entry at such a name counts by its
/// presence alone, whatever it holds, and its absence shows nothing. The cell's admission of an owner reads the
/// same seventeen beside the tenure record.
pub(crate) const OWNED: [&str; 17] = [
    "open",
    "ready",
    "took",
    "end",
    "endings",
    "pending",
    "fence",
    "overwrite",
    "readback",
    "late",
    "instant",
    "loaded",
    "successor",
    "returned",
    "gated",
    "status",
    "hold",
];

/// The kinds of the recording disk's records, five of [`OWNED`]. Only a tenure that was given a takeover's form
/// can leave one, and only behind its start's accepted open record: the disk writes each for an ask that it took,
/// or, the late record, at the driver's hand-back of a tenure in which it took one, and it takes an ask only where
/// that open record stands.
pub(crate) const DISK: [&str; 5] = ["pending", "fence", "overwrite", "readback", "late"];

/// `ordinals` counts every directory entry toward `SCAN_ENTRIES`, including staging entries and entries with
/// unrelated names.
pub(crate) const SCAN_ENTRIES: usize = 16_384;

pub(crate) const START_RESERVE: usize = 64;
/// `FILL_RESERVE` budgets 8 state-directory entries for `fill`: the ledger, the pattern record and that record's
/// staging name.
pub(crate) const FILL_RESERVE: usize = 8;
/// `CHECK_RESERVE` budgets 8 state-directory entries for `check`: the ledger, which `check` creates where none
/// stands, the record `cell-missed.<ordinal>`, the report `cell-check.<ordinal>` and that report's staging name.
pub(crate) const CHECK_RESERVE: usize = 8;
/// `OWNER_RESERVE` budgets 13 state-directory entries for an owner's tenure: eleven names (the tenure, took, open,
/// ready and end records, the custody mark, the owner socket, the owner file, its scope record, the release's
/// handoff directory and the `soak-store` directory that the authority's draw creates) and two staging names, one
/// for the tenure record and one for the publishes behind it.
pub(crate) const OWNER_RESERVE: usize = 13;
/// `OWNER_REMAINDER` budgets the entries of `OWNER_RESERVE` that an owner has yet to write behind its attach:
/// the reserve less the tenure record and its staging name.
pub(crate) const OWNER_REMAINDER: usize = OWNER_RESERVE - 2;

/// `reserved` returns `Ok(())` when the scan succeeds within `SCAN_ENTRIES.saturating_sub(reserve)` entries.
///
/// # Errors
///
/// For a `QuotaExceeded` entry error, `reserved` returns `the state directory: QuotaExceeded; {command} reserves
/// {reserve} of the scan's {SCAN_ENTRIES} entries`. For all other errors, `reserved` returns
/// `the state directory: {kind:?}`, where `kind` is `error.kind()`.
pub(crate) fn reserved(dir: &Path, command: &str, reserve: usize) -> Result<(), String> {
    let unread = |error: std::io::Error| format!("the state directory: {:?}", error.kind());
    let room = SCAN_ENTRIES.saturating_sub(reserve);
    for entry in budgeted(counted(std::fs::read_dir(dir).map_err(unread)?), room) {
        entry.map_err(|error| match error.kind() {
            std::io::ErrorKind::QuotaExceeded => format!(
                "the state directory: QuotaExceeded; {command} reserves {reserve} of the scan's {SCAN_ENTRIES} entries"
            ),
            _ => unread(error),
        })?;
    }
    Ok(())
}

/// `ordinals` lists the ordinals of the regular files named `cell-<kind>.<ordinal>` in `dir`. It skips each staging
/// name `cell-<kind>.<ordinal>.tmp`. For kind `open`, it skips each removal name `cell-open.<ordinal>.<pid>.aside`
/// whatever the entry's type.
/// A removal name holds a canonical ordinal and a canonical pid that fits `u32`. Skipped entries count toward
/// the budget.
///
/// # Errors
///
/// `ordinals` returns `InvalidData` for any other name under the prefix, and for an entry named
/// `cell-<kind>.<ordinal>` that is not a regular file.
/// An entry's own error ends it with that error. At entry `SCAN_ENTRIES + 1` the walk ends with `QuotaExceeded`,
/// whose text names the budget.
pub(crate) fn ordinals(dir: &Path, kind: &str) -> std::io::Result<Vec<u64>> {
    let entries = budgeted(counted(std::fs::read_dir(dir)?), SCAN_ENTRIES);
    numbered(entries, kind).collect()
}

/// The owner lock's file name in the state directory.
pub(crate) const OWNER_LOCK: &str = "bind.lock";

/// `counted` leaves the state directory's two lock files out of a scan's entries. A command creates each where
/// it is absent and removes neither, so a command at the budget stays within it behind its own lock files.
fn counted(entries: std::fs::ReadDir) -> impl Iterator<Item = std::io::Result<std::fs::DirEntry>> {
    let locks = [super::commands::LIFECYCLE, OWNER_LOCK];
    entries.filter(move |entry| {
        let lock = |entry: &std::fs::DirEntry| locks.iter().any(|lock| entry.file_name() == *lock);
        !entry.as_ref().is_ok_and(lock)
    })
}

/// `ordinals` and `last_start` pass `entries` through `budgeted`; `last_start_of_all` passes every entry of the
/// directory.
fn numbered<'k>(
    entries: impl Iterator<Item = std::io::Result<std::fs::DirEntry>> + 'k,
    kind: &'k str,
) -> impl Iterator<Item = std::io::Result<u64>> + 'k {
    entries.filter_map(move |entry| entry.and_then(|entry| ordinal_of(&entry, kind)).transpose())
}

fn ordinal_of(entry: &std::fs::DirEntry, kind: &str) -> std::io::Result<Option<u64>> {
    use std::os::unix::ffi::OsStrExt;
    let prefix = format!("cell-{kind}.");
    let invalid = |what: String| std::io::Error::new(std::io::ErrorKind::InvalidData, what);
    let name = entry.file_name();
    let Some(rest) = name.as_bytes().strip_prefix(prefix.as_bytes()) else {
        return Ok(None);
    };
    if rest.strip_suffix(b".tmp").and_then(canonical).is_some() {
        return Ok(None);
    }
    if matches!(kind, "open" | "ready" | "took") && taken_aside(rest) {
        return Ok(None);
    }
    let ordinal = canonical(rest)
        .ok_or_else(|| invalid(format!("a name under {prefix} holds no ordinal")))?;
    if !entry.file_type()?.is_file() {
        return Err(invalid(format!(
            "{} is no regular file",
            record_name(kind, ordinal)
        )));
    }
    Ok(Some(ordinal))
}

fn last_of(mut ordinals: impl Iterator<Item = std::io::Result<u64>>) -> std::io::Result<u64> {
    ordinals.try_fold(0, |last, ordinal| Ok(last.max(ordinal?)))
}

/// `rest` is the filename suffix after the record prefix. A removal name's pid must fit `u32`, the return type of
/// `std::process::id`.
fn taken_aside(rest: &[u8]) -> bool {
    let Some(taken) = rest.strip_suffix(b".aside") else {
        return false;
    };
    let mut numbers = taken.rsplitn(2, |byte| *byte == b'.');
    let (pid, ordinal) = (numbers.next(), numbers.next());
    let pid = pid
        .and_then(canonical)
        .and_then(|pid| u32::try_from(pid).ok());
    ordinal.and_then(canonical).is_some() && pid.is_some()
}

/// `budgeted` forwards errors unchanged and counts only successful entries toward `budget`. In place of the
/// first successful entry past `budget`, `budgeted` yields one `QuotaExceeded` error and stops polling `entries`.
pub(crate) fn budgeted<T>(
    mut entries: impl Iterator<Item = std::io::Result<T>>,
    budget: usize,
) -> impl Iterator<Item = std::io::Result<T>> {
    let (mut visited, mut over) = (0_usize, false);
    std::iter::from_fn(move || {
        if over {
            return None;
        }
        let entry = entries.next()?;
        if entry.is_ok() {
            visited += 1;
        }
        if visited > budget {
            over = true;
            return Some(Err(std::io::Error::new(
                std::io::ErrorKind::QuotaExceeded,
                format!("the state directory holds more than {budget} entries"),
            )));
        }
        Some(entry)
    })
}

fn canonical(digits: &[u8]) -> Option<u64> {
    let plain = digits
        .first()
        .is_some_and(|first| (b'1'..=b'9').contains(first))
        && digits.iter().all(u8::is_ascii_digit);
    plain
        .then(|| std::str::from_utf8(digits).ok()?.parse().ok())
        .flatten()
}

pub(crate) fn last_start(dir: &Path) -> std::io::Result<u64> {
    let entries = budgeted(counted(std::fs::read_dir(dir)?), SCAN_ENTRIES);
    last_of(numbered(entries, "start"))
}

pub(crate) fn last_start_of_all(dir: &Path) -> std::io::Result<u64> {
    last_of(numbered(std::fs::read_dir(dir)?, "start"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Started {
    pub(crate) boot_id: String,
    pub(crate) monotonic_us: u64,
    pub(crate) host_time: bool,
}

pub(crate) fn start_record(
    base: &Base,
    ordinal: u64,
    boot_id: &str,
    (monotonic_us, boottime_us, wall_us): (u64, Option<u64>, Option<u64>),
    host_time: bool,
) -> String {
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "boot_id": boot_id,
        "monotonic_us": monotonic_us,
        "host_time": host_time,
        "boottime_us": boottime_us,
        "wall_us": wall_us,
    });
    format!("{value}\n")
}

thread_local! {
    /// [`open_record`] takes `authority` and `coverage` from the calling thread's composition, which starts at `Fixture`.
    static COMPOSED: std::cell::Cell<Composition> = const { std::cell::Cell::new(Composition::Fixture) };
    static SEGMENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[must_use = "the earlier setting is restored when this guard drops"]
#[cfg(test)]
pub(crate) struct Clocked(bool, std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Drop for Clocked {
    fn drop(&mut self) {
        SEGMENT.set(self.0);
    }
}

#[cfg(test)]
pub(crate) fn clocking(segment: bool) -> Clocked {
    Clocked(SEGMENT.replace(segment), std::marker::PhantomData)
}

/// `Composed` restores the earlier composition of its thread at its drop, on return and on unwind.
#[must_use = "the earlier composition is restored when this guard drops"]
#[cfg(test)]
pub(crate) struct Composed(Composition, std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Drop for Composed {
    fn drop(&mut self) {
        COMPOSED.set(self.0);
    }
}

#[cfg(test)]
pub(crate) fn composing(composition: Composition) -> Composed {
    Composed(COMPOSED.replace(composition), std::marker::PhantomData)
}

pub(crate) fn open_record(base: &Base, ordinal: u64, record: &OpenRecord) -> String {
    open_row(base, ordinal, record.json())
}

pub(crate) fn open_row(base: &Base, ordinal: u64, mut value: serde_json::Value) -> String {
    let (authority, coverage) = COMPOSED.get().words();
    value["authority"] = authority.into();
    value["coverage"] = coverage.into();
    value["form"] = FORM.into();
    value["run"] = base.run.clone().into();
    value["cycle"] = base.cycle.into();
    value["ordinal"] = ordinal.into();
    if let Some(launch) = &base.launch {
        value["launch"] = launch.id.clone().into();
    }
    if SEGMENT.get()
        && let Some((clock, load)) = Clock::Segment(Said::Unread, None).members()
    {
        (value["clock"], value["load"]) = (clock, load);
    }
    format!("{value}\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    Clean,
    Failed,
}

pub(crate) fn end_record(base: &Base, ordinal: u64, ended: Ended) -> String {
    format!("{}\n", end_value(base, ordinal, ended))
}

pub(crate) fn pending_end_record(base: &Base, ordinal: u64) -> String {
    pending(end_value(base, ordinal, Ended::Clean))
}

/// The longest `cause` an end record states, in bytes.
pub(crate) const CAUSE_LIMIT: usize = 256;

/// `caused_end_record` is the failed end line with one more member, `cause`: the words the gated owner states of a tenure that ended by another road than a stop request. Where `base` holds the owner's launch the line states its identifier as `launch`, as the open record does. It is `None` for an empty cause and for one longer than `CAUSE_LIMIT`.
pub(crate) fn caused_end_record(base: &Base, ordinal: u64, cause: &str) -> Option<String> {
    let launch = base.launch.as_ref().map(|launch| launch.id.as_str());
    caused_end_line(base, ordinal, (cause, launch))
}

fn caused_end_line(
    base: &Base,
    ordinal: u64,
    (cause, launch): (&str, Option<&str>),
) -> Option<String> {
    let mut value = end_value(base, ordinal, Ended::Failed);
    value["cause"] = cause.into();
    if let Some(launch) = launch {
        value["launch"] = launch.into();
    }
    (!cause.is_empty() && cause.len() <= CAUSE_LIMIT).then(|| format!("{value}\n"))
}

pub(crate) fn pending(mut value: Value) -> String {
    value["pending"] = true.into();
    format!("{value}\n")
}

fn end_value(base: &Base, ordinal: u64, ended: Ended) -> Value {
    let status = match ended {
        Ended::Clean => 0,
        Ended::Failed => 1,
    };
    json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "status": status,
    })
}

pub(crate) fn tenure_record(base: &Base, ordinal: u64) -> String {
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
    });
    format!("{value}\n")
}

pub(crate) fn held(
    dir: &Path,
    kind: &str,
    ordinal: u64,
    base: &Base,
) -> Result<Option<Value>, String> {
    let name = record_name(kind, ordinal);
    let Some(text) =
        state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?
    else {
        return Ok(None);
    };
    let value: Value = (text.strip_suffix('\n'))
        .and_then(|line| serde_json::from_str(line).ok())
        .filter(|value: &Value| format!("{value}\n") == text)
        .ok_or(format!("{name} is no record"))?;
    let form = value["form"].as_u64();
    let formed = match kind {
        "gated" => GATED_MEMBERS.iter().any(|&(of, _)| form == Some(of)),
        _ => form == Some(FORM),
    };
    let own = formed
        && value["ordinal"].as_u64() == Some(ordinal)
        && value["run"].as_str() == Some(&base.run)
        && value["cycle"].as_u64() == Some(base.cycle);
    own.then_some(Some(value))
        .ok_or(format!("{name} is of another form, run, cycle or ordinal"))
}

fn one_of<T: Copy>(dir: &Path, name: &str, lines: &[(String, T)]) -> Result<Option<T>, String> {
    let read = state::read(dir, name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let Some(text) = read else {
        return Ok(None);
    };
    (lines.iter().find(|(line, _)| *line == text))
        .map(|&(_, value)| Some(value))
        .ok_or(format!(
            "{name} is no record of this run, cycle and ordinal"
        ))
}

/// What an end record states of its tenure's end: the status, whether it claims a clean stop, the cause, and the launch of a line that states one.
type EndStated = (i64, bool, Option<String>, Option<String>);

/// `end_stated` reads `text` as an end record of `base` and `ordinal`. It takes the three lines `end_record` and `pending_end_record` write, which state no cause, and the line `caused_end_record` writes under any launch or under none, byte for byte. The pending clean text reads as status 1.
fn end_stated(text: &str, base: &Base, ordinal: u64) -> Option<EndStated> {
    let plain = [
        (end_record(base, ordinal, Ended::Clean), (0, true)),
        (end_record(base, ordinal, Ended::Failed), (1, false)),
        (pending_end_record(base, ordinal), (1, true)),
    ];
    if let Some((_, (status, claimed))) = plain.iter().find(|(line, _)| line == text) {
        return Some((*status, *claimed, None, None));
    }
    let value: Value = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
    let cause = value.get("cause")?.as_str()?;
    let launch = value.get("launch").and_then(Value::as_str);
    let launch = launch.filter(|id| Launch::formed(id));
    let caused = caused_end_line(base, ordinal, (cause, launch))?;
    (caused == text).then(|| (1, false, Some(cause.to_owned()), launch.map(str::to_owned)))
}

/// `end_status` accepts only the lines `end_stated` takes for `base` and `ordinal`, so an end record of another run, cycle or ordinal is an error.
pub(crate) fn end_status(dir: &Path, ordinal: u64, base: &Base) -> Result<Option<i64>, String> {
    Ok(ending(dir, ordinal, base)?.map(|(status, _)| status))
}

/// The boolean indicates whether the record claims a clean stop. A pending end record claims a clean stop but yields status 1. An end record that states a cause reads as the failed line does.
pub(crate) fn ending(dir: &Path, ordinal: u64, base: &Base) -> Result<Option<(i64, bool)>, String> {
    let name = record_name("end", ordinal);
    let read = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let Some(text) = read else {
        return Ok(None);
    };
    let stated = end_stated(&text, base, ordinal).map(|(status, claimed, ..)| (status, claimed));
    stated.map(Some).ok_or(format!(
        "{name} is no record of this run, cycle and ordinal"
    ))
}

/// The cause that an end record states, the launch that it states, and its modification time.
#[cfg(test)]
pub(crate) type EndRead = (Option<String>, Option<String>, std::time::SystemTime);

/// `ended` is the cause and the launch the end record of start `ordinal` states and the record's modification time, all read through one descriptor of the entry. It is `None` where no entry stands at the name and where the entry is no end record of `base` and `ordinal`.
#[cfg(test)]
pub(crate) fn ended(dir: &Path, ordinal: u64, base: &Base) -> Result<Option<EndRead>, String> {
    let name = record_name("end", ordinal);
    let unread = |error: std::io::Error| format!("{name}: {:?}", error.kind());
    let limit = state::TEXT_LIMIT;
    let Some((file, bytes)) = state::opened(dir, &name, limit).map_err(unread)? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes).ok();
    let stated =
        (text.filter(|text| text.len() <= limit)).and_then(|text| end_stated(&text, base, ordinal));
    let Some((_, _, cause, launch)) = stated else {
        return Ok(None);
    };
    let at = file.metadata().and_then(|entry| entry.modified());
    Ok(Some((cause, launch, at.map_err(unread)?)))
}

/// `opened_launch` is the launch that the open record of the start `ordinal` states, or `None` where that record states none or does not stand.
///
/// # Errors
///
/// As [`opening`], of a record of any launch.
#[cfg(test)]
pub(crate) fn opened_launch(
    dir: &Path,
    ordinal: u64,
    base: &Base,
) -> Result<Option<String>, String> {
    let open = held(dir, "open", ordinal, base)?;
    let launch = open.and_then(|open| Some(open.get("launch")?.as_str()?.to_owned()));
    Ok(launch)
}

pub(crate) fn opening(
    dir: &Path,
    ordinal: u64,
    base: &Base,
) -> Result<Option<(Opening, String)>, String> {
    let Some(value) = held(dir, "open", ordinal, base)? else {
        return Ok(None);
    };
    if let Some(launch) = &base.launch
        && value.get("launch").and_then(Value::as_str) != Some(&launch.id)
    {
        let name = record_name("open", ordinal);
        return Err(format!("{name} is no open record of this launch"));
    }
    let line = format!("{value}\n");
    let opening = Opening::parse(&line)
        .ok_or_else(|| format!("{}'s fields do not parse", record_name("open", ordinal)))?;
    Ok(Some((opening, line)))
}

/// Each pair is a form of a gated start's record and its count of members. Form 2 holds thirteen: `form`, `run`,
/// `cycle`, `ordinal`, `owner`, `why`, `checkpoint_named`, `seeded`, `played`, `first_publish`, `seed`, `keys` and
/// `queue`. Form 1 holds the first twelve. Form 3 holds fifteen: the thirteen of form 2 with `ceiling_ns` and
/// `recovery`.
const GATED_MEMBERS: [(u64, usize); 3] = [(1, 12), (2, 13), (3, 15)];

/// A start record's `queue` object holds exactly these keys, each with a `u64` value.
const QUEUE_MEMBERS: [&str; 4] = ["pairs_requested", "pairs", "entries", "commands"];

/// A start record's `recovery` object holds exactly these keys, each with a `u64` value.
const RECOVERY_MEMBERS: [&str; 3] = ["installed", "omitted", "replayed"];

/// `Gated` is what a whole gated start's record states: the owner it names, whether the store named a checkpoint
/// as the start began, whether the record names the turn of a committed first Publish, and the seed and key
/// count of the pattern its owner sized and serves.
struct Gated {
    owner: &'static str,
    named: bool,
    published: bool,
    pattern: (u64, u64),
}

/// `gated` reads the gated start's record `cell-gated.<ordinal>` whole. It returns `None` where no entry stands
/// at that name.
///
/// # Errors
///
/// `gated` returns `held`'s error for the record. It returns an error for a record that holds another count of
/// members than `GATED_MEMBERS`; whose `owner` is no string; whose `why` is no nonempty string; whose
/// `checkpoint_named` is no boolean; whose `seeded` or `played` is no array of strings; whose `seed`, `keys` or, in
/// form 3, `ceiling_ns` is no `u64`; or whose `first_publish` is neither null nor an object of two members, `cause`
/// with the string `time-ceiling` or `cold-open` and `turn_us` with null or a `u64`. It returns an error for such a
/// record whose `owner` is another word than the cache's own.
///
/// In forms 2 and 3, `queue` must be null or an object with exactly the keys in `QUEUE_MEMBERS` and a `u64` value
/// for each key. Only forms 2 and 3 define `queue`. Only form 3 defines `ceiling_ns`, a `u64`, and `recovery`, null
/// or an object with exactly the keys in `RECOVERY_MEMBERS` and a `u64` value for each key.
fn gated(dir: &Path, ordinal: u64, base: &Base) -> Result<Option<Gated>, String> {
    let name = record_name("gated", ordinal);
    let Some(value) = held(dir, "gated", ordinal, base)? else {
        return Ok(None);
    };
    let strings = |member: &str| {
        (value[member].as_array()).is_some_and(|items| items.iter().all(Value::is_string))
    };
    let published = match value.get("first_publish") {
        Some(Value::Null) => Some(false),
        Some(Value::Object(first))
            if first.len() == 2
                && matches!(
                    first.get("cause").and_then(Value::as_str),
                    Some("time-ceiling" | "cold-open")
                ) =>
        {
            match first.get("turn_us") {
                Some(Value::Null) => Some(false),
                Some(turn) if turn.is_u64() => Some(true),
                _ => None,
            }
        }
        _ => None,
    };
    let counts = |member: &str, keys: &[&str]| match value.get(member) {
        Some(Value::Null) => true,
        Some(Value::Object(stated)) => {
            let counted = |key: &&str| stated.get(*key).is_some_and(Value::is_u64);
            stated.len() == keys.len() && keys.iter().all(counted)
        }
        _ => false,
    };
    let form = value["form"].as_u64();
    let queue = match value.get("queue") {
        None => form == Some(1),
        Some(Value::Null) => matches!(form, Some(2 | 3)),
        Some(Value::Object(queue)) => {
            let stated = |member: &&str| queue.get(*member).is_some_and(Value::is_u64);
            matches!(form, Some(2 | 3))
                && queue.len() == QUEUE_MEMBERS.len()
                && QUEUE_MEMBERS.iter().all(stated)
        }
        _ => false,
    };
    let ceiling = match value.get("ceiling_ns") {
        None => matches!(form, Some(1 | 2)),
        Some(ceiling) => form == Some(3) && ceiling.is_u64(),
    };
    let recovery = match value.get("recovery") {
        None => matches!(form, Some(1 | 2)),
        Some(_) => form == Some(3) && counts("recovery", &RECOVERY_MEMBERS),
    };
    let members = value.as_object().map_or(0, serde_json::Map::len);
    let whole = GATED_MEMBERS
        .iter()
        .any(|&(of, count)| form == Some(of) && members == count)
        && queue
        && ceiling
        && recovery
        && value["why"].as_str().is_some_and(|why| !why.is_empty())
        && strings("seeded")
        && strings("played");
    let stated = (
        value["owner"].as_str(),
        value["checkpoint_named"].as_bool(),
        published.filter(|_| whole),
        value["seed"].as_u64().zip(value["keys"].as_u64()),
    );
    let (Some(owner), Some(named), Some(published), Some(pattern)) = stated else {
        return Err(format!(
            "{name} lacks a member of its form or holds one outside it"
        ));
    };
    let own = Composition::Cache { named: None }.words().0;
    if owner != own {
        return Err(format!("{name} names another owner than {own}"));
    }
    Ok(Some(Gated {
        owner: own,
        named,
        published,
        pattern,
    }))
}

pub(crate) fn clock_marked(dir: &Path) -> Result<bool, String> {
    match state::read(dir, CLOCK_MARK) {
        Ok(None) => Ok(false),
        Ok(Some(text)) if text == Clock::mark() => Ok(true),
        Ok(Some(_)) => Err(format!("{CLOCK_MARK} holds another line than the mark's")),
        Err(error) => Err(format!("{CLOCK_MARK}: {:?}", error.kind())),
    }
}

/// For `Composition::Cache`, `composed` sets `named` from `checkpoint_named` in the gated start's record of
/// `ordinal`, which states the command's `pattern`, its seed and key count. An opening of `Composition::Fixture`
/// returns unchanged, with no record read.
///
/// # Errors
///
/// For `Composition::Cache`, `composed` propagates errors from [`clock_marked`]. It returns an error when the
/// open record names the shipped clock provider and no clock mark stands, and when the record names no provider
/// and the mark stands. It returns `gated`'s error for the record, and an error for a record that
/// states another seed or key count than `pattern`. Beside a warm or cold open it returns an error where no
/// record stands and where the record names no turn of a committed first Publish. A refused open with no record
/// returns unchanged.
pub(crate) fn composed(
    dir: &Path,
    ordinal: u64,
    mut opening: Opening,
    base: &Base,
    pattern: (u64, u64),
) -> Result<Opening, String> {
    let Composition::Cache { .. } = opening.composition else {
        return Ok(opening);
    };
    let name = record_name("gated", ordinal);
    let segment = matches!(opening.clock, Clock::Segment(..));
    if clock_marked(dir)? != segment {
        let (said, stands) = match segment {
            true => ("names the shipped clock provider", "no clock mark stands"),
            false => ("names no clock provider", "the clock mark stands"),
        };
        let open = record_name("open", ordinal);
        return Err(format!(
            "{open} {said} and {stands} in the state directory: the record is of another clock than the \
             directory's volume was written under"
        ));
    }
    let refused = opening.open == Opened::Refused;
    let gated = match gated(dir, ordinal, base)? {
        Some(gated) => gated,
        None if refused => return Ok(opening),
        None => return Err(format!("{name} stands nowhere")),
    };
    if gated.pattern != pattern {
        let (seed, keys) = gated.pattern;
        return Err(format!(
            "{name} states seed {seed} and {keys} keys, another pattern than the command's"
        ));
    }
    if !gated.published && !refused {
        return Err(format!(
            "{name} names no committed first Publish beside a warm or cold open"
        ));
    }
    opening.composition = Composition::Cache {
        named: Some(gated.named),
    };
    Ok(opening)
}

/// `unopened` is the refusal of a last start that left no open record. Where the gated start's record of
/// `ordinal` stands whole, the refusal names the owner that record names. Where that record is refused, the
/// refusal carries the record's own refusal and names no owner.
pub(crate) fn unopened(dir: &Path, ordinal: u64, base: &Base) -> String {
    let why = "the last start left no open record";
    match gated(dir, ordinal, base) {
        Ok(Some(Gated { owner, .. })) => format!(
            "{why}; {} names the owner {owner}",
            record_name("gated", ordinal)
        ),
        Ok(None) => why.to_owned(),
        Err(unread) => format!("{why}; {unread}"),
    }
}

/// `accepted_opens` lists every accepted open of the cycle up to start `last`, the judged start's among them:
/// each start whose open record reads warm or cold and names a session, with that session, by rising ordinal.
///
/// # Errors
///
/// `accepted_opens` returns the failure of the listing, the refusal of an open record it reads, and an error
/// for an open record that the listing named and that is absent at its read.
pub(crate) fn accepted_opens(
    dir: &Path,
    base: &Base,
    last: u64,
) -> Result<Vec<(u64, u64)>, String> {
    let opens = opens(dir, base, last)?.into_iter();
    Ok(opens
        .filter_map(|(ordinal, session)| Some((ordinal, session?)))
        .collect())
}

/// `opens` lists every open record of the cycle up to start `last`, by rising ordinal: each with the session of an
/// open that [`accepted_opens`] takes as accepted, and with none for every other. Its errors are that function's.
fn opens(dir: &Path, base: &Base, last: u64) -> Result<Vec<(u64, Option<u64>)>, String> {
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let unlisted = |error: std::io::Error| format!("the open records: {:?}", error.kind());
    let mut listed = ordinals(dir, "open").map_err(unlisted)?;
    listed.retain(|ordinal| *ordinal <= last);
    listed.sort_unstable();
    listed.dedup();
    let mut opens = Vec::new();
    for ordinal in listed {
        let Some((open, _)) = opening(dir, ordinal, &any_launch)? else {
            return Err(format!(
                "{} left its name behind the listing of the open records",
                record_name("open", ordinal)
            ));
        };
        let accepted = matches!(open.open, Opened::Warm | Opened::Cold);
        opens.push((ordinal, open.session.filter(|_| accepted)));
    }
    Ok(opens)
}

/// `unopened_tenure` names the first tenure of the cycle up to start `last` that no open record names, where one
/// shows: an entry of one of `records`, each a kind that an owner or a command beside it writes behind the open with
/// the test whether its entry at an ordinal shows a service, at an ordinal that holds no open record, or a row of
/// `ledger` under a session that no accepted open names ([`unbound`]). No rule on an interrupted start finds such a start, since each of them begins at its open record.
/// A start that died ahead of its open left neither, and a refused open holds its record.
///
/// # Errors
///
/// The errors of [`accepted_opens`], and the failure of the listing of a kind.
pub(crate) fn unopened_tenure(
    dir: &Path,
    (base, last): (&Base, u64),
    records: &[(&str, &dyn Fn(u64) -> bool)],
    ledger: Option<&Ledger>,
) -> Result<Option<String>, String> {
    let opens = opens(dir, base, last)?;
    for (kind, serves) in records {
        let unlisted = |error: std::io::Error| format!("the {kind} records: {:?}", error.kind());
        let found = ordinals(dir, kind).map_err(unlisted)?;
        let lost = |start: &u64| *start <= last && opens.iter().all(|(open, _)| open != start);
        let found = found.into_iter().filter(lost);
        if let Some(start) = found.filter(|&start| serves(start)).min() {
            let (stands, gone) = (record_name(kind, start), record_name("open", start));
            return Ok(Some(format!(
                "{stands} stands and {gone} is missing: the owner of start {start} served, and no rule of this \
                 check reads what it owes"
            )));
        }
    }
    let accepted = opens
        .into_iter()
        .filter_map(|(ordinal, session)| Some((ordinal, session?)));
    let accepted: Vec<(u64, u64)> = accepted.collect();
    let row = ledger.and_then(|ledger| unbound(ledger, &accepted));
    Ok(row.map(|why| format!("{why}: the record cell-open of that session's start is missing")))
}

/// `unbound` names the first ledger row that stands under a session that no start of `opens` names, where one
/// stands: `opens` lists the accepted opens of the cycle, as [`accepted_opens`] reads them. The sender of a row
/// labels it with the session it connected under, which an accepted open names, so such a row is no row of a
/// command of the cycle, and no rule places it against a start's record.
pub(crate) fn unbound(ledger: &Ledger, opens: &[(u64, u64)]) -> Option<String> {
    let named = |line: &&Line| !opens.iter().any(|&(_, session)| session == line.session);
    let line = ledger.lines.iter().find(named)?;
    Some(format!(
        "the ledger holds a row under session {}, which no accepted open of the cycle names",
        line.session
    ))
}

pub(crate) fn started(dir: &Path, ordinal: u64, base: &Base) -> Result<Started, String> {
    let value = held(dir, "start", ordinal, base)?.ok_or("no start record stands")?;
    let reading = |key: &str| value.get(key).is_some_and(|v| v.is_null() || v.is_u64());
    if !reading("boottime_us") || !reading("wall_us") {
        return Err("the start record's clocks".to_owned());
    }
    Ok(Started {
        boot_id: (value["boot_id"].as_str())
            .ok_or("the start record's boot id")?
            .to_owned(),
        monotonic_us: (value["monotonic_us"].as_u64()).ok_or("the start record's clock")?,
        host_time: match value.get("host_time") {
            None => false,
            Some(stated) => stated
                .as_bool()
                .ok_or("the start record's time namespace")?,
        },
    })
}

/// A span subtracts readings only when `boot` matches the start record's boot id and both `host_time` flags are `true`, placing both readings in the same boot and the host's time namespace.
pub(crate) fn start_reading(started: &Started, boot: Option<&str>, host_time: bool) -> Option<u64> {
    let shared = host_time && started.host_time && boot == Some(started.boot_id.as_str());
    shared.then_some(started.monotonic_us)
}

/// `in_host_time` reports whether this process reads the host's clocks. Each time namespace offsets
/// `CLOCK_MONOTONIC` by its own amount under one boot id, and the kernel gives the initial time namespace's
/// `ns/time` file under `proc` the fixed inode `PROC_TIME_INIT_INO`. A kernel with no time namespaces lists `uts`
/// and no `time` entry in `self/ns`, and every process there reads the host's clocks.
///
/// # Errors
///
/// `in_host_time` returns the I/O error of a `time` entry or a `uts` entry it cannot read. A `time` entry that names no file is `InvalidData`, and a `self/ns` with no `time` entry and no `uts` entry is `NotFound`.
pub(crate) fn in_host_time(proc: &Path) -> std::io::Result<bool> {
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt;
    const PROC_TIME_INIT_INO: u64 = 0xEFFF_FFFA;
    let ns = proc.join("self/ns");
    let time = ns.join("time");
    match std::fs::metadata(&time) {
        Ok(meta) => return Ok(meta.ino() == PROC_TIME_INIT_INO),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    match std::fs::symlink_metadata(&time) {
        Ok(_) => return Err(ErrorKind::InvalidData.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    std::fs::symlink_metadata(ns.join("uts")).map(|_| true)
}

/// `clean` reads whether the tenure before `ordinal` ended in a clean stop: the judged open's owner-file note, or
/// the end record of the latest earlier start whose open was not refused. A start with neither an open record nor a
/// tenure record lets the search continue; a start with a tenure record and no open record ends the search with
/// `false`.
///
/// # Errors
///
/// `clean` returns an error if a visited start has no start record of its ordinal, if an entry stands at the name
/// of a visited start's open, ready, took, end, endings, pending, fence, overwrite, readback, late, instant, loaded,
/// successor, returned or gated record, of a gated owner's record of its last status or of the fixture owner's hold record
/// while its tenure record does not, or if a visited end record reads status 0 while the open record of its
/// ordinal is refused or missing.
pub(crate) fn clean(dir: &Path, ordinal: u64, open: &Opening, base: &Base) -> Result<bool, String> {
    if open.owner_file {
        return Ok(true);
    }
    Ok(preceding(dir, ordinal, base)?.is_some_and(|(_, ended)| ended == Some(0)))
}

/// `preceding` returns the tenure before `ordinal` with the status of its end record: the latest earlier start
/// whose open record reads warm or cold. The search passes a start with a refused open and a start with neither
/// an open record nor a tenure record, and ends with `None` at a start with a tenure record alone. It visits each
/// earlier start that a start record, a tenure record or a record that only an owner writes behind its tenure
/// record names: the open, ready, took and end records, a gated owner's endings, instant, loaded, successor, returned and
/// gated records and its record of its last status, the pending, fence, overwrite, readback and late records of its
/// recording disk, and the fixture owner's hold record. Such a record with no tenure record of its start is what
/// stands of a tenure whose own record is gone, so the search refuses it and passes no start it names, also where
/// that record leaves its name behind the listing.
///
/// # Errors
///
/// As [`clean`].
pub(crate) fn preceding(
    dir: &Path,
    ordinal: u64,
    base: &Base,
) -> Result<Option<(u64, Option<i64>)>, String> {
    preceding_in(dir, &named_below(dir, ordinal)?, base)
}

/// The starts that a directory's records name, each with the first kind of an owner's record that the listing found
/// for it, or none where its start record alone names it.
type Named = std::collections::BTreeMap<u64, Option<&'static str>>;

pub(super) fn named_below(dir: &Path, ordinal: u64) -> Result<Named, String> {
    let mut named = Named::new();
    for kind in ["start"].into_iter().chain(OWNED).chain(["tenure"]) {
        let listed = ordinals(dir, kind);
        let listed = listed.map_err(|error| format!("the {kind} records: {:?}", error.kind()))?;
        for start in listed.into_iter().filter(|&start| start < ordinal) {
            let owned = named.entry(start).or_default();
            *owned = owned.or((kind != "start").then_some(kind));
        }
    }
    Ok(named)
}

/// `preceding_in` is [`preceding`]'s search through the starts `named`.
pub(super) fn preceding_in(
    dir: &Path,
    named: &Named,
    base: &Base,
) -> Result<Option<(u64, Option<i64>)>, String> {
    for (&before, &owned) in named.iter().rev() {
        started(dir, before, base)?;
        let tenured = entered(dir, before, base)?;
        if let (false, Some(kind)) = (tenured, owned) {
            let name = record_name(kind, before);
            return Err(match kind {
                "tenure" => format!("{name} was listed and its read found no record"),
                _ => format!("{name} stands with no tenure record of its start"),
            });
        }
        let (ended, claimed) = ending(dir, before, base)?
            .map_or((None, false), |(status, claimed)| (Some(status), claimed));
        let entered = match opening(dir, before, base)? {
            Some((open, _)) if open.open == Opened::Refused => false,
            Some(_) => return Ok(Some((before, ended))),
            None => tenured,
        };
        if claimed {
            let name = record_name("end", before);
            return Err(format!(
                "{name} reads a clean stop of a start with no accepted open"
            ));
        }
        if entered {
            return Ok(None);
        }
    }
    Ok(None)
}

pub(crate) fn entered(dir: &Path, ordinal: u64, base: &Base) -> Result<bool, String> {
    let name = record_name("tenure", ordinal);
    Ok(one_of(dir, &name, &[(tenure_record(base, ordinal), ())])?.is_some())
}

/// The drain budget is one quarter of the command limit.
pub(crate) const DRAIN_US_PER_LIMIT_S: u64 = 250_000;

/// The checkpoint budget spans three eighths of the command limit and starts at the same clock reading as the drain budget.
pub(crate) const CHECKPOINT_US_PER_LIMIT_S: u64 = 375_000;

/// A close gets one eighth of the command limit to accommodate the rig's wall-clock patience.
pub(crate) const CLOSE_US_PER_LIMIT_S: u64 = 125_000;

pub(crate) fn stoppable<'a, R: Rig<'a>>(limit_s: u64) -> Result<(), String> {
    let patience = R::PATIENCE;
    let rule = format!("an eighth of the limit holds twice the rig's patience, {patience:?}");
    Reader::held("LIMIT_S", limit_s, &rule, closes(limit_s, patience))
}

pub(super) fn closes(limit_s: u64, patience: Patience) -> bool {
    let close_ns = u128::from(limit_s) * u128::from(CLOSE_US_PER_LIMIT_S) * 1_000;
    match patience {
        Patience::Wall(patience) => close_ns >= 2 * patience.as_nanos(),
        Patience::Polls(_) => true,
    }
}

/// When `requested()` returns true, `serve` stops accepting requests and uses the next `clock` reading as the origin for both deadlines. If operations remain in flight when the drain deadline passes or cannot be verified, `serve` returns the drain cut behind `stop`'s outcome. `serve` reads `clock` before each look at the operations in flight, so a turn that settles the last operation at or past the drain deadline returns the drain cut as well. An empty drain behind a reading inside the deadline enters `clean_stop`, which admits each checkpoint step only when `clock` reads strictly below the checkpoint deadline; a step admitted ahead of that deadline may complete behind it. A turn whose poll latches `rig.read_failure()` settles no operation and ends the listening and the drain; `serve` then cuts the tenure with that failure ahead of every other exit.
pub(crate) fn serve<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    (shape, seed): (&Shape, u64),
    (run, cycle): (&str, u64),
    mut tenure: Tenure<'_, 'a, R::Disk>,
    mut requested: impl FnMut() -> bool,
    (mut clock, mut timed, limit_s): (impl FnMut() -> Option<u64>, impl FnMut() -> bool, u64),
) -> Result<OwnerFile, Cut> {
    if dir != tenure.marks().dir() {
        let cut = Cut::new("the socket's directory is not the tenure's");
        return Err(cut.behind(stop(rig, tenure)));
    }
    let desk = Desk::new(run, cycle, tenure.volume().session());
    let mut server = match Server::bind(dir, desk) {
        Ok(server) => server,
        Err(error) => {
            let cut = Cut::new(format!("socket {:?}", error.kind()));
            return Err(cut.behind(stop(rig, tenure)));
        }
    };
    let served = match Local::new(rig, &mut tenure, seed, &shape.classes) {
        None => {
            drop(server);
            return Err(Cut::new("reader").behind(stop(rig, tenure)));
        }
        Some(mut ops) => {
            ops.keep_hits = true;
            let mut ended = Vec::with_capacity(1);
            let mut turn = |ops: &mut Local<'_, '_, 'a, R>,
                            server: &mut Server,
                            clock: &mut dyn FnMut() -> Option<u64>| {
                ops.poll();
                if ops.failed().is_some() {
                    return false;
                }
                let at_us = clock();
                ops.settle(&mut ended);
                for (_, outcome) in ended.drain(..) {
                    let verified = ops.verified.take();
                    let stamp = (at_us.filter(|_| verified.is_some())).map(|at_us| Stamp {
                        at_us,
                        host_time: timed(),
                    });
                    server.ended(outcome, verified, stamp);
                }
                true
            };
            let mut listening = Ok(());
            let mut latched = false;
            while listening.is_ok() && !requested() && ops.failed().is_none() {
                latched = !turn(&mut ops, &mut server, &mut clock);
                if latched {
                    break;
                }
                listening = server.turn(&mut ops);
            }
            ops.keep_hits = false;
            let seen = clock();
            let end = |us_per_limit_s: u64| {
                let window = limit_s.checked_mul(us_per_limit_s);
                (window.zip(seen)).and_then(|(window, seen)| seen.checked_add(window))
            };
            let deadline = end(DRAIN_US_PER_LIMIT_S);
            let drained = loop {
                if listening.is_err() || latched {
                    break Ok(());
                }
                if !deadline
                    .zip(clock())
                    .is_some_and(|(deadline, now)| now < deadline)
                {
                    break Err(match ops.in_flight() {
                        0 => "the drain's deadline passed or is unknown",
                        _ => "an operation stayed in flight",
                    });
                }
                if ops.in_flight() == 0 {
                    break Ok(());
                }
                latched = !turn(&mut ops, &mut server, &mut clock);
            };
            listening.map(|()| (drained, end(CHECKPOINT_US_PER_LIMIT_S)))
        }
    };
    drop(server);
    if let Some(failure) = rig.read_failure() {
        let cut = Cut::new(format!("read-step {failure}"));
        return Err(cut.behind(stop(rig, tenure)));
    }
    let (drained, checkpoint) = match served {
        Ok(served) => served,
        Err(error) => {
            let cut = Cut::new(format!("socket {:?}", error.kind()));
            return Err(cut.behind(stop(rig, tenure)));
        }
    };
    if let Err(undrained) = drained {
        return Err(Cut::new(undrained).behind(stop(rig, tenure)));
    }
    clean_stop(rig, tenure, &mut || match (checkpoint, clock()) {
        (None, _) => Err(Cut::new("the checkpoint's deadline is unknown")),
        (Some(_), None) => Err(Cut::new("the clock is unreadable at the checkpoint")),
        (Some(deadline), Some(now)) if now < deadline => Ok(()),
        (Some(_), Some(_)) => Err(Cut::new("the checkpoint's deadline passed")),
    })
}
fn asked(pattern: &Pattern, op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: pattern.class(key),
    }
}

/// For an accepted open, `pinned` requires `reply.session` to match the session in the open record. For a refused open, `pinned` accepts any reply session.
fn pinned(session: Option<u64>, reply: &Reply) -> Result<(), String> {
    match session {
        Some(session) if session != reply.session => Err(format!(
            "the owner answers under session {}, and the open record names session {session}",
            reply.session
        )),
        _ => Ok(()),
    }
}

/// `fill` records acknowledgments for the caller-supplied `session`. A session mismatch returns an error before `fill` appends the act's ledger row.
#[cfg(test)]
pub(crate) fn fill(
    call: &mut dyn Call,
    dir: &Path,
    (header, session): (&Header, u64),
    pattern: &Pattern,
) -> Result<(), String> {
    filled(call, &mut blank_book(dir, header)?, session, pattern)
}

pub(crate) fn blank_book(dir: &Path, header: &Header) -> Result<Book, String> {
    match Book::open(dir, header)? {
        None => Book::create(dir, header),
        Some((ledger, book)) if ledger.lines.is_empty() => Ok(book),
        Some(_) => Err("the ledger holds acts: a cycle's pattern is written once".to_owned()),
    }
}

pub(super) fn filled(
    call: &mut dyn Call,
    book: &mut Book,
    session: u64,
    pattern: &Pattern,
) -> Result<(), String> {
    for act in pattern.acts() {
        acted(call, book, session, pattern, act)?;
    }
    Ok(())
}

/// `acted` appends the ledger row only after the owner acknowledges the request for `act` under `session`.
pub(crate) fn acted(
    call: &mut dyn Call,
    book: &mut Book,
    session: u64,
    pattern: &Pattern,
    act: Act,
) -> Result<(), String> {
    book.room(act.op, act.key, act.version, session)?;
    let reply = call.call(asked(pattern, act.op, act.key, act.version))?;
    if reply.replied != Replied::Acked {
        #[cfg(test)]
        if let Some(status) = call.refused_as() {
            let answer = reply.replied;
            return Err(format!(
                "the owner answered {answer:?} as {status} to {act:?}"
            ));
        }
        return Err(format!("the owner answered {:?} to {act:?}", reply.replied));
    }
    pinned(Some(session), &reply)?;
    book.append(act.op, act.key, act.version, reply.session)?;
    Ok(())
}

/// Where `peer` holds a former owner, one whose session is below `open`'s, `successor_pattern` bases the pattern
/// so every act of the successor stands above
/// the former's as rule 6 requires.
pub(crate) fn successor_pattern(
    pattern: Pattern,
    open: &Opening,
    peer: Option<Peer<'_>>,
) -> Result<Pattern, String> {
    let former = peer.filter(|peer| {
        (peer.open.session)
            .zip(open.session)
            .is_some_and(|(peer, own)| peer < own)
    });
    let Some(Peer { ledger, base, .. }) = former else {
        return Ok(pattern);
    };
    let base = ledger.lines.first().map_or(base, |line| line.version);
    let theirs = pattern.clone().starting_at(base)?;
    let next = unwritten(&theirs, ledger).map(|act| act.version);
    let highest = (ledger.lines.iter().map(|line| line.version))
        .chain(next)
        .max();
    match highest {
        None => Ok(pattern),
        Some(highest) => {
            let base = highest
                .checked_add(1)
                .ok_or("the peer's highest version leaves no base")?;
            pattern.starting_at(base)
        }
    }
}

pub(crate) struct Scene<'c> {
    pub(crate) pattern: &'c Pattern,
    pub(crate) open: &'c Opening,
    pub(crate) clean: bool,
    pub(crate) event: Event,
    pub(crate) peer: Option<Peer<'c>>,
    pub(crate) start_us: Option<u64>,
}

/// If the key's last ledger line is a fill and the reply is an intact hit at that version, `timed_hit` returns `Some(at_us)`; otherwise it returns `None`. For an intact hit, `Some(None)` means `check` accepted no reading. `check` accepts `at` only if `sent <= at <= received`, where `sent` is the pre-request clock reading and `received` is the post-reply clock reading.
fn timed_hit(answer: &Answer, fill: Option<u64>) -> Option<Option<u64>> {
    match answer {
        Answer::Hit(hit) if hit.intact() && Some(hit.version()) == fill => Some(hit.at_us()),
        _ => None,
    }
}

/// Ledger rows record sessions in nondecreasing order.
fn rises(tail: Option<u64>, session: u64) -> bool {
    tail.is_none_or(|tail| session >= tail)
}

#[cfg(test)]
pub(crate) fn check(
    scene: &Scene<'_>,
    held: (Ledger, &mut Book),
    call: Option<&mut dyn Call>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<Value, String> {
    judged(scene, held, call, clock).map(|(result, _)| result)
}

fn issued(
    pattern: &Pattern,
    ledger: &Ledger,
    peer: Option<Peer<'_>>,
) -> Result<Vec<Vec<u64>>, String> {
    let mut issued = vec![Vec::new(); pattern.keys as usize];
    let written = |ledger: &Ledger, pattern: &Pattern| {
        let lines = (ledger.lines.iter()).map(|line| (line.op, line.key, line.version));
        let acts = pattern.steps().map(|act| (act.op, act.key, act.version));
        lines.chain(acts).collect::<Vec<_>>()
    };
    let mut fills = written(ledger, pattern);
    if let Some(Peer { ledger, base, .. }) = peer {
        let base = ledger.lines.first().map_or(base, |line| line.version);
        fills.extend(written(ledger, &pattern.clone().starting_at(base)?));
    }
    for (op, key, version) in fills {
        if let Some(own) = issued.get_mut(key as usize)
            && op == Op::Fill
            && !own.contains(&version)
        {
            own.push(version);
        }
    }
    Ok(issued)
}

pub(crate) fn resolved(
    pattern: &Pattern,
    issued: &[u64],
    key: u64,
    bytes: &[u8],
) -> Result<u64, String> {
    let mut equal = (issued.iter().copied()).filter(|&version| pattern.intact(key, version, bytes));
    match (equal.next(), equal.next()) {
        (None, _) => Ok(0),
        (Some(version), None) => Ok(version),
        (Some(one), Some(other)) => Err(format!(
            "the hit of key {key} holds the bytes of versions {one} and {other}"
        )),
    }
}

/// `judged` is `check` with the count of keys whose last ledger line is a fill and whose first read answered a
/// miss when `scene.clean` is false. For `Composition::Cache`, `judged` resolves a version-0 hit to the
/// version of its key's `issued` list whose content equals its bytes and keeps version 0 where none does. Where
/// two issued versions equal the bytes, `judged` returns an error that names the key and both versions.
#[cfg(test)]
pub(crate) fn judged(
    scene: &Scene<'_>,
    held: (Ledger, &mut Book),
    call: Option<&mut dyn Call>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(Value, u64), String> {
    judged_under(scene, None, held, call, clock, Arm::Event)
        .map(|(result, missed, _)| (result, missed))
}

pub(crate) type Judgment = (Value, u64, Vec<(u64, u64, Stood)>);

/// `judged_under` is `judged` under `arm` and `boundary`. A scene of `Composition::Cache` holds the event
/// `successor`, a peer and a boundary together or none of the three. Ahead of its other checks and of any request,
/// `judged_under` returns `boundary::UNMARKED` where the boundary alone is missing and `GATED_SUCCESSOR` for any
/// other part of the three, then `UNREAD` for a warm or cold open of that composition whose checkpoint note is
/// unread. Over a connection that takes no refill ([`Call::refills`]) it sends none, and its rules read each refill
/// that it left out as acknowledged and hit. They read a hit of a key that an earlier check missed
/// ([`Call::missed_before`]) as one of an acknowledged refill too. Its count of missed fills holds the keys that
/// missed, and the caller that refused the refills takes no verdict that holds as a pass.
pub(crate) fn judged_under(
    scene: &Scene<'_>,
    boundary: Option<Boundary<'_>>,
    (mut ledger, book): (Ledger, &mut Book),
    call: Option<&mut dyn Call>,
    clock: &mut dyn FnMut() -> Option<u64>,
    arm: Arm,
) -> Result<Judgment, String> {
    let (pattern, open) = (scene.pattern, scene.open);
    let given = (scene.peer.is_some(), boundary.is_some());
    super::boundary::given(open.composition, scene.event, given)?;
    if open.unread() {
        return Err(UNREAD.to_owned());
    }
    let history = Case {
        pattern,
        ledger: &ledger,
        open,
        clean: scene.clean,
        answers: &[],
        event: scene.event,
        peer: scene.peer,
        boundary,
    };
    history.history_under(arm)?;
    if let Clock::Segment(Said::Trusted, Some(load)) = &open.clock
        && load.omitted > 0
    {
        return Err(format!(
            "the warm load omitted {} entries under a trusted reading: they were saved without a deadline, and \
             this check gives no verdict",
            load.omitted
        ));
    }
    let admitted = history.admitted();
    let witnessed = boundary.is_none_or(|boundary| boundary.witnessed(&ledger));
    let emptied = open.emptied();
    let refills = admitted || emptied;
    let cut = unwritten(pattern, &ledger).map(|act| act.key);
    let keys = usize::try_from(pattern.keys).map_err(|_| "the pattern's keys")?;
    let mut fills = vec![None::<u64>; keys];
    let mut theirs = vec![false; keys];
    for line in &ledger.lines {
        let slot = (fills.get_mut(line.key as usize)).ok_or("the ledger's keys")?;
        *slot = (line.op == Op::Fill).then_some(line.version);
        theirs[line.key as usize] = Some(line.session) != open.session;
    }
    let mut answers = Vec::with_capacity(keys);
    let mut unanswered = 0;
    let mut unemptied = false;
    let gone = super::replace::invalidated(scene.event, &ledger, pattern.keys);
    let matched = match open.composition {
        Composition::Cache { .. } => Some(issued(pattern, &ledger, scene.peer)?),
        Composition::Fixture => None,
    };
    let (mut first_us, mut last_us) = (None::<Option<u64>>, None);
    let mut left: Vec<(u64, u64)> = Vec::new();
    // The row of a refill that the ledger does not state.
    let supposed = |ledger: &Ledger, (key, version): (u64, u64)| {
        open.session.map(|session| Line {
            seq: ledger.lines.len() as u64,
            op: Op::Fill,
            key,
            version,
            session,
        })
    };
    let call = match (call, open.open) {
        (Some(call), _) => Some(call),
        (None, Opened::Refused) => None,
        (None, _) => return Err("no owner answers".to_owned()),
    };
    if let Some(call) = call {
        let accepted = open.session.filter(|_| open.open != Opened::Refused);
        let mut read = |call: &mut dyn Call, key: u64| -> Result<Answer, String> {
            let sent = clock();
            let reply = call.call(asked(pattern, Op::Get, key, 0))?;
            pinned(accepted, &reply)?;
            let received = clock();
            let exchange = sent.zip(received);
            let answer = match reply.replied {
                Replied::Hit {
                    version,
                    bytes,
                    at_us,
                    judged_error,
                } => {
                    let at_us = at_us.filter(|at| {
                        exchange.is_some_and(|(sent, received)| (sent..=received).contains(at))
                    });
                    let version = match (&matched, version) {
                        (Some(issued), 0) => resolved(pattern, &issued[key as usize], key, &bytes)?,
                        _ => version,
                    };
                    Answer::hit(pattern, key, version, &bytes, at_us).judged(judged_error)
                }
                Replied::Miss => Answer::Miss,
                Replied::Foreign => return Err("the owner is of another run or cycle".to_owned()),
                Replied::Acked => return Err("the owner acknowledged a read".to_owned()),
                Replied::Refused | Replied::Error | Replied::Mismatched => {
                    return Err(format!(
                        "the owner answered {:?} to the read of key {key}",
                        reply.replied
                    ));
                }
            };
            if let Some(at_us) = timed_hit(&answer, fills[key as usize]) {
                first_us.get_or_insert(at_us);
                last_us = received;
            }
            Ok(answer)
        };
        for key in 0..pattern.keys {
            answers.push(read(call, key)?);
        }
        // A key that an earlier check missed and that hits here holds that check's refill, also where no row states it:
        // the check can end between the owner's answer and the row.
        for (key, fill) in (0..pattern.keys).zip(&fills) {
            let hit = matches!(answers[key as usize], Answer::Hit(_)) && theirs[key as usize];
            if let Some(version) = fill.filter(|_| hit && call.missed_before(key)) {
                ledger.lines.extend(supposed(&ledger, (key, version)));
            }
        }
        unemptied = (scene.event, arm) == (Event::Replace, Arm::Event)
            && super::replace::unemptied(open, &ledger, &answers);
        if !scene.clean {
            let missed = |key: usize| fills[key].is_some() && answers[key] == Answer::Miss;
            unanswered = (0..keys).filter(|&key| missed(key)).count() as u64;
        }
        let tail = ledger.lines.last().map(|line| line.session);
        let own = (open.session).filter(|own| refills && witnessed && rises(tail, *own));
        let mut missed: Vec<(u64, u64)> = (0..pattern.keys)
            .filter(|_| own.is_some())
            .filter(|&key| answers[key as usize] == Answer::Miss)
            .filter(|&key| !emptied || (theirs[key as usize] && Some(key) != cut))
            .filter_map(|key| Some((key, fills[key as usize]?)))
            .collect();
        if !missed.is_empty() && !call.refills() {
            left = std::mem::take(&mut missed);
        }
        for at in 0..missed.len() {
            let (key, version) = missed[at];
            if let Some(own) = own {
                book.room(Op::Fill, key, version, own)?;
            }
            let reply = match call.call(asked(pattern, Op::Fill, key, version)) {
                // The connection sent no refill and takes none.
                Err(_) if !call.refills() => {
                    left = std::mem::take(&mut missed);
                    break;
                }
                reply => reply?,
            };
            if reply.replied != Replied::Acked {
                return Err(format!(
                    "the owner answered {:?} to a refill",
                    reply.replied
                ));
            }
            pinned(open.session, &reply)?;
            let line = book.append(Op::Fill, key, version, reply.session)?;
            ledger.lines.push(line);
        }
        for &(key, _) in &missed {
            answers[key as usize] = read(call, key)?;
        }
        // A refill that this check left out shows no failure of a rule that asks for its row or for its hit, so the
        // rules read each one as acknowledged and hit. What they fail then, no refill turns.
        for &(key, version) in &left {
            ledger.lines.extend(supposed(&ledger, (key, version)));
            answers[key as usize] = Answer::refilled(pattern, key, version);
        }
        for key in gone {
            if answers[key as usize] == Answer::Miss {
                answers[key as usize] = read(call, key)?;
            }
        }
    }
    let case = Case {
        pattern,
        ledger: &ledger,
        open,
        clean: scene.clean,
        answers: &answers,
        event: scene.event,
        peer: scene.peer,
        boundary,
    };
    let refilled = (fills.iter().zip(&answers))
        .all(|(fill, answer)| fill.is_none() || timed_hit(answer, *fill).is_some());
    let replaced = (scene.event, arm) == (Event::Replace, Arm::Event);
    let failed = case.verdict_under(arm)?;
    let failed = failed.or((unemptied || (replaced && !refilled)).then_some("4"));
    let timed = open.open == Opened::Warm || admitted;
    let since = |at: Option<u64>| {
        at.zip(scene.start_us.filter(|_| timed))
            .and_then(|(at, start)| at.checked_sub(start))
    };
    let mut result = json!({
        "ok": failed.is_none(),
        "open": open.open.word(),
        "reason_code": failed.map_or(open.reason_code.clone(), |rule| format!("check:{rule}")),
        "format_version": open.format_version,
        "first_hit_ms": since(first_us.flatten()).map(|us| us / 1_000),
        "refill_s": since(last_us.filter(|_| refills && refilled && left.is_empty())).map(|us| us as f64 / 1e6),
    });
    if let Some(order) = case.order().filter(|_| failed.is_none()) {
        result["order"] = order.word().into();
    }
    let sixth = arm == Arm::Event && matches!(failed, None | Some("6" | "6-silent"));
    match boundary
        .as_ref()
        .filter(|_| sixth)
        .and_then(Boundary::former)
    {
        Some(Former::Answered(replies)) => {
            let replies: Vec<[&str; 2]> = (replies.iter())
                .map(|(op, outcome)| [op.word(), outcome.word()])
                .collect();
            result["former"] = json!({"judged": "answered", "replies": replies});
        }
        Some(Former::Ended { cause, at }) => {
            result["former"] = json!({"judged": "ended", "cause": cause, "at": at});
        }
        None => {}
    }
    if let Some(inherited) = case.inherited_under(arm)? {
        if !scene.clean {
            let missed = inherited.missed.len() + inherited.excused.len();
            unanswered = unanswered.saturating_add(missed as u64);
        }
        result["inherited"] = json!({
            "owed": inherited.owed,
            "hit": inherited.hit,
            "missed": inherited.missed,
            "excused": inherited.excused,
        });
    }
    if let Some((clock, load)) = open.clock.members() {
        (result["clock"], result["load"]) = (clock, load);
    }
    Ok((result, unanswered, case.invalidated()))
}
