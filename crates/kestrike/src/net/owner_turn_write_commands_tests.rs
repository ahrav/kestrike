//! The write command allowance: every owner turn submits at most `put.commands` write
//! commands, counted by the PUT report (`write_commands`) and by the volume's submitted writes
//! (`writes_submitted`).
//!
//! The property is the write-command part of the obligation record `owner-turns-stay-within-their-allowances`
//! in `verification/obligations.json`.
//!
//! Each test runs the net test scene of `net::put_tests` with injected PUT frames. Every `Owner::poll` from
//! the first BEGIN to the last RESULT is one scene turn, and `Run::turns` holds the rise of both counts over
//! each of them. The byte allowances stay at the scene's values, `put.command_bytes` 1 MiB and
//! `put.copy_bytes` 64 KiB, which cover every fragment a window grants. The reads that fetch the published
//! bytes poll the owner too; the counts must not rise over them. Client 0 reads. `Scene::frame` numbers the
//! frames it injects for a peer from the scene's own counter, which starts at that peer's client's sequence
//! number, and client 0's read right after a burst in which peer 0 uploaded reached no outcome in the read's
//! 4,000 turns. So after such a burst client 0 opens a new session before it reads, and the read completes;
//! the counts must not rise over the new session either.
//!
//! - `one_object_with_two_segments_waiting_submits_one_write_command_a_turn`: one upload of six fragments.
//!   Each window of four granted fragments, two write segments, arrives before one turn.
//! - `two_uploads_with_data_waiting_submit_one_write_command_a_turn`: an upload from each peer, four
//!   fragments each, so four segments of two uploads wait before one turn.
//! - `the_same_bursts_under_two_write_commands_reach_two_in_a_turn`: the sibling. The same steps with
//!   `put.commands` 2 pass, and some turn of each burst submits two write commands.
//!
//! The first two tests run their burst twice. The run under `put.commands` 2 is the premise: a turn that
//! submits at least two write commands shows that DATA of two segments waited before one turn and that no
//! other limit of the scene holds a turn to one command. The premise sets no upper limit. The run under
//! `put.commands` 1 is judged: no turn rises above one by either count, some turn reaches one, and every
//! object publishes and reads back exactly.
//!
//! The scenes return their observations in a `Run`, and the assertions run after the scene's fixtures are
//! gone, so a failure ends in a result line.

use super::fetch::Outcome;
use super::frame::{Header, Kind};
use super::geometry::FRAGMENT_LEN;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::PutConfig;
use super::put_tests::{Scene, prepare, request, scene_with};

/// One upload of a burst: the peer that sends it, the key's name and its length in fragments.
#[derive(Debug, Clone, Copy)]
struct Upload {
    peer: usize,
    name: u8,
    fragments: u32,
}

/// The client that reads the objects back.
const READER: usize = 0;

const ONE_OBJECT: [Upload; 1] = [Upload {
    peer: 1,
    name: 5,
    fragments: 6,
}];

const TWO_UPLOADS: [Upload; 2] = [
    Upload {
        peer: 1,
        name: 5,
        fragments: 4,
    },
    Upload {
        peer: 0,
        name: 6,
        fragments: 4,
    },
];

/// What one burst showed.
#[derive(Debug, Default)]
struct Run {
    /// The step that did not form, if any: the burst stopped there.
    stopped: Option<String>,
    /// For each turn from the first BEGIN to the last RESULT: the turn, the rise of the PUT report's
    /// `write_commands` and the rise of the volume's `writes_submitted`.
    turns: Vec<(u64, u64, u64)>,
    /// The most DATA fragments injected before one turn.
    waiting: u32,
    /// For each upload, whether a read after the burst completed with the uploaded bytes.
    exact: Vec<bool>,
    /// The rise of both counts over the reader's new session, if it opened one, and the reads, whose owner
    /// polls no turn of `turns` covers.
    unwatched: (u64, u64),
}

