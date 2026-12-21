//! The observation on a pair of hosts: one disposable Multi-Attach io2 volume attached to two hosts, one of which
//! holds the volume's reservation and keeps reads and writes in flight while the other attaches its own
//! controller withheld, runs the owner stage's check and stops it.
//!
//! The two ignored cases are the two sides. Each runs alone in its process, as root on its host, over the volume
//! `KESTRIKE_MAPPINGS` names, and names no device by path:
//!
//! ```text
//! sudo env KESTRIKE_MAPPINGS=/var/lib/kestrike/mappings KESTRIKE_PAIR_HOLDER_SECONDS=120 \
//!     target/debug/deps/kestrike-<hash> --ignored --exact \
//!     storage::device::spdk::hardware_tests::pair::holder::the_holder_keeps_checked_reads_and_writes_in_flight_and_prints_its_reservation_each_second \
//!     --test-threads=1 --nocapture
//! sudo env KESTRIKE_MAPPINGS=/var/lib/kestrike/mappings KESTRIKE_PAIR_RUN=pending-stop \
//!     target/debug/deps/kestrike-<hash> --ignored --exact \
//!     storage::device::spdk::hardware_tests::pair::non_holder::the_non_holder_hands_the_library_no_command_its_run_does_not_name \
//!     --test-threads=1 --nocapture
//! ```
//!
//! Every line goes to standard error as it is formed and opens with `holder` or `non-holder` and the line's
//! name. The first line of a run carries the wall clock in milliseconds since the Unix epoch, and the later
//! lines that carry a time give the milliseconds since the run's start, so the lines of the two hosts order by
//! the sum. A run writes a line for every command that ends, so its standard error goes to a file.
//!
//! - [`holder`] registers, acquires and takes a Report, keeps checked reads and writes in flight for the seconds
//!   `KESTRIKE_PAIR_HOLDER_SECONDS` gives, from 1 to 3600, and prints each command's end, and once a second the
//!   ends and the longest interval between two of them, what its driver recorded and the rows of a Report.
//! - [`non_holder`] runs the one run `KESTRIKE_PAIR_RUN` names. `pending-stop` is the withheld attach, the
//!   check and the stop of the pending handle, as the owner's stage holds and stops it. `driver-stop` is the same
//!   attach and check with the driver made of the handle for its witness and its controller event, and the
//!   driver's stop. `pending-kill` and `driver-kill` wait behind the check, attached, for a kill of the process.
//!   `register` is no withheld run: it registers this host's pair, once, and stops. The run's driver stands on
//!   the counting seam ([`seam`]), and its first lines print what sysfs showed of the function ahead of the
//!   environment's initialization ([`found`]).
//!
//! An input that is missing or wrong refuses ahead of the bound device ([`inputs`]). Each run is a function
//! generic over the native layer, so the cases beside each module hold every line's form and every refusal over
//! the scripted layer. No scripted case shows what a controller of the kind answers: that is the ignored cases'
//! to print on a pair of hosts.

mod command;
mod found;
mod found_tests;
mod holder;
mod holder_tests;
mod inputs;
mod lines;
mod non_holder;
mod non_holder_tests;
mod seam;
mod seam_tests;
mod station;
