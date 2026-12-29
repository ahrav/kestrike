macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::cell::arrival::{self, Arrival};
use super::cell::binding::{self, HeldLog, Host, Manifest, OwnerLock, OwnerTurn};
use super::cell::clocked::{Clocks, Provider};
use super::cell::commands::{Var, crosses, own_euid, within};
use super::cell::device::{Bound, Spdk};
use super::cell::inputs::{Inputs, Reader};
use super::cell::journal::Word;
use super::cell::measure::{
    Admitted, Asked, Claim, Concluded, Device, FILLS, GETS, Granted, MARK_PAUSE, SEALED_FILLS,
    SEALED_FIVE, SEALED_GETS, SEALED_WHOLE, Standing, Tenures, Untenured, admitted_alone, apart,
    approved, begun, bind, clock_held, clock_us, collides, concluded, device_of, fills_held,
    fills_named, finished_held, free_pages_of, generator, generator_timed, gets_named, guarded,
    handed_closed, hugepaged, inside, journal_laid, kind_gate, load_of, mark_written, parted,
    patched, planning, pooled, published_pinned, queued, regular, release, runnable,
    sealing_inputs, settled, shaped, shed, short_held, stopped_in, taken, tenures, timely, unwound,
};
use super::cell::ops::{Compare, Pool, RUN_BYTES};
use super::cell::owner::{Cpus, Cut, RETIRING, cpus, startable};
use super::cell::phases::{self, End, Plan, Step, Stretch, ended_behind};
use super::cell::record::{
    Attached, Binding, LOAD_SOURCE, Provenance, RECORD, SAMPLES, busy_relayed, cell_ended,
};
use super::cell::said::{entered, said};
use super::cell::shape::{Arena, Record};
use super::cell::state;
use super::cell::tools::{
    Clock, MEASURES, MEASURES_BYTES, Pinned, Printed, TAPE, Tools, Unpinned, built,
    children_awaited, limits_as_errors, relayed, tool,
};
use super::file::{COMPOSED, FILE_LIMIT, closing};
use super::input::{Composed, Fills, YOUNG_KEYS};
use super::run::{self, Bench, Given, Runner};
use super::tape::Taped;
use super::turn;
use crate::storage::warm_cycle;

pub(super) const USAGE: &str = "\
composed measure: a workload file that ends with a composition member, against a bound device of the file's
kind in five phases, or in three, each with or without a phase of fills.
The command runs the phases, the bind, the release and the judge of the cell's measure command over a full
volume. It reads the variables of the cell's measure command as that command's usage text states them,
KESTRIKE_CELL_BODIES and KESTRIKE_CELL_ARRIVAL_US among them: under fragments each fill of each phase takes
its body in fragments, a replace and a fill of a phase of fills among them, the owner's turn checks them and
hands them to the storage as that text states, and RECORD states bodies and fragments as that command's RECORD
does, each phase of fills under its own name. A fill that starts again is offered again with the same body and
its fragments are checked again. It reads KESTRIKE_CELL_FILLS_IN_FLIGHT and
KESTRIKE_CELL_GETS_IN_FLIGHT as that
text states them, with three differences. With both unset every phase holds rates.concurrency requests in
flight and each tenure's storage is planned for that many fills. A set variable is refused where
KESTRIKE_CELL_SHAPE names no record, and holds the run to no count of the host's plan but the one the word
plan reads. With either set, every phase holds the two counts apart, the phases of fills included, and where
this text says rates.concurrency of a tenure's plan, of its marks or of a phase of fills, the fills in
flight stand. KESTRIKE_CELL_SHAPE, KESTRIKE_CELL_CLOCK and KESTRIKE_CELL_JOURNAL are among those it reads: with
no shape named each tenure attaches with the shape that the product selects for the file's kind, with no clock
word it attaches the shipped provider, and with no journal word it keeps the journal closed. Under plan each
tenure holds the journal that the other command's text states, with its passes beside the requests, and a phase
of fills runs under it as the load does. A fill, a replace or an invalidation that the journal declines counts
under journal queue, journal certificate, journal capacity or journal unread, and a declined fill of the load
or of a phase of fills starts again as each refused fill there does. RECORD states shape_selected, shape_run,
shape_product, clock, clock_cause, concurrency, journal, store, journal_opening and journal_phases as that
command's RECORD does, and shape for a named file alone. It takes KESTRIKE_CELL_STEP as that command does, with its own words: it writes a word
and waits for the same line ahead of load, behind the first zeroing and ahead of the load's open, and ahead of
the opening readings of fills-load, fills-back, steady and saturation, each where the run holds that phase,
with the tenure open and the rig stepped between looks. It waits at no restart and no refill.
It reads KESTRIKE_CELL_VOLUME_IOPS and
KESTRIKE_CELL_VOLUME_BYTES_PER_SEC as that command does and asks the host's plan for the pair, under the
registrants and the reservation commands of the bounded tenancy and the Report deadline of the shipped
configuration, 100000 us: a pair the plan refuses is refused in the plan's words behind both
names, and a pair it plans gives the run the plan of those rates. For the kind ebs the constructor Plan::of
answers, which plans the table of a stated rate where an owner's start refuses every stated rate; for nvme and
hdd an owner's start answers. RECORD names the constructor under volume_rates_by beside
volume_rates, and a run that states no rate holds neither a grant nor that member. With no shape named each tenure then attaches
that plan's shape, poll and buffers, each attach is bound to that plan's open writes, and shape_product and
shape_selected are read under it. A run at stated rates serves under the bounded tenancy as the measure command's
owner does: its sessions are drawn bounded, each turn looks at the serving window, and RECORD states serving. A
run that states no rate draws the fixture's authority and states no serving. The file's kind picks the binder:
ebs binds
an EBS volume as the cell's measure command does, and nvme and hdd bind a local NVMe disk, an st1 volume or a
directly attached HDD through the entry binding::kinds, which reads KESTRIKE_CELL_VOLUME, KESTRIKE_CELL_SERIAL
and KESTRIKE_CELL_KIND as that entry's note states them. The case selects that entry's label at open for the
stated kind ahead of the command and holds it to the process's end. The start form of the cell holds the EBS
binder alone, which refuses nvme and hdd by name. Run the ignored case as root in the host's PID namespace:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::plan_tests::composed::measure::measure --nocapture
A run that enters a row starts a release test executable built with KESTRIKE_MEASURE_INSTALL_RUN=shipped, as
the workload's rules file states, and its record then reads 1048576 at warm.install_run.
The workload file: its last member is composition, an object of exactly retired_units (a whole number of
4096-byte units from 1 to 4294967295), invalidate_share and replace_share (each a decimal from 0 to below 1 in
0 to 9 digits, the two summing to at most 1) and attach_budget_bytes (a power of two from 268435456 to
4294967296). The member's text runs from the comma ahead of its key through its closing brace; the file with
that text cut is a workload file as the cell's measure command reads it. A file with the member at another
place, with two, or with none is refused. The run names the SHA-256 of the whole file, the member included, in
its tape, its samples, its record and cell-composed. The input check reads the file once, and measure-composed
tape and measure-composed judge read a sealed copy of the bytes it read.
Each tenure's storage holds the volume's watermarks: one free slot, retired_units as the retired allowance, and
a low mark of the reserve plus rates.concurrency times the largest object's units plus retired_units. The plan
is refused where retired_units is below those units or the low mark is above the units an empty payload can
place. Each attach takes as its budget attach_budget_bytes less the invalidation history, the bytes of a
coverage table of one entry for each key of sizes.population_objects: the input check holds the dry charge to it, and the clean stop ahead
of the restart holds the warm envelope to it. A history above attach_budget_bytes is refused. The input check
holds sizes.population_objects to at most the largest count whose weighted mean charge fits a tenure's payload
less its reserve. It holds both for the population's own keys. Behind the tape, ahead of the first tenure, the
command holds the plan that the tape's new keys size to its watermarks and to the dry charge; the population
rule stays with the population's own keys.
Each open makes two storages: the one the cell's open plans, which stays unused, and the one with the
watermarks, which the tenure attaches and which stays mapped to the process's end. The second is made at the
session draw, ahead of the attach reading: warm at a restart of a shape that has a warm guard, cold otherwise.
Where the owner then opens the other way, as a restart that falls back to a cold open does, the attach makes a
further one behind that reading. A run makes three of them, and four where its restart does so.
The tape is the output of measure-composed tape for the file and KESTRIKE_CELL_SEED, so KESTRIKE_CELL_TOOLS
names a build that holds measure-composed with its words tape and judge; a build with measure-tape and
measure-judge alone ends the run at its tape, behind the bind. The tape's open section may hold invalidate
rows, at version 1, and replace rows, at version 2 or more, of loaded keys in their class, each only where the
member's share of its word is above 0, and a get of a loaded key only where the two shares sum to less than 1.
The owner starts a replace as a fill at its version. The tape's text is
held whole while it is read under the run's clock, and the rows of its open section are held twice for the
five phases. Behind the tape, ahead of the first tenure, the command counts the tape's invalidate and replace
rows, each once where steady replays it and once where the restart's span holds it, and refuses a tape whose count
passes the rows that cell-composed holds at 133 bytes a row beside 393216 bytes for its run line and its phase
lines and the 171 bytes of its digest line.
Behind each turn's settle the run owes one maintenance call of the storage, made between two readings of the
run's clock ahead of the next start or the next poll. Behind a phase's last settle the call is made only where
the loop prepares one more row or polls once more: a restart or a saturation can prepare a row, make the call,
then read its cutoff and leave the row unstarted, so a call can end behind the phase's last operation. A reading of that clock that fails or reaches the phase's cut ends the calls, the restarts
and the forwarded prepare and poll. A fill of load that is refused starts again behind the next call until it
ends otherwise or a cut ends the loop, and gives one row that spans every attempt; a fill that a cut leaves
waiting for its next attempt gives no row, and a fill of load that ends in error cuts the run.
Optional: KESTRIKE_CELL_TURN, the owner's turn of each phase's loop: cell, which is also what an unset variable
reads, or plan. Under cell the turn is the one the other paragraphs of this text state. Under plan it is the
turn of the plan that the run's attach takes: the owner that the host plans over a volume of the workload's
kind at the stated rates, or with no rate stated where the run states none. The input
check refuses plan beside a class other than characterization, whose runs give a sealed row its values, and
for a kind that the host plans no owner over:
- each tenure's storage holds the plan's watermarks for the plan's PUTs, its request slots and the tenure's
  keys less the spare slots of a phase of fills, in the place of the member's: the plan keeps free each slot
  those keys do not take, the spare slots and one more. The input check and the check behind the tape hold the
  plan to them, RECORD states them under turn and its full.marks names them, and the run line's retired_units
  stays the member's;