impl Run {
    #[unit_fixture]
    /// The largest rise of each count over one turn.
    fn peak(&self) -> (u64, u64) {
        self.turns
            .iter()
            .fold((0, 0), |peak, &(_, commands, submits)| {
                (peak.0.max(commands), peak.1.max(submits))
            })
    }
}

fn counts(scene: &Scene<'_, '_>) -> (u64, u64) {
    (
        scene.owner.put_report().write_commands,
        scene.owner.volume_report().writes_submitted,
    )
}

/// One owner turn, recorded with the rise of both counts over its poll.
fn turn(scene: &mut Scene<'_, '_>, run: &mut Run) {
    let before = counts(scene);
    let at = scene.turn;
    scene.turns(1);
    let after = counts(scene);
    run.turns.push((at, after.0 - before.0, after.1 - before.1));
}

#[unit_fixture]
/// Injects `header` from `peer` and turns the owner until it answers with a frame of `kind`.
fn answered(
    scene: &mut Scene<'_, '_>,
    run: &mut Run,
    peer: usize,
    header: &Header,
    kind: Kind,
) -> Option<Header> {
    scene.inject(peer, header);
    for _ in 0..8 {
        turn(scene, run);
        if let Some(reply) = scene
            .replies(peer)
            .into_iter()
            .find(|reply| reply.kind == kind)
        {
            return Some(reply);
        }
    }
    None
}

#[unit_fixture]
/// The burst of `uploads` under `put.commands` of `commands`: every upload begins and prepares, then each
/// turn receives every fragment the owner has granted so far, until every upload has its RESULT; then a read
/// of each object.
fn burst(commands: usize, uploads: &[Upload]) -> Run {
    let config = OwnerConfig {
        put: PutConfig {
            commands,
            ..OWNER.put
        },
        ..OWNER
    };
    let mut run = Run::default();
    scene_with(config, &PRINCIPALS, |mut scene| {
        let run = &mut run;
        let objects: Vec<Vec<u8>> = uploads
            .iter()
            .map(|upload| {
                payload(
                    upload.fragments as usize * FRAGMENT_LEN as usize,
                    u64::from(upload.name),
                )
            })
            .collect();
        // (serial, granted, sent, published) of each upload.
        let mut states = Vec::new();
        for (upload, object) in uploads.iter().zip(&objects) {
            let at = request(1, 1);
            let begin = scene.frame(upload.peer, Kind::PutBegin, at, upload.name, |_| {});
            let Some(authority) =
                answered(&mut scene, run, upload.peer, &begin, Kind::PutAuthority)
            else {
                run.stopped = Some(format!("no authority for {upload:?}"));
                return;
            };
            let ready = scene.frame(
                upload.peer,
                Kind::PutPrepare,
                at,
                upload.name,
                prepare(authority.allocation, object.len() as u32, 60_000),
            );
            let Some(ready) = answered(&mut scene, run, upload.peer, &ready, Kind::PutReady) else {
                run.stopped = Some(format!("no READY for {upload:?}"));
                return;
            };
            states.push((authority.allocation, ready.grant, 0u32, false));
        }
        for _ in 0..200 {
            let mut waiting = 0;
            for ((upload, object), state) in uploads.iter().zip(&objects).zip(&mut states) {
                while state.2 < state.1.min(upload.fragments) {
                    let (header, body) = scene.fragment_from(
                        upload.peer,
                        request(1, 1),
                        state.0,
                        upload.name,
                        object,
                        state.2,
                    );
                    scene.inject_edited(upload.peer, &header, &body, |_| {});
                    state.2 += 1;
                    waiting += 1;
                }
            }
            run.waiting = run.waiting.max(waiting);
            turn(&mut scene, run);
            for (upload, state) in uploads.iter().zip(&mut states) {
                for reply in scene.replies(upload.peer) {
                    match reply.kind {
                        Kind::PutReady | Kind::PutAck => state.1 = state.1.max(reply.grant),
                        Kind::PutResult => state.3 = true,
                        _ => {}
                    }
                }
            }
            if states.iter().all(|state| state.3) {
                break;
            }
        }
        if let Some(at) = states.iter().position(|state| !state.3) {
            run.stopped = Some(format!(
                "no RESULT for {:?} in 200 turns: {states:?}",
                uploads[at]
            ));
            return;
        }
        let before = counts(&scene);
        if uploads.iter().any(|upload| upload.peer == READER) {
            scene.open(READER);
        }
        for (upload, object) in uploads.iter().zip(&objects) {
            let (outcome, bytes) = scene.read(READER, upload.name, 0);
            run.exact
                .push(outcome == Some(Outcome::Complete) && bytes == *object);
        }
        let after = counts(&scene);
        run.unwatched = (after.0 - before.0, after.1 - before.1);
    });
    run
}

