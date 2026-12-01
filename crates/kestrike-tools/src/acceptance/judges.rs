//! [`ExistingJudges`] derives each piece of acceptance evidence through the judge that owns it: a
//! lane through [`LaneAdapter::lane`], a package campaign through the recovery packages' judge, a
//! comparison campaign through the measurement frame's report and a sizing inputs file through the
//! sizing worksheet's evaluation.
//!
//! Each adapter reads the file its path names once, opened as given against the working directory,
//! and both the digest it passes and the document it parses come from the bytes of that read. The
//! manifest, its digest, the records and the worksheet's bytes are the context's, so each owning
//! judge runs against the documents the acceptance record was checked with. The adapters trust each
//! path their caller names and read it with the caller's authority.

use super::{Context, Judges, LaneAdapter};
use crate::hit_gate::binding::{got, object, read_named, under, within};
use crate::hit_gate::{Lane, ObligationIds, Refusal, parse};
use crate::json::{Object, Value};
use crate::measurement_frame::{self as mf, Sources};
use crate::python::hexdigest;
use crate::recovery_packages as rp;
use crate::sizing_worksheet::{self as sw, Constants};
use crate::text::{Text, text};

/// The judges of the acceptance receipt over the documents of one context.
///
/// The caller keeps the conditions each owning judge states, [`LaneAdapter::lane`]'s among them.
/// [`mf::report`] and [`sw::evaluate`] start children: the root of `sources` is an absolute,
/// resolved path, the caller is each child's only waiter until it is reaped, `SIGCHLD` stays at its
/// default disposition or at a handler without `SA_NOCLDWAIT`, and `SIGPIPE` stays ignored until
/// the call returns. `sources` and `constants` serve every call and belong to one checkout's root,
/// and `constants` is fresh or bound to that root. Each `Ok` value nests within
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels; [`Judges::comparison`] holds the report's
/// receipt one level below its result.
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

/// The digests of the recovery packages', the measurement frame's and the sizing worksheet's
/// judges, which their receipts and output write as given.
#[derive(Clone, Debug)]
pub struct Digests {
    pub packages: Text,
    pub frame: Text,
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
        let campaign = parse(&data, &text!("campaign ", path))?;
        rp::judge(
            &self.ctx.document,
            &Text::from(self.ctx.manifest_sha256.as_str()),
            &campaign,
            self.profile_lane,
            Some(&Text::from(hexdigest(&data))),
            &self.digests.packages,
        )
    }

    /// `comparison` is [`compared`] with the receipt [`mf::report`] gives, under the ids of the
    /// context's catalog.
    fn comparison(&mut self, path: &Text) -> Result<Value, Refusal> {
        let Self {
            ctx,
            log,
            sources,
            profile_lane,
            digests,
            ..
        } = self;
        compared(path, |campaign, campaign_sha256| {
            let ids: Vec<Value> = ctx
                .catalog
                .iter()
                .map(|(id, _)| Value::String(id.clone()))
                .collect();
            mf::report(
                sources,
                &ctx.records,
                log,
                campaign,
                campaign_sha256,
                &ctx.document,
                &Text::from(ctx.manifest_sha256.as_str()),
                &ObligationIds::of(&ids)?,
                *profile_lane,
                &digests.frame,
            )
        })
    }

    /// `sizing` reads `path` under `sizing inputs file`, parses the context's worksheet bytes under
    /// `sizing worksheet`, then the bytes read under the path alone, and returns the output
    /// [`sw::evaluate`] gives for them.
    fn sizing(&mut self, path: &Text) -> Result<Value, Refusal> {
        let raw = read(path, "sizing inputs file")?;
        let worksheet = parse(&self.ctx.sizing, &Text::from("sizing worksheet"))?;
        let document = parse(&raw, path)?;
        sw::evaluate(
            &worksheet,
            &self.ctx.records,
            &document,
            &Text::from(self.ctx.sizing_sha256.as_str()),
            &Text::from(hexdigest(&raw)),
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
/// revision is absent or not truthy.
///
/// # Errors
///
/// `compared` returns the refusal or fault of the read, the parse or `report` unchanged. Once
/// `report` returns a receipt, `compared` returns a fault for a campaign that is no object and for
/// a truthy revision that is no object.
fn compared(
    path: &Text,
    report: impl FnOnce(&Value, &Text) -> Result<Value, Refusal>,
) -> Result<Value, Refusal> {
    let data = read(path, "comparison campaign")?;
    let campaign = parse(&data, &text!("campaign ", path))?;
    let receipt = report(&campaign, &Text::from(hexdigest(&data)))?;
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