- each tenure's plan holds the population's keys and the spare slots of a phase of fills, whatever new keys
  the tape holds: the owner evicts by those watermarks, so the fill behind a get of a new key takes a slot
  that an eviction freed. The input check and the check behind the tape plan that count in the place of the
  tape's keys, and the input check's refusal of it names the largest count that the plan holds;
- a maintenance call takes the storage's least work times the plan's multiple, in the place of 1048576 steps.
  Behind a call that reports no more work the loop makes no call until a reading ahead of a call stands 1000 us
  past the reading ahead of that one. A fill or a replace that began and then ended, an accepted invalidation
  and the start of a wait each end that rest, so the next turn makes a call;
- each tenure's storage holds one fill record for each of the plan's PUTs, in the place of one for each of
  rates.concurrency, and the shape record states the count under fills;
- the operations make no fill service, certification or slot service of their own: the maintenance call makes
  them;
- a fill or a replace of one extent whose claim finds no free run, refused PayloadFull or CleanReserve, keeps
  its attempt and claims again behind each turn's maintenance stage, ahead of each fill that began to wait
  behind it, and a fill that starts while another waits takes its place behind it with no claim of its own. A
  fill ends refused under the cause run wait in the first turn whose own reading, the one ahead of its
  maintenance call, stands the plan's run_wait_us past that reading of the turn its wait began in. The owner
  places an object of several extents one extent at a time and this claim waits for the whole object, so the
  input check refuses plan for a workload whose largest object takes more than one extent. Under
  KESTRIKE_CELL_BODIES=fragments a fill makes its first claim in the turn that checked its last fragment: a
  claim that waits keeps the checked fragments, no later claim checks one again, the fill's row starts at its
  offer, and a fill that ends refused keeps none of them;
- a fill or a replace whose start finds every fill record held, the storage's FillSlotsFull, stays in flight
  and starts again behind the next turn's maintenance stage: an ended fill's record returns at a maintenance
  call, and the loop can offer its place again a turn ahead of it;
- at most the plan's PUTs of fills and replaces stand in flight, among them one that waits for a run or for a
  fill record. A phase of fills
  alone, the load, the refill and a phase of KESTRIKE_CELL_FILLS, holds no more rows in flight. In the other
  phases a fill or a replace past them is not started and ends refused under the cause puts;
- a refused fill or replace counts under the cause its own start met: staged, admission, or begin or reserve
  with the error. The storage is not asked a second time;
- a phase's line holds waits and record_waits beside its other members: waits counts the claims that found no
  free run, one where a wait begins and one for each later turn's claim that leaves its fill waiting, and
  record_waits the starts that found every fill record held.
The word plan names the turn of the plan's maintenance, waits and bounds, and no more of an owner's turn. The
stages of a shipped owner's turn that the cell does not have, or has in another order:
  stage of an owner's turn            | under plan in the cell
  the transport and its buffers       | none: a request starts and ends in the loop, with no connection
  the payload allowance of a turn     | none with whole bodies: a fill writes its whole body as the volume's write room admits; in fragments a turn hands the storage at most turn_copy_bytes
  the second pick of completions      | none: one poll of the volume and one settle a turn
  the wire's grants                   | none: the loop holds rates.concurrency requests, and the plan's PUTs of fills
  the place of maintenance in a turn  | ahead of the turn's starts, where an owner calls it at the turn's end
