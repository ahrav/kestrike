//! The cases of the three judgments of `check` behind an instant of the capture pass. One cycle on the store and device
//! doubles reaches `walk-done`, lands the fill of the last key there and is killed; its recovery serves each fill. The
//! cases then lay the records that another history would leave, since a cycle cannot be brought to most of them: an owner
//! states no wrong checkpoint, and the doubles lose no persisted removal.

use super::super::super::super::cell::rules::{OPENED_COLD, unwritten};
use super::super::super::instants::Flight;
use super::super::super::ordered::Passed;
use super::ordered::{killed_behind, leaving};
use super::*;

/// What the recovery of such a cycle shows a case: the owner's last record, the record of what loaded, and the next act
/// of the pattern behind the acts that landed, an invalidation that nobody sent.
struct Left<'c> {
    client: &'c Client<'c>,
    last: Record,
    loaded: Loaded,
    unsent: Act,
}

fn lodge(client: &Client<'_>, (kind, ordinal): (&str, u64), record: &impl serde::Serialize) {
    let name = record_name(kind, ordinal);
    state::publish(&client.exercise.base.state, &name, line(record).as_bytes()).unwrap();
}

impl Left<'_> {
    /// `check` over a connection that answers a miss to each read of `miss`, with what it left: `holds`, the reason of
    /// a failing `RESULT`, or `none` where it printed none, and its report.
    fn judged(&self, miss: Option<u64>) -> (String, Value) {
        let (exit, result, report) = check_with(self.client.exercise, miss, 2);
        let judged = match (&result, result["ok"].as_bool()) {
            (Value::Null, _) => "none".to_owned(),
            (_, Some(true)) => "holds".to_owned(),
            _ => result["reason_code"].as_str().unwrap().to_owned(),
        };
        assert_eq!(exit, i32::from(judged == "none"), "{report}");
        assert_eq!(
            report["no_result"].is_string(),
            judged == "none",
            "{report}"
        );
        (judged, report)
    }

    /// [`Left::judged`] with the owner's last record as `change` leaves it, which then stands again as it was.
    fn with(&self, change: impl FnOnce(&mut Record), miss: Option<u64>) -> (String, Value) {
        let mut record = self.last.clone();
        change(&mut record);
        lodge(self.client, ("instant", 1), &record);
        let judged = self.judged(miss);
        lodge(self.client, ("instant", 1), &self.last);
        judged
    }

    fn loading(&self, checkpoint: Option<Named>) -> String {
        let mut loaded = self.loaded.clone();
        loaded.checkpoint = checkpoint;
        lodge(self.client, (Loaded::KIND, 2), &loaded);
        let judged = self.judged(None).0;
        lodge(self.client, (Loaded::KIND, 2), &self.loaded);
        judged
    }

    fn pass(&self) -> Passing {
        passing(&self.last)
    }

    /// The checkpoint that an ordered pass behind the one ahead would commit.
    fn next(&self) -> Named {
        let ahead = self.pass().ahead.unwrap();
        named(
            ahead.slot ^ 1,
            ahead.session,
            ahead.capture + 1,
            ahead.units,
        )
    }

    /// The last record behind a release whose Publish committed [`Left::next`].
    fn released(&self) -> impl FnOnce(&mut Record) + use<> {
        let pass = Passing {
            stage: Some(Stage::Idle),
            published: Some(self.next()),
            ..self.pass()
        };
        move |record| record.pass = Some(pass)
    }
}