#[unit_fixture]
/// The premise of a judged burst: the same steps under two write commands form, and some turn submits at
/// least two by both counts. It sets no upper limit, which is the sibling's judgment.
fn two_segments_wait(uploads: &[Upload]) {
    let wide = burst(2, uploads);
    assert_eq!(
        wide.stopped, None,
        "premise, the burst under two write commands forms: {wide:?}"
    );
    let (commands, submits) = wide.peak();
    assert!(
        commands >= 2 && submits >= 2,
        "premise, DATA of two segments waits before one turn, so a turn with two write commands submits two: {wide:?}"
    );
}

#[unit_fixture]
/// The judgment of the write command allowance over the burst under one write command.
fn within_one_command(uploads: &[Upload]) {
    let run = burst(1, uploads);
    assert_eq!(
        run.stopped, None,
        "premise, the burst under one write command forms: {run:?}"
    );
    assert!(
        run.waiting >= 4,
        "premise, a window of four fragments arrived before one turn: {run:?}"
    );
    for &(turn, commands, submits) in &run.turns {
        assert!(
            commands <= 1,
            "turn {turn}: {commands} write commands above 1: {run:?}"
        );
        assert!(
            submits <= 1,
            "turn {turn}: {submits} submitted writes above 1: {run:?}"
        );
    }
    assert_eq!(
        run.peak(),
        (1, 1),
        "some turn spends the whole allowance by both counts: {run:?}"
    );
    assert_eq!(
        run.unwatched,
        (0, 0),
        "the polls after the burst submit no write command: {run:?}"
    );
    assert_eq!(
        run.exact,
        vec![true; uploads.len()],
        "every upload publishes its exact bytes: {run:?}"
    );
}

#[test]
fn one_object_with_two_segments_waiting_submits_one_write_command_a_turn() {
    two_segments_wait(&ONE_OBJECT);
    within_one_command(&ONE_OBJECT);
}

#[test]
fn two_uploads_with_data_waiting_submit_one_write_command_a_turn() {
    two_segments_wait(&TWO_UPLOADS);
    within_one_command(&TWO_UPLOADS);
}

#[test]
fn the_same_bursts_under_two_write_commands_reach_two_in_a_turn() {
    for uploads in [&ONE_OBJECT[..], &TWO_UPLOADS[..]] {
        let run = burst(2, uploads);
        assert_eq!(run.stopped, None, "the burst forms: {run:?}");
        for &(turn, commands, submits) in &run.turns {
            assert!(
                commands <= 2 && submits <= 2,
                "turn {turn}: {commands} write commands and {submits} submitted writes above 2: {run:?}"
            );
        }
        assert_eq!(
            run.peak(),
            (2, 2),
            "some turn spends both write commands: {run:?}"
        );
        assert_eq!(
            run.unwatched,
            (0, 0),
            "the polls after the burst submit no write command: {run:?}"
        );
        assert_eq!(
            run.exact,
            vec![true; uploads.len()],
            "every upload publishes its exact bytes: {run:?}"
        );
    }
}