A case holds the cell's turn to a serving owner's for one script of fills: it compares the maintenance calls,
the run waits and the refusals of each turn, and nothing of the five stages above. The shipped owner behind a
real card is measured beside this measure, not by it.
RECORD states under turn an object: word, and under plan also maintain (the multiple), rest_us, puts,
run_waiters, run_wait_us, requests (the request slots), watermarks, the six members of the plan's
watermarks, and shape_selected, the record's shape_selected: a run under plan whose attach did not hold the
product's shape for its rates states false or null there, and measure-composed record refuses it. The plain
measure reads no KESTRIKE_CELL_TURN and its RECORD holds no turn.
The run counts each refusal by its cause. For a refusal at a start the storage is asked once more and the
cause is the call and its error: lookup, or read where the lookup passes; begin, admission or reserve for a
fill or a replace, or unrepeated where the second call passes. Under KESTRIKE_CELL_BODIES=fragments a fill or
a replace starts in the storage in the turn that checked its last fragment, and one refused there counts under
the cause that start met, staged, admission, or begin or reserve with the error, with no second ask. A refused
invalidation or publication counts as
history where the storage's suffix is required and closed, as behind a warm open, and as invalidate or
publication otherwise. A refused invalidation whose second lookup ends in another error than missing or expired
counts as lookup with that error. A fill or a replace that ends in error behind an accepted invalidation of its key counts
as refused with the cause revoked; a failed write of such a fill reads the same. An invalidation counts as
accepted where its start stays in flight or is acknowledged. One whose start ends in error counts as not
accepted, whatever the storage did with it, so a fill that it revoked reads as an error.
A get that completes as a hit at an older version than its key's last acknowledged write ends mismatched: it
is a mismatched row of the samples and counts under get and mismatched, and it is a hit of no measure. The
last write is the key's last acknowledged fill or replace, read at the get's start and again at its end, and
the lower version of the two readings is the one the hit is held to.
An invalidation's absence lookup is taken at its preparation, ahead of its row's start reading: the row's
span from its start leaves the lookup out, and its span from its intended time holds it. The row of a refused
start includes the second ask.
cell-samples and cell-record hold what the cell's measure command writes. The samples hold gets and fills
alone; the record's counts of payload writes count every write of a phase's storage, a replace's among them.
cell-composed
holds one line for the run (form, run, kind, seed, workload_sha256, retired_units, reserve_units, low_units,
attach_budget_bytes), each replace and invalidation as a row of the samples' form, and behind a phase's rows
one line for the phase: open, the index of its open among the record's opens; rows; issued and ended by word;
refused by cause; history; held and absent, the acknowledged invalidations of keys whose lookup at the row's
preparation took a lease and of keys the storage held no entry for, which leave out an acknowledged
invalidation whose lookup ended in another error; restarted; evicted, the evictions of the phase's storage; writes_failed, the payload write commands that a
poll of the phase's loop applied as failed, which counts no write refused at its submit and no failed
publication; maintained, the calls and their microseconds by
result; and elapsed_us, the phase's span in the samples, null where the phase's loop was cut or the samples
did not take the phase's end. A restart's and a
refill's span begins ahead of their open and the counts beside it begin behind it, and a phase whose open is
refused has no line. The BUSY lines are the saturation loop's and steady's, as the cell's measure command
prints them. Their busy_ns sums the busy turns, those whose
poll found a read event: it counts a maintenance call and a second call behind a refusal where the turn they
run in is busy, and none of an idle turn. Their work_ns sums the turns at work, which a maintenance call that
evicted, expired or made a device operation makes of its turn, under fills. cell-composed holds at most 1073741824 bytes, its
digest line of 171 bytes among them: a row or a phase line that would leave that line no room cuts the run, and the file of such a run can end in rows with no line for their
phase. The last line of the published cell-composed of a run whose record states no cut states the SHA-256 of the bytes
ahead of it and of the published cell-samples, as composed_sha256 and samples_sha256, and measure-composed
judge holds both files to it. The file of a run whose record states a cut ends with no such line, so the judge
refuses it: a run that the runner cut, one whose phase reported a hit from its draining state, and one whose
generator probe gave no figures. With no
targets file, a judge that prints no MEASURE line fails the judgment. The input check refuses an entry at cell-samples.tmp, cell-record.tmp, cell-owner-scope.tmp,
cell-owner.tmp or soak-store.retiring.tmp in the state directory, which the run's writes of those four files and
of the soak store's retirement marker, behind a zeroing, would meet, and leaves it as it is. An admitted run removes
cell-composed of an earlier run ahead of the bind. The judge is measure-composed judge over the workload file,
the samples and cell-composed.
KESTRIKE_CELL_COMPARE and KESTRIKE_CELL_ENDS read as the cell's measure command reads them. Under
KESTRIKE_CELL_ENDS=saturation the run ends behind its saturation, or behind the phase of fills that follows
it, with the clean stop: it runs no second zeroing, no restart and no refill, no judge starts, and a run in
which a get ended mismatched ends with exit 1 and that count under judge. Such a run holds the tape's
invalidate and replace rows of steady alone to the rows that cell-composed holds.
Optional: KESTRIKE_CELL_FILLS, the phases of fills: load, reads or load,reads. load stands behind the load and
ahead of steady, reads behind the saturation and ahead of the clean stop. KESTRIKE_CELL_FILLS_S is the seconds
each runs on the run's clock, 1 to 3600 in digits alone and 120 where unset, and is refused beside an unset
KESTRIKE_CELL_FILLS. A run of the class candidate, baseline or noise refuses a set KESTRIKE_CELL_FILLS, as it
refuses edges and KESTRIKE_CELL_ENDS.
A phase of fills starts fills of new keys one behind the other, rates.concurrency in flight, and starts none
at or behind its seconds' end. Its keys lie past the keys of the tenure's plan and past the tape's, each start a key of its own,
in the classes of the tape's load rows in their order. A fill that is refused counts under its cause and
waits. Behind a maintenance call it starts again where the storage's domain shows a free slot and either a
free run of its record's units or more free units than at the look before, or 10000 microseconds behind the
later of its last restart and the first look behind its refusal. It starts at no reading at or behind the
phase's end, where it ends refused. A fill that ends otherwise than acknowledged or refused cuts the run. The phase writes no row and no phase into cell-samples. cell-composed holds one line for it,
of a phase line's members and fill_bytes, the summed bodies of its acknowledged fills, under the name
fills-load or fills-reads; its elapsed_us runs from the phase's first reading to the later of its last end
and its seconds' end.
Under KESTRIKE_CELL_TURN=plan, where the load's phase of fills is asked, the phase fills-back stands behind
fills-load: one fill of each key of the load, closed, into what the evictions of fills-load freed, a refused
fill asked again to the run's limit. It runs for a tape of gets alone and for a mix, whose steady rows fill
new keys, replace and invalidate. It fills the keys in the order of the tape's last use: first, in the load's
order, each key that no row of steady, of the saturation's section or, where the run restarts, of the restart
names; then each other key by the last of those rows that names it, the earliest first, where the rows of the
saturation's section share one place, since that phase cycles its section. The policy evicts first in, first
out, so the fills of the phases behind fills-back evict first the keys that the tape reads no more, and a get
of a key that the tape means held finds it while those keys last. A volume that holds its population in the
load's order loses keys that the tape still reads at the rate that it fills. cell-composed holds the phase's
line as a phase of fills' under the name fills-back, and RECORD states its commands under full.commands.
Under KESTRIKE_CELL_TURN=plan each phase's loop counts its unmeant misses: the gets that ended miss on a key
whose last acknowledged write on the zeroed device was a fill or a replace, with no accepted invalidation of
the key since. The tape means such a get to hit, and the key is gone by an eviction of the run's own fills. A
get of a new key and a get behind an invalidation of its key are misses that the tape means, and count in
none. The phase's line holds the count as unmeant_misses beside waits and record_waits. RECORD states under
full.population: objects, the population; load_evicted, the evictions of the load, which are above 0 at the
rule's largest population, since the plan's marks keep free some units of the payload that the rule's count
takes; unmeant_misses, each phase's count under its name; and fills_back, null where the run held no such
phase and else an object of order, the words by the tape's last use, of keys_no_later_row_names, of
evicted_behind, the evictions of the phases behind fills-back up to the next zeroing, and of holds: held
where the first count is above the second, and could not hold otherwise. measure-composed record prints the
member, and refuses a phase that states more unmeant misses than one in a hundred of its gets.
Where a phase of fills is asked, each tenure's plan holds rates.concurrency plus retired_units object slots
above the tape's keys, one for each fill in flight and one for each unit that a retired object can hold, and
the free-slot mark of its watermarks is one more than that count. With none asked the plan holds the tape's
keys and one free slot. Under KESTRIKE_CELL_TURN=plan the population's keys stand in the place of the tape's.
The input check refuses retired_units below rates.concurrency plus 1 times the units of the largest class,
and names that product. Under cell it plans the owner with the population, the open rows times rates.miss_share rounded
up, four times the rounded-up square root of the open rows and the spare slots, and refuses a file where the
watermarks or the attach charge refuse the plan of that count, with the largest count that the plan holds.
Its refusal of a population names the largest population that fits.
The member composition may hold a fifth key, young_keys, a count from 1 to sizes.population_objects: the
load's last keys, which a policy that evicts first in, first out evicts last, because they were filled last.
measure-composed tape then draws each open row of a loaded key and each saturation row from those keys alone,
and the check behind the tape refuses a tape with such a row of an older key. The input check refuses 0 and a
count above the population by the key's name. With no young_keys the tape's gets ask the whole population.
RECORD states young_keys, null for a file without the key, and loaded_misses, an object of one count for each
of steady and restart that the run held: the phase's gets of loaded keys that ended miss, which are its
misses beyond the gets of the tape's new keys. The run refuses nothing by that count.
cell-record holds the member full: drive, the serial and the namespace; boot; span_bytes; condition; marks;
settings, of ends, fills, fills_s, spare_slots, min_free_slots, retired_units, reserve_units, low_units and
attach_budget_bytes, and under KESTRIKE_CELL_TURN=plan also applied, the six members of the plan's watermarks
that each tenure's storage held in the place of the member's marks; commands, the read commands and the payload write commands of each phase under its
name; and under KESTRIKE_CELL_TURN=plan population, as stated above. The marks are the measuring cell's and not the product's, which keeps free every slot that its keys do
not take. measure-composed record prints a run's one record from the workload file, cell-samples,
cell-composed and cell-record.
Exit 0, 1 and 2 are the cell's measure command's; a cell-composed that is not published ends the run with exit 1.";