fn behind_a_mutation(judge: impl FnOnce(&Left<'_>) + Send) {
    let (cycle, given) = (Cycle::new(), leaving(Stage::WalkDone));
    killed_behind(
        &cycle,
        (&given, false),
        |client| {
            client.fill(&given);
            client.hold();
            let last = unwritten(client.acts, &client.ledger()).unwrap();
            let act = (last.op, last.key, last.version);
            let reply = client.sent(&mut client.remote(), act).unwrap();
            assert_eq!(reply.replied, Replied::Acked, "the fill of the last key");
            let (_, mut book) = Book::open(&client.exercise.base.state, &client.exercise.header())
                .unwrap()
                .unwrap();
            (book.append(last.op, last.key, last.version, reply.session)).unwrap();
            let begun = Reading::now();
            while client.ask(None).owed < KEYS {
                assert!(begun.elapsed() < SPAN, "the fill is owed");
            }
        },
        |client| {
            let (dir, base) = (client.exercise.base.state.as_path(), &client.exercise.base);
            let loaded: Option<Loaded> = recorded(dir, Loaded::KIND, 2, base).unwrap();
            let unsent = unwritten(client.acts, &client.ledger()).expect("an act left unsent");
            assert_eq!(unsent.op, Op::Invalidate, "premise: a removal is next");
            judge(&Left {
                client,
                last: Record::read(dir, base, 1).unwrap().unwrap(),
                loaded: loaded.unwrap(),
                unsent,
            });
        },
    );
}

/// The judges that it rejects: one that takes each warm load, one that takes the earlier checkpoint in both forms, and
/// one that reads an absent record as agreement.
#[test]
fn a_recovery_of_another_checkpoint_than_the_one_the_store_named_at_the_kill_fails_the_cycle() {
    behind_a_mutation(|left| {
        let (ahead, next) = (left.pass().ahead, left.next());
        let (judged, report) = left.judged(None);
        assert_eq!(judged, "holds", "{report}");
        let expected = json!({
            "word": "walk-done", "form": "held", "named": ahead, "loaded": ahead, "removal": null,
        });
        assert_eq!(report["pass"], expected);
        assert_eq!(left.loading(Some(next)), "check:checkpoint");
        assert_eq!(left.loading(None), "check:checkpoint", "a cold load");

        let (dir, base) = (
            left.client.exercise.base.state.as_path(),
            &left.client.exercise.base,
        );
        let entry = dir.join(record_name(Loaded::KIND, 2));
        std::fs::remove_file(&entry).unwrap();
        let (judged, report) = left.judged(None);
        assert_eq!(judged, "none");
        assert_eq!(report["no_result"], "no cell-loaded.2 stands");
        std::fs::write(&entry, "cut").unwrap();
        assert_eq!(left.judged(None).0, "none", "a record that does not read");
        std::fs::remove_file(&entry).unwrap();

        // Behind a release the store names the ordered pass's checkpoint.
        let held = Passed::of((dir, base, 1), &left.last).unwrap();
        held.published(dir).unwrap();
        lodge(left.client, (Loaded::KIND, 2), &left.loaded);
        assert_eq!(left.with(left.released(), None).0, "check:checkpoint");
        let mut newer = left.loaded.clone();
        newer.checkpoint = Some(next);
        lodge(left.client, (Loaded::KIND, 2), &newer);
        let (judged, report) = left.with(left.released(), None);
        assert_eq!(judged, "holds", "{report}");
        assert_eq!(report["pass"]["form"], "published");
        assert_eq!(
            left.judged(None).0,
            "check:checkpoint",
            "held: the one ahead"
        );
        lodge(left.client, (Loaded::KIND, 2), &left.loaded);

        let open = state::read(dir, &record_name("open", 2)).unwrap().unwrap();
        let mut cold: Value = serde_json::from_str(open.trim_end()).unwrap();
        (cold["open"], cold["reason_code"]) = ("cold".into(), OPENED_COLD.into());
        if cold.get("warm_reads_peak").is_some() {
            cold["warm_reads_peak"] = Value::Null;
        }
        let name = record_name("open", 2);
        state::publish(dir, &name, format!("{cold}\n").as_bytes()).unwrap();
        assert_eq!(
            left.judged(None).0,
            "check:checkpoint",
            "an open that is not warm"
        );
        state::publish(dir, &name, open.as_bytes()).unwrap();
    });
}

/// The judges that it rejects: one that reads `persisted: false` as above the prefix and passes the hit, one that
/// fails each miss of an owed fill, and one that excuses the key of the pattern's next act with no record of it.
#[test]
fn a_hit_of_a_persisted_removal_fails_and_one_that_no_record_places_has_no_result_and_a_miss_passes()
 {
    behind_a_mutation(|left| {
        let (key, version) = (left.unsent.key, left.unsent.version);
        let taken = |persisted: bool| {
            let removal = Removal {
                key,
                version,
                persisted,
            };
            move |record: &mut Record| record.pass.as_mut().unwrap().removal = Some(removal)
        };
        let stated = |persisted: bool, answer: &str| json!({"key": key, "version": version, "persisted": persisted, "answer": answer});
        let rows = [
            (true, None, "check:persisted-removal-served", "hit"),
            (false, None, "none", "hit"),
            (true, Some(key), "holds", "miss"),
            (false, Some(key), "holds", "miss"),
        ];
        for (persisted, miss, expected, answer) in rows {
            let (judged, report) = left.with(taken(persisted), miss);
            assert_eq!(judged, expected, "{report}");
            assert_eq!(report["pass"]["removal"], stated(persisted, answer));
        }
        assert_eq!(
            left.judged(Some(key)).0,
            "check:missed-fill",
            "no removal stands taken"
        );
        let owed = filled(&left.client.ledger());
        let (owed, _) = *owed.iter().find(|(filled, _)| *filled != key).unwrap();
        let (judged, report) = left.with(taken(false), Some(owed));
        assert_eq!(judged, "none", "{report}");
        let missed = left.judged(Some(owed)).0;
        assert_eq!(missed, "check:missed-fill", "an owed fill of another key");

        // A `reuse` reads the hit first and refills the key, so the scan behind it finds a fill of this tenure.
        let exercise = left.client.exercise;
        let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
        assert_eq!(reused, 0);
        let (judged, report) = left.with(taken(true), Some(key));
        assert_eq!(judged, "check:persisted-removal-served", "{report}");
    });
}

/// The judges that it rejects: one that takes an answer of any stage, one that takes a release on the last record's
/// word alone, one that reads past an act behind the record, and one that puts a rule of its own ahead of a hit with
/// other bytes.
#[test]
fn a_cycle_whose_records_do_not_show_the_hold_up_to_the_kill_has_no_result_and_a_changed_byte_still_fails()
 {
    behind_a_mutation(|left| {
        let (dir, base) = (
            left.client.exercise.base.state.as_path(),
            &left.client.exercise.base,
        );
        let none = |change: &dyn Fn(&mut Record), why: &str| {
            let (judged, report) = left.with(change, None);
            let told = report["no_result"].as_str().unwrap_or_default();
            assert_eq!(judged, "none", "{why}: {report}");
            assert!(told.contains(why), "{why}: {told}");
        };
        let staged = |stage: Option<Stage>| {
            move |record: &mut Record| record.pass.as_mut().unwrap().stage = stage
        };
        let unshown = "the record of start 1 does not show the pass at walk-done";
        for stage in [None, Some(Stage::Idle), Some(Stage::UnitsVerified)] {
            none(&staged(stage), unshown);
        }
        none(&|record| record.pass = None, unshown);
        let uncounted = |record: &mut Record| {
            (record.acked, record.owed) = (record.acked - 1, record.owed - 1);
        };
        none(&uncounted, "an act landed behind it");
        let flying = |record: &mut Record| {
            record.in_flight = Some(Flight {
                op: Op::Invalidate.word().to_owned(),
                key: left.unsent.key,
                version: left.unsent.version,
            });
        };
        none(&flying, "no record states how it ended");

        // A release that no record of the hold stands beside, or one of another hold.
        let released = |record: &mut Record| left.released()(record);
        none(&released, unshown);
        let held = Passed::of((dir, base, 1), &left.last).unwrap();
        let other = |pass: Passing| {
            let mut other = held.clone();
            other.pass = pass;
            other
        };
        let idle = Passing {
            stage: Some(Stage::Idle),
            ..left.pass()
        };
        let later = Passing {
            ahead: Some(left.next()),
            ..left.pass()
        };
        for pass in [idle, later] {
            other(pass).published(dir).unwrap();
            none(&released, "states another hold");
        }
        held.published(dir).unwrap();
        none(&staged(Some(Stage::Idle)), "states no Publish");
        std::fs::remove_file(dir.join(record_name(Passed::KIND, 1))).unwrap();
        std::fs::remove_file(dir.join(record_name("instant", 1))).unwrap();
        assert_eq!(left.judged(None).0, "none", "no record of the owner");

        let mut unstaged = left.last.clone();
        staged(None)(&mut unstaged);
        lodge(left.client, ("instant", 1), &unstaged);
        let other = filled(&left.client.ledger())[0].0;
        let changed = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss: None,
                other: Some(other),
                sent: None,
            })
        };
        let (exit, result, report) = check_over(left.client.exercise, changed, 2);
        assert_eq!(
            (exit, &result["reason_code"]),
            (0, &json!("check:1")),
            "{report}"
        );
    });
}
