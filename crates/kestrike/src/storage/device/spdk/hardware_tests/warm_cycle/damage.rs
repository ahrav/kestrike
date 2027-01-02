//! The load over a unit damaged at rest, on the bound volume through the SPDK driver: the order of the rows, and the
//! three runs of [`RUNS`](crate::storage::warm_cycle::damage::RUNS). `storage::warm_cycle::damage` holds the cycles,
//! the damage and what each load owes; the rig of the package cases beside this module runs them.
//!
//! Each case is one unbroken series in a process of its own, as root, and ends at the first cycle that fails:
//!
//! ```text
//! sudo KESTRIKE_MAPPINGS=/var/lib/kestrike/mappings \
//!     target/debug/deps/kestrike-<hash> --ignored --exact \
//!     storage::device::spdk::hardware_tests::warm_cycle::damage::the_rows_of_each_seed_stand_in_the_fixed_order_on_the_volume \
//!     --test-threads=1 --nocapture
//! ```
//!
//! and likewise for the three runs, in their order. The case of the rows goes first: it shows that the rows stand in the
//! order that run 2 takes as an input, and its 25 attaches are the first look at how many one process can make. The runs
//! make 112, 187 and 94.
//!
//! # The bytes that a run writes
//!
//! A run destroys what stood in the volume's first 430,080 bytes, the whole geometry of the cycle's storage: a metadata
//! prefix of 163,840 bytes and a payload of 266,240. The case of the rows and run 2 write from byte 0 up to byte
//! 385,024, runs 1 and 3 from byte 0 up to byte 311,296. The damaged unit, which a control writes back unchanged,
//! starts at byte 73,728 in run 1, at 40,960 or 45,056 in run 2 and at 77,824 in run 3.
//!
//! The runs leave the registration of the fixture's pair and its reservation on the volume. Every run on one volume
//! uses one state directory, whose soak store gives the sessions: a volume that carries a later session than the store
//! gives next, as one of another directory can, refuses the first tenure.
//!
//! # The driver at rest
//!
//! Tenure one ends by [`Fault::ControllerReset`], a close that returned every command and a proven disable.
//! [`Fault::ProcessDeath`] ends the process with its volume attached, so a command of that tenure could land behind the
//! damage. The driver at rest then attaches through [`Spdk::started`] as each tenure's does, by the same mappings record
//! and over the whole namespace, and [`AtRest::end`] stops and detaches it ahead of the next tenure's attach. The
//! process holds one controller at a time, and an attach beside another one is refused. No admission of the product
//! runs: each driver attaches past it, under the fixture's pair, and reads its canary ahead of every other read and
//! write.
//!
//! # A case that fails
//!
//! It prints no last line. Where a cycle breaks a rule, each driver was stopped and detached ahead of the judgement. A
//! failure inside a tenure or at rest drops its driver with no stop: the controller stays enabled and the arena
//! registered and mapped until the process ends, whose end proves no stop of a device on a host with no IOMMU. A stop
//! that stays unproven parks the process with its memory. Behind every failed case, reboot the host ahead of the next
//! bind, release or run there, and make the run again from its first cycle.

use super::*;
use crate::storage::warm_cycle::damage::{AtRest, Run};

#[path = "damage_tests.rs"]
mod tests;

impl<'a, 'l> AtRest<'a> for Spdk<'a, 'l> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.arena
    }

    fn table(&mut self) -> CommandTable<'a, Self::Disk> {
        let disk = self.started();
        rested(self.arena, disk)
    }

    fn poll(&mut self, table: &mut CommandTable<'a, Self::Disk>, out: &mut Vec<Terminal<'a>>) {
        table.poll(out);
    }

    fn end(&mut self, table: CommandTable<'a, Self::Disk>) {
        let disk = shut_table(table, self.arena);
        teardown(self.registration.take().expect("a registration"), disk);
    }

    fn admitted(&self) -> bool {
        self.admitted
    }
}

/// A command table over `disk`, a driver of the volume at rest.
fn rested<D: Disk>(arena: &BufferArena<TestPlatform>, disk: D) -> CommandTable<'_, D> {
    CommandTable::new(disk, arena, DEPTH, &mut EngineBudget::new(BUDGET))
        .map_err(|(error, _)| error)
        .expect("a command table over the volume at rest")
}

/// The authorities of `run`, in the order that its tenures take them: the next sessions of the soak store, which ascend
/// and lie above those of each earlier run of the state directory. They are drawn ahead of the first driver, since the
/// draw takes the owner lock that each driver borrows.
fn drawn(run: Run, lock: &mut OwnerLock) -> impl FnMut() -> ServingAuthority + use<> {
    let drawn: Vec<_> = (0..run.authorities())
        .map(|_| crate::soak::tenure_authority(lock))
        .collect();
    let mut drawn = drawn.into_iter();
    move || drawn.next().expect("an authority for each tenure")
}

/// Makes `run` on the bound volume.
fn on_the_volume(run: Run) {
    let (mut lock, env) = bound();
    let authorities = drawn(run, &mut lock);
    let arena = arena_on(TestPlatform::linux());
    let mut rig = Spdk::new(&lock, &env, &arena, Fault::ControllerReset);
    run.over(&mut rig, authorities, |line| eprintln!("{line}"));
    drop(rig);
    finish(env, arena);
}

/// The product's capture pass gives the rows of each of the twelve seeds in the fixed order, read back from the volume
/// with no damage behind it. The case goes ahead of the runs, and is the first look at 25 attaches in one process.
#[test]
#[ignore = "needs a disposable Multi-Attach io2 volume whose first 430,080 bytes the run overwrites, that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn the_rows_of_each_seed_stand_in_the_fixed_order_on_the_volume() {
    on_the_volume(Run::Rows);
}

/// Run 1, 25 cycles: a load whose journal below the certified end holds a damaged block refuses whole, and loads whole
/// once the block's bytes are back.
#[test]
#[ignore = "needs a disposable Multi-Attach io2 volume whose first 430,080 bytes the run overwrites, that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn run_1_refuses_each_load_over_a_damaged_block_below_the_certified_end_on_the_volume() {
    on_the_volume(Run::Arms(0));
}

/// Run 2, 50 cycles: a load over a damaged data unit installs every entry of the other unit but the covered object's,
/// and behind those cycles a load whose slot has no other data unit refuses whole.
#[test]
#[ignore = "needs a disposable Multi-Attach io2 volume whose first 430,080 bytes the run overwrites, that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn run_2_loses_the_rows_of_a_damaged_data_unit_or_the_load_with_its_only_one_on_the_volume() {
    on_the_volume(Run::Arms(1));
}

/// Run 3, 21 cycles: a load refuses whole over a damaged block at or above the certified end when a later command's
/// block behind it passes its checks, and loads whole once the block's bytes are back.
#[test]
#[ignore = "needs a disposable Multi-Attach io2 volume whose first 430,080 bytes the run overwrites, that scripts/bind-holders.sh showed no process holds and kestrike-bind then bound, named by KESTRIKE_MAPPINGS"]
fn run_3_refuses_each_load_over_a_damaged_block_ahead_of_a_later_command_on_the_volume() {
    on_the_volume(Run::Arms(2));
}
