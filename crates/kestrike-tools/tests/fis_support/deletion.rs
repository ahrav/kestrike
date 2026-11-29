//! The template's end behind an episode's run: [`Scene::behind`] runs the episode on the scene's
//! plane, gives the plane the replies a case builds from what the run recorded, and then calls one
//! phase of the template's end on the episode the run left. The replies of the template's calls
//! are built here, each naming its whole request.

use std::time::Duration;

use kestrike_tools::fis_controller::{Episode, Failure, Stopped, seconds};
use kestrike_tools::host_stop::{Disk, Record};
use kestrike_tools::json::{self, Text, Value};

use super::calls::Reply;
use super::case::Case;
use super::clock::nanoseconds;
use super::episode::{CREATED, STARTED, Scene, T0, create, describes, request, start, volume};
use super::plane::Plane;
use super::value;

/// What the run left: its section and the document its first creation carried, none where it sent
/// no creation.
pub(crate) struct Behind {
    pub(crate) section: json::Object,
    pub(crate) document: Option<Value>,
}

impl Behind {
    /// The section's member `key` as text.
    pub(crate) fn text(&self, key: &str) -> String {
        match self.section.get(key) {
            Some(Value::String(text)) => text.to_str().expect("UTF-8").to_owned(),
            other => panic!("{key} is a string, not {other:?}"),
        }
    }

    /// The template `EXT1` as a listing names it, with the tags of the creation's document.
    pub(crate) fn template(&self) -> Value {
        let tags = match &self.document {
            Some(Value::Object(document)) => document.get("tags").cloned(),
            _ => None,
        }
        .expect("the creation's document holds its tags");
        let mut template = json::Object::new();
        template.insert("id", Value::String(Text::from("EXT1")));
        template.insert("tags", tags);
        Value::Object(template)
    }

    /// The controller's experiment `EXP1` in `status`, tagged with the run's start token.
    pub(crate) fn own(&self, status: &str) -> Value {
        experiment("EXP1", status, &self.text("start_token"))
    }
}

/// What the phase left: the run's part, the phase's result, the section, the episode's template
/// and whether it holds the template as gone, and the clock's readings in seconds as the phase
/// began and ended.
pub(crate) struct Ended<T> {
    pub(crate) run: Behind,
    pub(crate) outcome: Result<T, Failure>,
    pub(crate) section: json::Object,
    pub(crate) template_id: Option<Text>,
    pub(crate) template_gone: bool,
    pub(crate) begun: f64,
    pub(crate) finished: f64,
}

impl<T> Ended<T> {
    /// The section's member `key`, none where absent.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.section.get(key)
    }

    /// The section's member `key` as text, which must stand.
    pub(crate) fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::String(text)) => text.to_str().expect("UTF-8").to_owned(),
            other => panic!("{key} is a string, not {other:?}"),
        }
    }

    /// The section's `verdict` and `first_failure`, the failure empty where null.
    pub(crate) fn verdict(&self) -> (String, String) {
        let failure = match self.get("first_failure") {
            Some(Value::String(text)) => text.to_str().expect("UTF-8").to_owned(),
            Some(Value::Null) => String::new(),
            other => panic!("first_failure is a string or null, not {other:?}"),
        };
        (self.text("verdict"), failure)
    }
}

impl Scene {
    /// Runs the episode, which must end with no error, holding a case where none is held, then gives the plane the replies
    /// `tail` builds from what the run left and calls `phase` on the episode. The run's deadline,
    /// which the run sets at the case's start, must lie past the phase's last reading, so it cuts
    /// no call or sleep of the phase.
    pub(crate) fn behind<T>(
        &mut self,
        tail: impl FnOnce(&Behind) -> Vec<Reply>,
        phase: impl FnOnce(
            &mut Episode<'_, Case>,
            &mut Plane,
            &mut Record<'_>,
            &Behind,
        ) -> Result<T, Failure>,
    ) -> Ended<T> {
        if self.plane.starts.left() == 0 && !self.held {
            self.case();
        }
        self.with_episode(|episode, plane, record| {
            let episode = episode.expect("the episode is built");
            let stopped: Option<Stopped> = episode.run(plane, &Disk, record).err();
            assert_eq!(stopped, None, "the run ends with no error");
            let document = plane
                .calls
                .log
                .iter()
                .find(|call| call.words[1] == "create-experiment-template")
                .map(|call| {
                    let at = call
                        .words
                        .iter()
                        .position(|word| word == "--cli-input-json")
                        .expect("the creation carries its document");
                    value(call.words[at + 1].to_str().expect("UTF-8"))
                });
            let run = Behind {
                section: section(episode),
                document,
            };
            plane.calls.then(tail(&run));
            let begun = seconds(plane.clock.now());
            let outcome = phase(episode, plane, record, &run);
            let finished = seconds(plane.clock.now());
            let run_deadline = episode.deadlines().run();
            assert!(
                run_deadline.is_none_or(|deadline| deadline > finished),
                "the run's deadline {run_deadline:?} lies past the phase's end at {finished}"
            );
            Ended {
                run,
                outcome,
                section: section(episode),
                template_id: episode.template_id().cloned(),
                template_gone: episode.progress().template_gone,
                begun,
                finished,
            }
        })
    }

