//! What a round of the service does behind its survey. In a build without the lab cfg that is nothing: the
//! service plans, and this module compiles [`Plans`] alone beside the judgment of a start. Under the lab cfg the
//! module `lab` compiles as well, whose start carries each round's plan out.
//!
//! - ACT-SETTING: the service acts only where its configuration file holds the member [`SETTING`]. Without it
//!   the service plans, in every build. A build without the lab cfg refuses a file that holds the member, at
//!   each word that parses the file (`ConfigError::LabActs`), and compiles no function that takes a gate, a
//!   sender of a provider's writing call or a call of the zone loop's `actuate`.
//! - ACT-PREMISES: a start that holds the member acts only where four premises hold, which
//!   [`Premises::missing`] judges in one place: the build writes the loss fence's mark, the service has a source
//!   of host reports, it has a judgment over the words of the zone's hosts, and the assignment of its own host
//!   names the zone the configuration names. A start that lacks one prints every missing premise and plans,
//!   and its first round ends with the line of a round that is not carried out, which names the first of them:
//!   the missing mark, in a build that writes none. No build outside the kernel crate's tests writes it. The
//!   program reads the first from the kernel crate's own reading (`actuate::writes_fence_mark`) and the second
//!   and third from what it installs, so no member of the file, variable or argument states that one holds.
//! - ACT-BEHIND-SURVEY: each round hands the survey it made to [`Acts::act`] once, behind `ZoneLoop::tick` and
//!   ahead of the round's seal and publish, with the clock that gave the survey its `now_us` ([`Round`]). The
//!   round's status part is built from the survey alone, so a step's result reads in the next round's status.
//! - ZONE-WORDS: a start that acts judges the words of the hosts its directory lists ([`Words`]) at its first
//!   round and at each round whose directory is another than the one judged, ahead of that round's act. While a
//!   host's word does not hold the service carries nothing out and names the host and the cause; a round whose
//!   plan holds a step of a shard with a volume that no word names is not carried out, whole. The answer holds
//!   no age.
//! - OWN-HOST: the standby gate comes from the assignment of the host the service runs on (`lab::Own`). A
//!   directory that lists no host of that assignment's instance keeps the service from acting, and a round
//!   whose plan holds a step of a shard that the service's own host owns is not carried out, whole.
//! - NO-LOSS-FENCE: a round in which a listed shard holds a receipt of a later generation than its record, a
//!   replacement that has not ended, is not carried out, whole, and the effects of a round turn down the detach
//!   that the witness of a displaced instance asks for (`lab::Effects`, which states what neither rule reaches).
//! - SHARED-REACH: a round whose directory lists a disk, or one of whose listed shards has no record that was
//!   read and states a shared reach, is not carried out, whole.
//! - A round that one of these rules holds prints its first cause where it differs from the round before, writes
//!   no record and sends the provider nothing.

#[cfg(kestrike_lab)]
mod holder;
#[cfg(kestrike_lab)]
pub mod lab;
mod premises;
mod rounds;
mod start;

pub use premises::{Missing, Premises, Words};
pub use rounds::{Acts, Plans, Round};
pub use start::{LAB, SETTING, serve};
