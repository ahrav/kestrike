//! The observation on a pair of hosts: one disposable Multi-Attach io2 volume attached to two hosts, one of which
//! holds the volume's reservation and keeps reads and writes in flight while the other attaches its own
//! controller withheld, runs the owner stage's check and stops it.
//!
//! The two ignored cases are the two sides. Each runs alone in its process, as root on its host, over the volume
//! `KESTRIKE_MAPPINGS` names, and names no device by path. The variable names the mappings file of the binding's
//! state directory itself: a case refuses mappings that are not the ones its owner lock holds.
//!
//! ```text
//! sudo env KESTRIKE_MAPPINGS=/var/lib/kestrike/mappings KESTRIKE_PAIR_HOLDER_SECONDS=120 \
//!     target/debug/deps/kestrike-<hash> --ignored --exact \
//!     storage::device::spdk::hardware_tests::pair::holder::the_holder_keeps_checked_reads_and_writes_in_flight_and_prints_its_reservation_each_second \
//!     --test-threads=1 --nocapture 2> holder.err
//! sudo env KESTRIKE_MAPPINGS=/var/lib/kestrike/mappings KESTRIKE_PAIR_RUN=register \
//!     target/debug/deps/kestrike-<hash> --ignored --exact \
//!     storage::device::spdk::hardware_tests::pair::non_holder::the_non_holder_hands_the_library_no_command_its_run_does_not_name \
//!     --test-threads=1 --nocapture 2> non-holder.err
//! ```
//!
//! Every line goes to standard error as it is formed and opens with `holder` or `non-holder` and the line's
//! name. The first line of a run carries the wall clock in milliseconds since the Unix epoch, read ahead of the
//! environment's initialization, and the later lines that carry a time give the milliseconds since that reading.
//! Their sum places the lines of the two hosts on one axis to within the difference of the hosts' wall clocks,
//! which no line bounds. A run writes a line for every command that ends, so its standard error goes to a file;
//! a line whose write fails is counted, and fails the case behind its detach.
//!
//! - [`holder`] registers, acquires and takes a Report, keeps checked reads and writes in flight for the seconds
//!   `KESTRIKE_PAIR_HOLDER_SECONDS` gives, from 1 to 3600, and prints each command's end, and once a second the
//!   ends, the longest time that passed without one, what its driver recorded and the rows of a Report.
//! - [`non_holder`] runs the one run `KESTRIKE_PAIR_RUN` names. `pending-stop` is the withheld attach, the
//!   check and the stop of the pending handle, as the owner's stage holds and stops it. `driver-stop` is the same
//!   attach and check with the driver made of the handle for its witness and its controller event, and the
//!   driver's stop. `pending-kill` and `driver-kill` wait behind the check, attached, for a kill of the process.
//!   `register` is no withheld run: it registers this host's pair, once, and stops. The run's driver stands on
//!   the counting seam ([`seam`]), and its first lines print what sysfs showed of the function ahead of the
//!   environment's initialization ([`found`]).
//!
//! The holder's case and the `register` run make a standing attach, which sets the recorded host identifier on
//! the controller; the controller keeps it across reconnects, so no qualification profile attaches the same
//! attachment in the same boot. A kill run's process dies with its controller enabled, which in no-IOMMU mode
//! leaves the controller's DMA unproven, so a kill run registers its arena only under an IOMMU and refuses a
//! no-IOMMU host before any controller is enabled. Every other run stops its controller before its process ends.
//! Where the non-holder's stop stays unproven its process waits with the controller and says so on a `held` line;
//! on a host with no IOMMU that process is not killed, and the host is contained first.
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
pub(in crate::storage::device::spdk) mod seam;
mod seam_tests;
mod station;

/// The bytes [`Unquiesced`] forms its reason in. The longest reason is 105 bytes: the registration's sentence
/// over a progress that is unproven, with every digit of its count and of its code. A case of the connect
/// module holds each kind of progress at its widest to this bound, under both sentences.
const UNQUIESCED: usize = 128;

/// The reason of a park behind a table that stayed unquiesced past its patience: whose table it is, the sentence
/// and the progress that the last quiesce returned. It is written as one part
/// ([`OnePart`](crate::bind::OnePart)), so each attempt of the park hands it to the stream whole, in one write
/// and with no request for memory.
pub(in crate::storage::device::spdk) struct Unquiesced(
    pub(in crate::storage::device::spdk) &'static str,
    pub(in crate::storage::device::spdk) crate::storage::QuiesceProgress,
);

impl std::fmt::Display for Unquiesced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(whose, progress) = self;
        std::fmt::Display::fmt(
            &crate::bind::OnePart::<UNQUIESCED, _>(format_args!(
                "{whose} table stayed unquiesced: {progress:?}"
            )),
            f,
        )
    }
}