    /// [`Scene::deleted`] runs template deletion as the [`Scene::behind`] phase and requires a
    /// successful outcome.
    pub(crate) fn deleted(&mut self, tail: impl FnOnce(&Behind) -> Vec<Reply>) -> Ended<()> {
        let ended = self.behind(tail, |episode, plane, record, _| {
            episode.delete_template(plane, record)
        });
        ended.outcome.as_ref().expect("the deletion ends");
        ended
    }

    /// The limit in seconds of each call of `verb`, in order.
    pub(crate) fn limits(&self, verb: &str) -> Vec<f64> {
        self.plane
            .calls
            .log
            .iter()
            .filter(|call| call.words[1] == verb)
            .map(|call| call.limit.as_secs_f64())
            .collect()
    }

    /// Each call's words after the service and the verb up to the region, of the calls of `verb`.
    pub(crate) fn named(&self, verb: &str) -> Vec<Vec<String>> {
        self.plane
            .calls
            .log
            .iter()
            .filter(|call| call.words[1] == verb)
            .map(|call| {
                call.words[2..call.words.len() - 4]
                    .iter()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect()
            })
            .collect()
    }
}

fn section(episode: &Episode<'_, Case>) -> json::Object {
    let Value::Object(receipt) = episode.section().receipt() else {
        unreachable!("a receipt is an object");
    };
    let Some(Value::Object(section)) = receipt.get("fis") else {
        unreachable!("a receipt holds its section");
    };
    section.clone()
}

/// The experiment `id` in `status`, tagged with the request `token`.
pub(crate) fn experiment(id: &str, status: &str, token: &str) -> Value {
    value(&format!(
        r#"{{"id": "{id}", "state": {{"status": "{status}"}}, "tags": {{"request": "{token}"}}}}"#
    ))
}

/// Another principal's live experiment `EXP0`.
pub(crate) fn foreign() -> Value {
    experiment("EXP0", "running", "another")
}

/// The reply `value`, or none, to the call of `words`, taking `takes`.
pub(crate) fn reply(words: &[&str], value: Option<Value>, takes: f64) -> Reply {
    Reply {
        request: request(words),
        value,
        takes: Duration::from_nanos(nanoseconds(takes)),
        teardown: Duration::ZERO,
    }
}

/// The reply `value`, or none, to a listing of templates, taking `takes`.
pub(crate) fn templates(value: Option<Value>, takes: f64) -> Reply {
    reply(&["fis", "list-experiment-templates"], value, takes)
}

/// A listing of templates that names `templates`, with `extra` members over it.
pub(crate) fn listing(templates: &[Value], extra: &str) -> Value {
    let mut listing = value(extra);
    let Value::Object(members) = &mut listing else {
        panic!("the extra members are an object");
    };
    members.insert("experimentTemplates", Value::Array(templates.to_vec()));
    listing
}

/// The reply `value`, or none, to the deletion of `EXT1`, taking `takes`.
pub(crate) fn delete(value: Option<&str>, takes: f64) -> Reply {
    reply(
        &["fis", "delete-experiment-template", "--id", "EXT1"],
        value.map(super::value),
        takes,
    )
}

/// The deletion's acknowledgement.
pub(crate) const DELETED: &str = r#"{"experimentTemplate": {"id": "EXT1"}}"#;

/// The reply `value`, or none, to a page of `EXT1`'s experiments that continues from `resume`,
/// taking `takes`.
pub(crate) fn page(resume: Option<(&str, &str)>, value: Option<Value>, takes: f64) -> Reply {
    let mut words = vec![
        "fis",
        "list-experiments",
        "--experiment-template-id",
        "EXT1",
    ];
    if let Some((flag, token)) = resume {
        words.extend([flag, token]);
    }
    reply(&words, value, takes)
}

/// A page that names `experiments`, with `extra` members over it.
pub(crate) fn experiments(experiments: &[Value], extra: &str) -> Value {
    let mut page = value(extra);
    let Value::Object(members) = &mut page else {
        panic!("the extra members are an object");
    };
    members.insert("experiments", Value::Array(experiments.to_vec()));
    page
}

/// The reply `value`, or none, to a stop of the experiment `id`.
pub(crate) fn stop(id: &str, value: Option<&str>) -> Reply {
    reply(
        &["fis", "stop-experiment", "--id", id],
        value.map(super::value),
        0.0,
    )
}

/// Each word of `words` as an owned string.
pub(crate) fn owned(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The words of the stop of `id` as [`Scene::named`] shows them.
pub(crate) fn stopped(id: &str) -> Vec<String> {
    owned(&["--id", id])
}

/// `started` configures `scene` for an acknowledged start after creation.
pub(crate) fn started(scene: &mut Scene) {
    run_to(scene, start(Some(STARTED), 0.0));
}

/// `lost_start` configures `scene` for a start whose reply is lost after creation.
pub(crate) fn lost_start(scene: &mut Scene) {
    run_to(scene, start(None, 5.0));
}

fn run_to(scene: &mut Scene, start: Reply) {
    let eligible = volume(&[]);
    scene.replies(vec![
        describes(&eligible),
        describes(&eligible),
        create(Some(CREATED), 0.0),
        describes(&eligible),
        start,
    ]);
    scene.ready_at(T0 + 0.01, 1);
}
