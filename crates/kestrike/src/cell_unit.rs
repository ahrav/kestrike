#![allow(
    dead_code,
    unused_imports,
    unused_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the target compiles the fixtures of the other targets' unit tests without those tests, and unit tests can exercise host code outside the simulation harness"
)]

::core::include!("mod.rs");

#[macro_use]
extern crate unit_test_attribute;

macro_rules! library_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use library_unit_test;

macro_rules! net_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use net_unit_test;

macro_rules! failover_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use failover_unit_test;

macro_rules! storage_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use storage_unit_test;

/// The module path of the measurement cell's cases, as the harness lists it.
macro_rules! cell {
    ($($rest:literal),+) => {
        concat!("storage::device::spdk::hardware_tests::cell::", $($rest),+)
    };
}

/// The cases of this target that stay on the process's shared descriptor table and at the fixtures' spawn
/// gate, each by the name the harness lists it under. The first judges the gate: it holds the guard past a
/// child's limit on another thread. The next three judge the shared table against a thread that splits from
/// it, or start such a case in a child and read what it prints of the leader's table. The last four read a
/// sealed copy through the path `Pinned::path` gives a child, which names the copy in the leader's table.
pub(crate) const SHARED_TABLE: [&str; 8] = [
    cell!(
        "commands_tests::",
        "a_child_s_limit_counts_from_its_start_where_another_case_holds_the_spawn_guard_past_it"
    ),
    cell!(
        "device_tests::",
        "a_build_scratch_dropped_on_a_thread_with_a_descriptor_table_of_its_own_removes_its_tree_and_leaves_the_leader_s_directory"
    ),
    cell!(
        "device_tests::",
        "a_writer_through_with_state_on_each_side_of_a_split_descriptor_table_reaches_the_state_child"
    ),
    cell!(
        "owner_tests::",
        "a_store_cleanup_whose_starter_inherits_the_refusal_marker_ends_as_one_whose_starter_holds_none"
    ),
    cell!(
        "measure_steps_tests::",
        "the_judge_reads_the_sealed_copy_of_the_published_samples_whatever_stands_at_their_name"
    ),
    cell!(
        "measure_tests::",
        "a_targets_file_rewritten_inside_the_judge_s_child_leaves_the_judge_on_the_preflight_s_bytes"
    ),
    cell!(
        "measure_tests::",
        "the_judge_reads_the_targets_bytes_of_the_preflight_whatever_stands_at_the_path_behind_it"
    ),
    cell!(
        "tools_tests::",
        "a_targets_copy_that_a_step_refuses_or_that_holds_other_bytes_is_refused"
    ),
];

// A test of this target that is a plain function and stands outside `SHARED_TABLE` runs on a descriptor table
// of its own: its first statement is `bind::fixture::stand_apart_unless`, ahead of every open of its body, so
// its lock files stand in no table that another test's child copies, and it neither waits at the fixtures'
// spawn gate nor holds it. A test of another form (a return type, a qualifier) is kept as it is written and
// shares the process's table.
macro_rules! cell_unit_test {
    ($(#[$attribute:meta])* fn $name:ident() $body:block) => {
        #[::core::prelude::v1::test]
        $(#[$attribute])*
        fn $name() {
            $crate::bind::fixture::stand_apart_unless(
                concat!(module_path!(), "::", stringify!($name)),
                &$crate::SHARED_TABLE,
            );
            $body
        }
    };
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}
pub(crate) use cell_unit_test;

macro_rules! command_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}
pub(crate) use command_unit_test;
