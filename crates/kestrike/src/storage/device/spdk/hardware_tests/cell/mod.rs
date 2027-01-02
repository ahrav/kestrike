//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

/// Opens a tenure over a simulated drive for `$classes` and runs `$body` with a `Local` over it whose pool carries an arrival of `$turn` and `$us`. The cases of `arrival_tests.rs` call it, and each name of its body is read where it is called. It stands here because that file stands whole inside the head form's macro, and no macro is defined among the tokens of a call.
#[cfg(test)]
macro_rules! over {
    ($classes:expr, $turn:expr, $us:expr, |$ops:ident, $pool:ident| $body:block) => {
        over!(
            $classes,
            $turn,
            $us,
            (BUFFER_BYTES, false, None),
            |$ops, $pool, _control| $body
        )
    };
    ($classes:expr, $turn:expr, $us:expr, ($buffer:expr, $unlisted:expr, $recovery:expr), |$ops:ident, $pool:ident, $control:ident| $body:block) => {{
        let scratch = Scratch::new();
        let shape = shape($classes, $buffer);
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape.bytes);
        rig.unlisted = $unlisted;
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let $control = rig.control().cloned().expect("an attached drive");
        let $pool = pool($classes, $turn, $us);
        let mut $ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
        $ops.pool = Some(&$pool);
        $ops.lay(&arena, $recovery).unwrap();
        let out = $body;
        drop($ops);
        stop(&mut rig, tenure).unwrap();
        out
    }};
}

pub(super) mod ahead;
pub(super) mod arrival;
#[cfg(test)]
mod arrival_tests;
pub(super) mod binding;
#[cfg(test)]
mod binding_tests;
pub(super) mod boundary;
#[cfg(test)]
mod boundary_tests;
pub(super) mod cap;
#[cfg(test)]
mod cap_tests;
pub(super) mod channel;
#[cfg(test)]
mod channel_tests;
pub(super) mod clocked;
#[cfg(test)]
mod clocked_tests;
pub(super) mod commands;
#[cfg(test)]
mod commands_tests;
pub(super) mod composition;
#[cfg(test)]
mod composition_tests;
pub(super) mod counted;
pub(super) mod device;
#[cfg(test)]
mod device_tests;
pub(super) mod exercise;
#[cfg(test)]
mod exercise_tests;
pub(super) mod extend;
#[cfg(test)]
mod extend_tests;
pub(super) mod holds;
#[cfg(test)]
mod holds_tests;
pub(super) mod hosted;
#[cfg(test)]
mod hosted_tests;
pub(super) mod inputs;
#[cfg(test)]
mod inputs_tests;
pub(super) mod journal;
#[cfg(test)]
mod journal_tests;
pub(super) mod json;
pub(super) mod ledger;
#[cfg(test)]
mod ledger_tests;
#[cfg(any(test, kestrike_lab))]
pub(super) mod lent;
pub(super) mod loads;
pub(super) mod loads_tape;
#[cfg(test)]
mod loads_tape_tests;
#[cfg(test)]
mod loads_tests;
pub(super) mod measure;
#[cfg(test)]
mod measure_steps_tests;
#[cfg(test)]
pub(super) mod measure_tests;
#[cfg(test)]
pub(super) mod medium;
pub(super) mod memory;
#[cfg(test)]
mod memory_tests;
pub(super) mod merge;
#[cfg(test)]
mod merge_tests;
pub(super) mod ops;
pub(super) mod owner;
#[cfg(test)]
mod owner_tests;
#[cfg(any(test, kestrike_lab))]
pub(super) mod owners;
#[cfg(test)]
mod owners_tests;
pub(super) mod pattern;
pub(super) mod peer;
#[cfg(test)]
mod peer_tests;
pub(super) mod phases;
#[cfg(test)]
mod phases_tests;
#[cfg(test)]
mod plan_tests;
pub(super) mod record;
pub(super) mod replace;
#[cfg(test)]
mod replace_tests;
pub(super) mod returned;
#[cfg(test)]
mod returned_tests;
pub(super) mod rules;
#[cfg(test)]
mod rules_tests;
pub(super) mod said;
pub(super) mod samples;
pub(super) mod seconds;
#[cfg(test)]
mod seconds_tests;
pub(super) mod shape;
#[cfg(test)]
mod shape_tests;
pub(super) mod shipped;
#[cfg(test)]
mod shipped_ebs_tests;
#[cfg(test)]
mod shipped_hdd_tests;
#[cfg(test)]
mod shipped_tests;
#[cfg(test)]
pub(super) mod sim;
pub(super) mod state;
#[cfg(test)]
mod state_tests;
pub(super) mod subcommands;
#[cfg(test)]
mod subcommands_tests;
pub(super) mod tape;
#[cfg(test)]
mod tape_tests;
pub(super) mod timed;
#[cfg(test)]
mod timed_tests;
pub(super) mod tools;
#[cfg(test)]
mod tools_tests;
pub(super) mod units;
#[cfg(test)]
mod units_tests;
#[cfg(test)]
mod volumes_tests;
pub(super) mod workload;
#[cfg(test)]
mod workload_tests;
