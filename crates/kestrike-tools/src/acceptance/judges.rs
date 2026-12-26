//! [`ExistingJudges`] derives each piece of acceptance evidence through the judge that owns it: a
//! lane through [`LaneAdapter::lane`], a package campaign through the recovery packages' judge, a
//! comparison campaign through the measurement frame's report and a sizing inputs file through the
//! sizing worksheet's evaluation.
//!
//! `package`, `comparison` and `sizing` each read the file their path names once, opened as given
//! against the working directory, and both the digest each passes and the document it parses come
//! from the bytes of that read. The manifest, its digest, the records and the worksheet's bytes are
//! the context's. Each owning judge runs against the documents the acceptance record was checked
//! with where the caller passes [`judge`](super::judge) the context it gave [`ExistingJudges::new`].
//! The adapters trust each path their caller names and read it with the caller's authority.

use super::{Context, Judges, LaneAdapter};
use crate::hit_gate::binding::{got, object, read_named, under, within};
use crate::hit_gate::{Lane, ObligationIds, Refusal, parse_unique};
use crate::json::{Object, Value};
use crate::measurement_frame::{self as mf, Sources};
use crate::python::hexdigest;
use crate::recovery_packages as rp;
use crate::sizing_worksheet::{self as sw, Constants};
use crate::text::{Text, text};

/// The judges of the acceptance receipt over the documents of one context.
///
/// [`judge`](super::judge) checks the acceptance record against the context it is passed, and these
/// judges derive the evidence from `ctx`, so the caller passes both the same `ctx`, with the `log`
/// that [`context`](super::context) returned beside it.
///
/// The caller keeps the conditions each owning judge states, [`LaneAdapter::lane`]'s among them.
/// [`mf::report`] and [`sw::evaluate`] start children: the root of `sources` is an absolute,
/// resolved path, the caller is each child's only waiter until it is reaped, `SIGCHLD` stays at its
/// default disposition or at a handler without `SA_NOCLDWAIT`, and `SIGPIPE` stays ignored until
/// the call returns. `sources` and `constants` serve every call and belong to one checkout's root,
/// and `constants` is fresh or bound to that root and to the blob limit of `sources`. The caller
/// keeps each `Ok` value within
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels: an owning judge writes values of the
/// documents it reads into its result, and [`Judges::comparison`] holds the report's receipt one
/// level below its result.
pub struct ExistingJudges<'j> {
    ctx: &'j Context,
    log: &'j Value,
    sources: &'j mut Sources,
    profile_lane: &'j Lane<'j>,
    adapter: LaneAdapter,
    digests: Digests,
    constants: &'j mut Constants,
    counts: &'j [&'j str],
}

/// The digests of the three owning judges and of the hit gate's judge, each the lowercase
/// hexadecimal SHA-256 text the caller gives, which the adapters pass on as text.
#[derive(Clone, Debug)]
pub struct Digests {
    /// The recovery packages' judge, which the package receipt writes as `judge_sha256`.
    pub packages: Text,
    /// The measurement frame's judge: the comparison receipt writes it as `judge_sha256`, and the
    /// sizing evaluation compares it with the `judge_sha256` of the receipt a sizing inputs file
    /// cites.
    pub frame: Text,
    /// The hit gate's judge: where a comparison campaign's `hit_gate` file is judged, the digest
    /// stands in the comparison receipt as `hit_gate.gate.judge_sha256` and is part of the bytes
    /// of the gate's whole receipt, which `hit_gate.receipt_sha256` digests.
    pub hit_gate: Text,
    /// The sizing worksheet's judge, which the sizing output writes as `judge_sha256`, apart from
    /// the context's `sizing_sha256`, the digest of the worksheet's bytes.
    pub worksheet: Text,
}

impl<'j> ExistingJudges<'j> {
    /// `new` holds the judges over `ctx` and the revision log `log`. `profile_lane` judges a
    /// profile's lane for the packages' judge and the frame's report. `new` sets the adapter's
    /// `pinned` to the context's `catalog_sha256` and `quint_sha256`, in that order.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is one input that an owning judge takes"
    )]
    pub fn new(
        ctx: &'j Context,
        log: &'j Value,
        sources: &'j mut Sources,
        profile_lane: &'j Lane<'j>,
        mut adapter: LaneAdapter,
        digests: Digests,
        constants: &'j mut Constants,
        counts: &'j [&'j str],
    ) -> Self {
        adapter.pinned = [
            Text::from(ctx.catalog_sha256.as_str()),
            Text::from(ctx.quint_sha256.as_str()),
        ];
        Self {
            ctx,
            log,
            sources,
            profile_lane,
            adapter,
            digests,
            constants,
            counts,
        }
    }
}