fn usage(why: &str) -> i32 {
    said(format_args!("composed measure: {why}\n{USAGE}"));
    2
}

pub(super) struct Checked {
    pub(super) inputs: Inputs,
    pub(super) composed: Composed,
    pub(super) plan: Plan,
    /// The planned owner's turn with the record's `turn` member, or `None` under the cell's turn.
    pub(super) turn: Option<(OwnerTurn, serde_json::Value)>,
    pub(super) compare: Compare,
    /// The turn and the pace of a run whose fills take their bodies in fragments.
    pub(super) arrival: Option<(arrival::Turn, u64)>,
    pub(super) end: End,
    pub(super) fills: Fills,
    pub(super) clock: Provider,
    pub(super) journal: Word,
    /// The plan's grant for the rates stated of the volume, `None` where none is stated.
    pub(super) rated: Option<binding::Rated>,
    executable_sha256: String,
    tools: Result<Tools, String>,
    pub(super) shape: Option<serde_json::Value>,
    cpus: Cpus,
    hugepages: Option<serde_json::Value>,
    targets: Option<Pinned>,
    workload: Pinned,
    pub(super) step: Option<Step>,
    limit_us: u64,
}

fn standing(path: &Path) -> &Path {
    let named = |level: &&Path| match (level.parent(), level.file_name()) {
        (Some(parent), Some(name)) => fs::symlink_metadata(parent.join(name)).is_ok(),
        _ => fs::symlink_metadata(level).is_ok(),
    };
    path.ancestors().find(named).unwrap_or(Path::new("/"))
}

fn located(path: &Path) -> std::io::Result<PathBuf> {
    let standing = standing(path);
    let below = path.strip_prefix(standing).unwrap_or(Path::new(""));
    Ok(fs::canonicalize(standing)?.join(below))
}

fn composed_at(state: &Path, path: &Path) -> bool {
    [COMPOSED.to_owned(), format!("{COMPOSED}.tmp")]
        .iter()
        .any(|name| crosses(&state.join(name), path).unwrap_or(true))
}

fn free_pages(count: &Path) -> Option<u64> {
    free_pages_of(Path::new("/sys"), count)
}

/// The function that answers a stated rate of a volume of `kind` for the composed command, and its name as RECORD states it under `volume_rates_by`. `Plan::starting` refuses every stated rate. The rates of an `ebs` volume size its command table, so `Plan::of`, which plans that table, answers for `ebs`, and RECORD names it so that a reader takes the grant as the plan's and not a start's. An owner's start answers for every other kind.
pub(super) fn granting(kind: &str) -> (Granted, &'static str) {
    match kind {
        "ebs" => (binding::granted_of, "Plan::of"),
        _ => (binding::granted, "Plan::starting"),
    }
}

fn granted(
    kind: &str,
    rates: Option<(u64, u64)>,
    limits: crate::storage::ReservationLimits,
) -> Result<Option<binding::Rated>, String> {
    granting(kind).0(kind, rates, limits)
}