/// Each method's errors are the refusals and faults of its steps, in their order and as their
/// owners word them.
impl Judges for ExistingJudges<'_> {
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        self.adapter.lane(job, module, evidence, revision)
    }

    /// `package` reads `path` under `package campaign`, parses the bytes under `campaign <path>` and
    /// returns the receipt [`rp::judge`] gives for the campaign under the context's manifest.
    fn package(&mut self, path: &Text) -> Result<Value, Refusal> {
        let data = read(path, "package campaign")?;
        let campaign = parse_unique(&data, &text!("campaign ", path))?;
        let campaign_sha256 = Text::from(hexdigest(&data));
        drop(data);
        rp::judge(
            &self.ctx.document,
            &Text::from(self.ctx.manifest_sha256.as_str()),
            &campaign,
            self.profile_lane,
            Some(&campaign_sha256),
            &self.digests.packages,
        )
    }

    /// `comparison` reads `path` under `comparison campaign`, parses the bytes under
    /// `campaign <path>` and passes [`mf::report`] the campaign, the SHA-256 of the bytes and the
    /// ids of the context's catalog. It returns the object of `receipt`, the report's receipt, and
    /// `revision` and `patch`, the `commit` and `patch_sha256` of the campaign's `revision`, each
    /// `null` when that member is absent or the revision is absent or falsy. After [`mf::report`]
    /// returns a receipt, `comparison` faults if the campaign is a non-object or its revision is a
    /// truthy non-object. The ids are the catalog's text keys, which [`ObligationIds::of`] accepts.
    fn comparison(&mut self, path: &Text) -> Result<Value, Refusal> {
        compared(path, |campaign, campaign_sha256| {
            let ids: Vec<Value> = self
                .ctx
                .catalog
                .iter()
                .map(|(id, _)| Value::String(id.clone()))
                .collect();
            mf::report(
                self.sources,
                &self.ctx.records,
                self.log,
                campaign,
                campaign_sha256,
                &self.ctx.document,
                &Text::from(self.ctx.manifest_sha256.as_str()),
                &ObligationIds::of(&ids)?,
                self.profile_lane,
                mf::Judges {
                    frame: &self.digests.frame,
                    hit_gate: &self.digests.hit_gate,
                },
            )
        })
    }

    /// `sizing` reads `path` under `sizing inputs file`, parses the context's worksheet bytes under
    /// `sizing worksheet`, then the bytes read under the path alone, and returns the output
    /// [`sw::evaluate`] gives for them.
    fn sizing(&mut self, path: &Text) -> Result<Value, Refusal> {
        let raw = read(path, "sizing inputs file")?;
        let worksheet = parse_unique(&self.ctx.sizing, &Text::from("sizing worksheet"))?;
        let document = parse_unique(&raw, path)?;
        let inputs_sha256 = Text::from(hexdigest(&raw));
        drop(raw);
        sw::evaluate(
            &worksheet,
            &sw::input_lines(&self.ctx.sizing)?,
            &self.ctx.records,
            &document,
            &Text::from(self.ctx.sizing_sha256.as_str()),
            &inputs_sha256,
            &Text::from(self.ctx.manifest_sha256.as_str()),
            sw::Judges {
                frame: &self.digests.frame,
                worksheet: &self.digests.worksheet,
            },
            self.sources,
            self.constants,
            self.counts,
        )
    }
}

fn read(path: &Text, what: &str) -> Result<Vec<u8>, Refusal> {
    read_named(&Value::String(path.clone()), what)
}

/// `compared` reads `path` under `comparison campaign`, parses the bytes under `campaign <path>` and
/// passes the campaign and the SHA-256 of the bytes to `report`. It returns the object of
/// `receipt`, the receipt `report` gives, and `revision` and `patch`, the `commit` and
/// `patch_sha256` of the campaign's `revision`, each `null` where that member is absent or the
/// revision is absent or falsy.
///
/// # Errors
///
/// `compared` returns the refusal or fault of the read, the parse or `report` unchanged. Once
/// `report` returns a receipt, `compared` faults if the campaign is a non-object or its `revision`
/// is a truthy non-object.
fn compared(
    path: &Text,
    report: impl FnOnce(&Value, &Text) -> Result<Value, Refusal>,
) -> Result<Value, Refusal> {
    let data = read(path, "comparison campaign")?;
    let campaign = parse_unique(&data, &text!("campaign ", path))?;
    let campaign_sha256 = Text::from(hexdigest(&data));
    drop(data);
    let receipt = report(&campaign, &campaign_sha256)?;
    let revision = under(
        got(object(&campaign, "campaign")?, "revision"),
        "campaign.revision",
    )?;
    let mut comparison = Object::new();
    comparison.insert("receipt", receipt);
    comparison.insert("revision", within(revision, "commit").clone());
    comparison.insert("patch", within(revision, "patch_sha256").clone());
    Ok(Value::Object(comparison))
}

#[cfg(test)]
#[path = "judges_tests.rs"]
mod tests;