pub(super) fn checked(var: Var<'_>) -> Result<Checked, String> {
    checked_over(var, binding::patch_sets(), granted)
}

/// The input check with `granted` as the function that answers a stated rate of the volume.
pub(super) fn checked_over(
    var: Var<'_>,
    sets: (Option<&str>, &str),
    granted: Granted,
) -> Result<Checked, String> {
    let cpus = cpus()?;
    startable(&cpus)?;
    let inputs = Inputs::read(var)?;
    let (compare, end, fills) = (Compare::named(var)?, End::named(var)?, Fills::named(var)?);
    let clock = Provider::named(var)?;
    let journal = Word::named(var)?.beside(clock == Provider::Segment)?;
    let (gets, filling) = (gets_named(var)?, fills_named(var)?);
    let bodies = arrival::Word::named(var)?;
    if inputs.class != "characterization" {
        if bodies == arrival::Word::Fragments {
            let (variable, word) = (arrival::Word::VARIABLE, bodies.word());
            return Err(Reader::refused(variable, word, arrival::SEALED));
        }
        if let Some(filling) = filling {
            return Err(Reader::refused(FILLS, &filling.word(), SEALED_FILLS));
        }
        if let Some(gets) = gets {
            return Err(Reader::refused(GETS, &gets.word(), SEALED_GETS));
        }
        if compare == Compare::Edges {
            return Err(Reader::refused(
                Compare::VARIABLE,
                compare.word(),
                SEALED_WHOLE,
            ));
        }
        if end == End::Saturation {
            return Err(Reader::refused(End::VARIABLE, "saturation", SEALED_FIVE));
        }
        if fills.any() {
            let asked = fills.words().join(",");
            return Err(Reader::refused(Fills::VARIABLE, &asked, SEALED_FIVE));
        }
    }
    patched(&inputs.class, sets)?;
    let upward = |part| part == std::path::Component::ParentDir;
    if inputs.state.components().any(upward) {
        return Err("KESTRIKE_CELL_STATE".to_owned());
    }
    let state = located(&inputs.state).map_err(|_| "KESTRIKE_CELL_STATE")?;
    let given = [
        ("WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("WORKLOAD", Some(&inputs.workload)),
        ("TOOLS", Some(&inputs.tools)),
        ("TOP", Some(&inputs.top)),
        ("TARGETS", inputs.targets.as_ref()),
        ("SHAPE", inputs.shape.as_ref()),
    ];
    for (name, path) in given {
        let kept =
            |path: &PathBuf| collides(&state, path).unwrap_or(true) || composed_at(&state, path);
        if path.is_some_and(kept) {
            return Err(format!("KESTRIKE_CELL_{name}"));
        }
    }
    if let Some(name) = [SAMPLES, RECORD, state::SCOPE, state::OWNER, RETIRING]
        .into_iter()
        .find(|name| state::staged(&state, name))
    {
        return Err(format!(
            "KESTRIKE_CELL_STATE: {name}.tmp: the staging name is occupied or unread"
        ));
    }
    let limit_us = clock_us()
        .and_then(|first| first.checked_add(inputs.limit_s.checked_mul(1_000_000)?))
        .ok_or("the clock")?;
    let bytes = regular(&inputs.workload).map_err(|_| "KESTRIKE_CELL_WORKLOAD")?;
    let mut composed =
        Composed::parse(&bytes).map_err(|error| format!("KESTRIKE_CELL_WORKLOAD: {error}"))?;
    if !composed.workload.seeds.contains(&inputs.seed) {
        return Err("KESTRIKE_CELL_SEED".to_owned());
    }
    let mut plan = (composed.workload).plan(&inputs.run, inputs.bytes, limit_us);
    plan.shape.cpus = Some(cpus);
    if inputs.bytes != composed.workload.volume_bytes() {
        return Err("KESTRIKE_CELL_BYTES".to_owned());
    }
    (plan.shape.prefix()).map_err(|error| format!("KESTRIKE_CELL_WORKLOAD: {error}"))?;
    let kind = composed.workload.kind.as_str();
    let rated = granted(
        kind,
        inputs.volume_rates,
        planning(binding::bounded_limits())?,
    )?;
    plan.shape.record = shaped(inputs.shape.as_deref(), kind, (clock, rated.as_ref()))?;
    journal_laid(journal, &mut plan, (kind, end))?;
    let turn = turn::named(var, (kind, &inputs.class), rated.as_ref())?;
    if let Some(turn) = &turn {
        let filled = |record: Record| record.filling(turn.puts);
        plan.shape.record = plan.shape.record.take().map(filled);
    }
    let read = inputs.shape.as_ref().and(plan.shape.record.as_ref());
    let shape = read.map(Record::json);
    if gets.is_some() || filling.is_some() {
        let counted = |asked: Option<Asked>, name, planned| {
            let count = asked.map(|asked: Asked| asked.count(name, planned));
            count.transpose().map(|count| count.map(Asked::Count))
        };
        let gets = counted(gets, GETS, binding::gets(kind, rated.as_ref())?)?;
        let filling = counted(filling, FILLS, binding::puts(kind, rated.as_ref())?)?;
        apart(&mut plan, (gets, filling), &inputs.class, (None, None))?;
        fills_held(&plan)?;
        plan.shape = plan.storing();
    }
    composed.turned(turn.is_some());
    composed.spared(fills, plan.shape.filling())?;
    composed.held(&plan)?;
    composed.planned(&plan)?;
    let spare = composed.member.spare_slots;
    let turn = (turn.map(|turn| turn::marked(&plan, turn, spare))).transpose()?;
    let planned = binding::arrival_turn(&composed.workload.kind, rated.as_ref())?;
    let arrival = arrival::asked(var, bodies, compare == Compare::Edges, planned)?;
    let tools = match Tools::pinned(&inputs.tools) {
        Ok(tools) => Ok(tools),
        Err(Unpinned::File) => return Err("KESTRIKE_CELL_TOOLS".to_owned()),
        Err(Unpinned::Image(refused)) => Err(refused),
    };
    let targets = (inputs.targets.as_deref())
        .map(|targets| regular(targets).and_then(|read| Pinned::of(&read)))
        .transpose()
        .map_err(|_| "KESTRIKE_CELL_TARGETS")?;
    let workload = Pinned::of(&bytes).map_err(|_| "KESTRIKE_CELL_WORKLOAD")?;
    let inputs = Inputs {
        workload: workload.path(),
        targets: targets.as_ref().map(Pinned::path),
        ..inputs
    };
    let executable_sha256 =
        built().map_err(|error| format!("the test executable: {:?}", error.kind()))?;
    let pools = Arena::Cell.pools(&plan.shape);
    let hugepages = hugepaged(inputs.hugepages, pools, free_pages)?;
    let step = inputs.step.map(taken).transpose()?;
    Ok(Checked {
        inputs,
        composed,
        plan,
        turn,
        compare,
        arrival,
        end,
        fills,
        clock,
        journal,
        rated,
        executable_sha256,
        tools,
        shape,
        cpus,
        hugepages,
        targets,
        workload,
        step,
        limit_us,
    })
}

impl<'a> Bench<'a> for Bound<'a, '_> {
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        self.sessions.admits(dir)
    }

    fn held(&self) -> Option<PathBuf> {
        self.sessions.held()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.stopped()?;
        let (lock, authorities) = self.sessions.lent();
        let mut rig = Spdk {
            lock,
            host: Host::system(),
            env: self.env,
            arena: self.arena,
            registration: None,
            authorities,
            pair: crate::storage::gate_fixture::own(),
            records: None,
            failed: None,
            closed: 0,
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            tick: self.tick,
            bounded: self.bounded,
            budget: self.budget,
            unstopped: false,
            io: None,
            started: std::mem::take(&mut self.started),
            limits: None,
        };
        let ended = run.stretch(&mut rig, stretch);
        self.unstopped = !rig.idle();
        let Spdk {
            authorities,
            io,
            started,
            ..
        } = rig;
        self.io = io.or(self.io.take());
        (self.sessions.drawn, self.started) = (authorities, started);
        ended
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.stopped()?;
        self.sessions.draw(opens)
    }
}

pub(super) fn retired(state: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{COMPOSED}: {:?}", error.kind());
    let Some(file) = state::unfollowed(state, COMPOSED).map_err(failed)? else {
        return state::sync_directory(state).map_err(failed);
    };
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(format!("{COMPOSED}: no regular file"));
    }
    match state::unlinked(state, COMPOSED, &file).map_err(failed)? {
        true => Ok(()),
        false => state::sync_directory(state).map_err(failed),
    }
}

pub(super) fn begun_composed(
    held: &Path,
    device: &Device,
    left: Option<String>,
) -> Result<(), (String, Standing)> {
    let began = begun(held, device, left);
    let standing = match device.step {
        Binding::Reuse => Standing::Unrestored,
        Binding::Bind => Standing::None,
        Binding::RemoveThenBind | Binding::Refuse => Standing::Stale,
    };
    let own = retired(held).map_err(|why| (format!("KESTRIKE_CELL_STATE: {why}"), standing));
    match (began, own) {
        (Err((why, standing)), Err((retirement, _))) => {
            Err((format!("{why}; {retirement}"), standing))
        }
        (began, own) => began.and(own),
    }
}

pub(super) fn tenured(composed: &Composed, plan: &Plan, tape: &Taped) -> Result<Plan, String> {
    tenured_to(composed, plan, tape, End::Refill)
}

pub(super) fn tenured_to(
    composed: &Composed,
    plan: &Plan,
    tape: &Taped,
    end: End,
) -> Result<Plan, String> {
    let plan = composed.sized_over(plan, tape, (FILE_LIMIT, end == End::Refill))?;
    composed.attached(&plan).map(|()| plan)
}

pub(super) fn captured_in(
    inputs: &Inputs,
    held: &std::io::Result<fs::File>,
    admitted: (u64, u64),
) -> Result<Inputs, String> {
    use std::os::unix::fs::MetadataExt;
    let unread = |kind| format!("KESTRIKE_CELL_STATE: the admitted directory is unread: {kind:?}");
    let dir = held.as_ref().map_err(|error| unread(error.kind()))?;
    let meta = dir.metadata().map_err(|error| unread(error.kind()))?;
    if (meta.dev(), meta.ino()) != admitted {
        return Err(
            "KESTRIKE_CELL_STATE: the held directory is another than the admitted one".to_owned(),
        );
    }
    Ok(Inputs {
        state: within(dir),
        ..inputs.clone()
    })
}

pub(super) fn of_run(tape: &Taped, composed: &Composed, seed: u64) -> Result<(), String> {
    let header = tape.header();
    let own = header.workload_sha256 == composed.sha256
        && header.kind == composed.workload.kind
        && header.seed == seed;
    match own {
        true => Ok(()),
        false => Err(format!(
            "the tape is of another workload, kind or seed: {header:?}"
        )),
    }
}

pub(super) fn taped(
    (inputs, tools): (&Inputs, &Tools),
    composed: &Composed,
    (clock, limit_us): Clock<'_>,
) -> Result<Taped, String> {
    let seed = inputs.seed.to_string();
    let words: [&OsStr; 6] = [
        "measure-composed".as_ref(),
        "tape".as_ref(),
        "--workload".as_ref(),
        inputs.workload.as_os_str(),
        "--seed".as_ref(),
        seed.as_ref(),
    ];
    let budget = composed.workload.tape_bytes();
    let capture: Clock<'_> = (&mut *clock, limit_us);
    let (code, text) = tool((inputs, tools), &words, (TAPE, budget), capture)?;
    if code != 0 {
        return Err(format!("measure-composed tape exited {code}"));
    }
    let rows = Some(composed.workload.tape_rows());
    let tape = Taped::timed(&text, rows, Some((&mut *clock, limit_us)))?;
    drop(text);
    of_run(&tape, composed, inputs.seed).map(|()| tape)
}

pub(super) fn published(held: &Path, text: &str) -> Result<Pinned, String> {
    let unpublished =
        |error: std::io::Error| format!("{COMPOSED} was not published: {:?}", error.kind());
    let copy = Pinned::of(text.as_bytes()).map_err(unpublished)?;
    match state::lodged_held(held, COMPOSED, text.as_bytes()) {
        Ok(true) => Ok(copy),
        Ok(false) => Err(format!(
            "{COMPOSED} was not published: an entry stands at its name"
        )),
        Err(state::Unlodged { linked, error }) => {
            if linked {
                let _ = state::remove_own(held, COMPOSED);
            }
            Err(unpublished(error))
        }
    }
}

pub(super) fn judged(
    (inputs, tools): (&Inputs, &Tools),
    kind: &str,
    (samples, composed): (&Path, &Path),
    clock: Clock<'_>,
) -> Result<Vec<String>, String> {
    let mut words: Vec<&OsStr> = vec![
        "measure-composed".as_ref(),
        "judge".as_ref(),
        "--workload".as_ref(),
        inputs.workload.as_os_str(),
        "--samples".as_ref(),
        samples.as_os_str(),
        "--composed".as_ref(),
        composed.as_os_str(),
    ];
    if let Some(targets) = &inputs.targets {
        words.extend(["--targets".as_ref(), targets.as_os_str()]);
    }
    let (code, text) = tool((inputs, tools), &words, (MEASURES, MEASURES_BYTES), clock)?;
    if code != 0 {
        return Err(format!("measure-composed judge exited {code}"));
    }
    let lines = relayed(&text, kind)?;
    match inputs.targets.is_none() && lines.is_empty() {
        true => Err("measure-composed judge printed no MEASURE line".to_owned()),
        false => Ok(lines),
    }
}

const FIGURES: [&str; 6] = [
    "pattern_bytes",
    "pattern_us",
    "hit_bytes",
    "compared_bytes",
    "span_us",
    "share_ppm",
];

pub(super) fn completed(ran: &phases::Ran, generator: &serde_json::Value) -> bool {
    let cut = ran.cut.is_some() || ran.drained_hit().is_some();
    let unsigned = |name: &&str| generator.get(*name).is_some_and(serde_json::Value::is_u64);
    let members = generator.as_object().map(serde_json::Map::len);
    let probed = members == Some(FIGURES.len()) && FIGURES.iter().all(unsigned);
    !cut && ran.samples.whole() && probed
}

/// `closed_for` appends the digest line to `text` only when `ran` contains a run that satisfies [`completed`].
pub(super) fn closed_for(
    text: &mut String,
    ran: Option<&phases::Ran>,
    generator: &serde_json::Value,
    samples_sha256: &str,
) -> Result<(), String> {
    let cut = !ran.is_some_and(|ran| completed(ran, generator));
    closing(text, samples_sha256, cut)
}

pub(super) const CONDITION: &str = "zeroed by the run and filled by its own load";
/// `loaded_misses` counts gets of loaded keys that returned `miss` in each `steady` or `restart` phase the run held.
pub(super) const LOADED_MISSES: &str = "loaded_misses";

/// `mixed` returns the record's `young_keys`, null for a file without the key, and its `loaded_misses`, one count for each phase of `missed`.
pub(super) fn mixed(young: Option<u64>, missed: &[(&'static str, u64)]) -> [serde_json::Value; 2] {
    let misses: serde_json::Map<String, serde_json::Value> = (missed.iter())
        .map(|&(phase, count)| (phase.to_owned(), count.into()))
        .collect();
    [serde_json::json!(young), misses.into()]
}
pub(super) const MARKS: &str = "the measuring cell's watermarks: one free slot and the spare slots of a phase of fills stay free, where the product keeps free every slot that its keys do not take";

pub(super) fn full(
    device: &Device,
    span_bytes: u64,
    (settings, commands): (Option<serde_json::Value>, Vec<(&'static str, [u64; 2])>),
) -> serde_json::Value {
    let commands: serde_json::Map<String, serde_json::Value> = (commands.into_iter())
        .map(|(phase, [reads, writes])| {
            let counts = serde_json::json!({"reads": reads, "writes": writes});
            (phase.to_owned(), counts)
        })
        .collect();
    serde_json::json!({
        "drive": {"serial": device.serial, "namespace": device.namespace},
        "boot": device.boot,
        "span_bytes": span_bytes,
        "condition": CONDITION,
        "marks": MARKS,
        "settings": settings,
        "commands": commands,
    })
}

fn measured(var: Var<'_>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let Checked {
        inputs,
        composed,
        plan,
        turn,
        compare,
        arrival,
        end,
        fills,
        clock,
        journal,
        rated,
        executable_sha256,
        tools,
        shape,
        cpus,
        hugepages,
        targets,
        workload,
        mut step,
        limit_us,
    } = match checked(var) {
        Ok(checked) => checked,
        Err(reason) => return usage(&reason),
    };
    let host = Host::system();
    if let Some(handed) = inputs.step {
        // SAFETY: the caller transfers sole ownership of both descriptors, and `checked` duplicated each while it was open.
        unsafe { handed_closed(handed) };
    }
    if own_euid() != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    let concurrency = plan.shape.concurrency;
    let late = Box::new(move || !inside(clock_us(), limit_us));
    let clocks = Clocks::under(clock, late).rated(rated);
    let kind_word = composed.workload.kind.as_str();
    let kind = |binder| binding::by_kind(var, kind_word, binder);
    let binder = match kind_gate(var, host, &inputs.state, kind_word, &kind) {
        Ok(binder) => binder,
        Err(status) => return status,
    };
    let manifest = Manifest::read(&inputs.wc_manifest, 0);
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    let (cycle, Admitted { device, lock, left }) = match admitted_alone(&inputs.base(), 0, |lock| {
        device_of(
            &inputs.base(),
            inputs.admitted_serial.as_deref(),
            &*binder,
            lock,
        )
    }) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    let began = begun_composed(&binding::held_state(&lock), &device, left);
    let claim = match Claim::of(&lock) {
        Ok(claim) => claim,
        Err(error) => {
            let unread = format!("its directory is unread: {:?}", error.kind());
            return usage(&format!("KESTRIKE_CELL_STATE: the owner lock: {unread}"));
        }
    };
    let held = fs::File::open(binding::held_state(&lock));
    let mut cycle = Some(cycle);
    let inputs = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs
    };
    let load = || {
        let source = Path::new(LOAD_SOURCE);
        load_of(source.parent()?, source)
    };
    let mut provenance = Provenance {
        executable_sha256: Some(executable_sha256),
        tools_sha256: (tools.as_ref().ok()).map(|tools| tools.sha256().to_owned()),
        workload_sha256: composed.sha256.clone(),
        wc_manifest_sha256: (manifest.as_ref().ok()).map(|manifest| manifest.sha256().to_owned()),
        samples_sha256: None,
        targets_sha256: targets.as_ref().map(|targets| targets.sha256().to_owned()),
        load_start: load(),
        load_end: None,
        limit_reached: false,
        teardown: None,
        unstopped: false,
        install_run: warm_cycle::install_run(),
        io: None,
        shape,
        cpus,
        generator: serde_json::Value::Null,
        hugepages,
    };
    let mut now = clock_us;
    let mut custody: Option<OwnerLock> = None;
    let mut third: Option<String> = None;
    let mut stated = (None, Vec::new());
    let mut missed = Vec::new();
    let mut population = None;
    let (mut pool_bytes, mut arrived) = (None, None);
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: unwound(&device, standing, &*binder, limit_us),
        teardown: None,
        unstopped: false,
        unproven: false,
    };
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match began
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let tools = runnable(&tools, device.step)?;
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let binding = bind(&device, manifest, &*binder, lock, clock, &inputs.base())?;
            Ok((binding, tools))
        }) {
        Ok((binding, tools)) => {
            let tape = captured_in(&inputs, &held, claim.dir())
                .and_then(|staging| taped((&staging, tools), &composed, (&mut now, limit_us)));
            let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));
            let ran = tape.map_err(Untenured::refused).and_then(|tape| {
                if !inside(now(), limit_us) {
                    let late = "the limit passed ahead of the first tenure".to_owned();
                    return Err(Untenured::refused(late));
                }
                let plan = tenured_to(&composed, &plan, &tape, end).map_err(Untenured::refused)?;
                if let Some((turn, _)) = turn.as_ref() {
                    turn::marked(&plan, *turn, composed.member.spare_slots)
                        .map_err(Untenured::refused)?;
                }
                let pool = pooled(compare, tape.header().seed, &plan, RUN_BYTES)
                    .map_err(Untenured::refused)?;
                pool_bytes = pool.as_ref().map(Pool::run_bytes);
                let stride = plan.shape.values().buffer_bytes as usize;
                let pool = arrival::over(pool, &plan.shape.classes, stride, arrival)
                    .map_err(Untenured::refused)?;
                let of = Tenures {
                    state: &inputs.state,
                    admitted: claim.dir(),
                    binding: &binding,
                    shape: &plan.shape,
                    scope: (&inputs.run, inputs.cycle),
                    limit_us: plan.limit_us,
                    boot: &device.boot,
                    binder: &*binder,
                };
                let generated = &mut provenance.generator;
                let run = |bench: &mut Bound<'_, '_>| {
                    drop(cycle.take());
                    let given = Given {
                        plan: &plan,
                        tape: &tape,
                        turn: turn.as_ref().map(|(turn, _)| *turn),
                        member: Some(composed.member),
                        fills,
                        end,
                        pool: pool.as_ref(),
                        clocks: Some(&clocks),
                    };
                    if rated.is_some() {
                        bench.bounded();
                    }
                    let ran = run::gated(bench, &inputs.state, &given, clock_us, step.as_mut());
                    let (buffer, seed) = (plan.shape.values().buffer_bytes, tape.header().seed);
                    let clock: Clock<'_> = (&mut clock_us, plan.limit_us);
                    *generated = match pool.as_ref() {
                        None => generator(&ran.cell.samples, buffer, seed, clock),
                        Some(_) => generator_timed(&ran.cell.samples),
                    };
                    ran
                };
                let last = |ran: &run::Ran| {
                    let sessions = ran.cell.opens.iter().filter_map(|open| open.session);
                    sessions.max()
                };
                let tenured = tenures(&of, &mut provenance.io, &mut custody, run, last);
                let laid = pool.as_ref().and_then(|pool| pool.arrival.as_ref());
                arrived = laid.map(Arrival::record);
                let (ran, stopped) = tenured?;
                third = ran.composed;
                stated = (ran.settings, ran.commands);
                missed = ran.missed;
                population = ran.population;
                Ok((ran.cell, stopped))
            });
            concluded(ran, || {
                release(&device.serial, Some(&binding), &*binder, || limit_us)
            })
        }
        Err((why, standing)) => unbound(why, standing),
    };
    drop(cycle);
    let mut ran = ran.map_err(|why| ended_behind(why, step.as_mut()));
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    let text = ran.as_mut().ok().map(|ran| ran.samples.taken_text());
    let (sealing, copy) = published_pinned(&inputs.state, &claim, &mut custody, text);
    provenance.samples_sha256 = copy.as_ref().ok().map(|copy| copy.sha256().to_owned());
    let lines = match (sealing.as_ref(), third.take(), &copy) {
        (Some(lock), Some(mut text), Ok(copy)) => {
            let uncut = ran.as_ref().ok();
            closed_for(&mut text, uncut, &provenance.generator, copy.sha256())
                .and_then(|()| published(&binding::held_state(lock), &text))
        }
        _ => Err(format!("{COMPOSED} was not published")),
    };
    let mismatched = ran.as_ref().map_or(0, |ran| ran.samples.mismatched());
    let ran: Result<phases::Ran, String> = ran.map(shed);
    provenance.load_end = load();
    provenance.limit_reached = !inside(clock_us(), limit_us);
    let kept = (copy.as_ref().map(drop).map_err(Clone::clone))
        .and_then(|()| lines.as_ref().map(drop).map_err(Clone::clone));
    let mut after = clock_us;
    let judge = || {
        let judge = || {
            clock_held(&inputs.class, clocks.word(), clocks.cause().as_deref())?;
            if end == End::Saturation {
                binding::state_held(sealing.as_ref(), &inputs.state)?;
                return short_held(mismatched);
            }
            let tools = tools.as_ref().map_err(Clone::clone)?;
            let samples = copy.as_ref().map_err(Clone::clone)?.path();
            let composed = lines.as_ref().map_err(Clone::clone)?.path();
            binding::state_held(sealing.as_ref(), &inputs.state)?;
            let files = (samples.as_path(), composed.as_path());
            let staging = captured_in(&inputs, &held, claim.dir())?;
            let lines = judged((&staging, tools), kind_word, files, (&mut now, limit_us))?;
            binding::state_held(sealing.as_ref(), &inputs.state)?;
            tools.unchanged((&mut now, limit_us)).map(|()| lines)
        };
        guarded(kept, judge, &mut after, limit_us)
    };
    let attached = Attached {
        compare: compare.word(),
        end,
        clock: clocks.word(),
        clock_cause: clocks.cause(),
        shape_selected: clocks.selected(),
        compared: clocks.compared(),
        notes: clocks.notes(),
        serving: rated.and_then(|_| binding::serving_member()),
        pool_bytes,
        concurrency: Some(concurrency),
        fills_in_flight: Some(concurrency),
        journal,
        bodies: (
            arrival.map_or(arrival::Word::Whole, |_| arrival::Word::Fragments),
            arrived,
        ),
        gets_in_flight: plan.shape.values().gets,
        recovery_share: plan.shape.recovery_share().ok(),
    };
    let mut ended = cell_ended(
        (&inputs, kind_word),
        ran.as_ref().map_err(Clone::clone),
        released,
        judge,
        provenance,
        attached,
    );
    ended.record["turn"] = turn::stated(turn.as_ref(), clocks.selected());
    if rated.is_some() {
        ended.record["volume_rates_by"] = granting(kind_word).1.into();
    }
    let [young, misses] = mixed(composed.young_keys(), &missed);
    (ended.record[YOUNG_KEYS], ended.record[LOADED_MISSES]) = (young, misses);
    ended.record["full"] = full(&device, inputs.bytes, stated);
    if turn.is_some() {
        ended.record["full"]["marks"] = turn::MARKS.into();
    }
    if let Some(population) = population {
        ended.record["full"]["population"] = population;
    }
    let locked = sealing.is_some();
    drop((copy, lines));
    let ended = busy_relayed(ended, ran.as_ref().ok());
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    let stopped_in = stopped_in(custody.as_ref(), &sealed_in.state);
    let hold = || {
        if unproven {
            let boot = || Some(device.boot.clone());
            mark_written(&stopped_in, boot, || std::thread::sleep(MARK_PAUSE));
        }
    };
    let exit = finished_held(&sealed_in, ended, locked, &mut Printed, hold);
    parted(sealing.or(custody), unstopped);
    drop((tools, targets, workload));
    exit
}

fn command(var: Var<'_>) -> i32 {
    let held = unsafe { HeldLog::begin() };
    let exit = queued(|| measured(var));
    drop(held);
    exit
}

#[test]
#[ignore = "needs a cell: root, a disposable device of the workload file's kind that is bound or bindable (an EBS volume, a local NVMe disk, an st1 volume or a directly attached HDD), a state directory of this cell alone, a composed workload file and the KESTRIKE_CELL_* variables of the composed measure's usage text"]
fn measure() {
    entered();
    let var = |name: &str| std::env::var_os(name);
    let _labelled = binding::labelled(&var);
    std::process::exit(command(&var));
}
