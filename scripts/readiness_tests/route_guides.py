"""The route guides: the committed index, alarm catalog and guides, read as the operator reads them.

The cases hold every paging row to a procedure, each runbook header to its index entries and its paging
entry points, and each guide's counter rows to the deviation of its first step."""

from readiness_tests.support import *


class RouteGuides(unittest.TestCase):
    def test_every_committed_alarm_row_is_routed_and_every_paging_row_reaches_a_procedure(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(unrouted(catalog["rows"], entries, committed), [])
        guides = {f"RB-route-{route}": f"{rd.RUNBOOKS}RB-route-{route}.md" for route in catalog["routes"]}
        self.assertEqual({e["id"]: e["file"] for e in entries if e["kind"] == "investigation"}, guides)
        self.assertEqual([e["id"] for e in entries if e["kind"] != "investigation" and e["file"] in guides.values()],
                         [])
        self.assertTrue(any(r["severity"] == "page" and r["runbook"] in guides for r in catalog["rows"]))

    def test_each_committed_guide_declares_the_read_role_of_each_read_its_text_makes(self):
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        guides = [e["file"] for e in entries if e["kind"] == "investigation"]
        self.assertEqual({file: lacks for file in guides if (lacks := undeclared(committed(file)))}, {})
        self.assertTrue(any("(README.md#reading-a-store-record)" in committed(file).partition("### Step")[0]
                            for file in guides))
        table = ("| Required access | `{report_viewer}`; `{state_dir}`. |\n| `handoff-due` | ticket | x | "
                 "`entries.roll_due`, the shard record's standby | Observation |\n### Step G1\n")
        self.assertEqual(undeclared(table), ["{store_read_role}"])
        linked = table.replace("the shard record's standby", "[a record](README.md#reading-a-store-record)")
        self.assertEqual(undeclared(linked), ["{store_read_role}"])
        for spelled in ("(./README.md#reading-a-store-record)", "(<README.md#reading-a-store-record>)",
                        '(README.md#reading-a-store-record "a record")'):
            with self.subTest(spelled):
                self.assertEqual(undeclared(linked.replace("(README.md#reading-a-store-record)", spelled)),
                                 ["{store_read_role}"])
        self.assertEqual(undeclared(table.replace("`{state_dir}`.", "`{state_dir}`; `{store_read_role}`.")), [])
        self.assertEqual(undeclared(table.replace("`{report_viewer}`; ", "").replace("x", "`status.json`")
                                    .replace("### Step G1", "([a report](README.md#reading-a-host-report))")),
                         ["{store_read_role}", "{report_viewer}"])
        wrapped = table.replace("the shard record's standby |", "x |") + "It reads the shard record's\nstandby.\n"
        self.assertEqual(undeclared(wrapped), ["{store_read_role}"])
        for mark in ("`status.json`", "[the status](README.md#reading-the-reconciler-status)",
                     "the journal under `{state_dir}`"):
            status = table.replace("; `{state_dir}`", "").replace("the shard record's standby", mark)
            self.assertEqual(undeclared(status), ["{state_dir}"], mark)
            self.assertEqual(undeclared(status.replace("`{report_viewer}`.", "`{report_viewer}`; `{state_dir}`.")), [],
                             mark)
        for mark in ("`aws ec2 describe-volumes --volume-ids <volume>`", "`--profile {ec2_read_profile}`"):
            listed = table.replace("the shard record's standby", mark)
            self.assertEqual(undeclared(listed), ["{ec2_read_role}"], mark)
            self.assertEqual(undeclared(listed.replace("`{state_dir}`.", "`{state_dir}`; `{ec2_read_role}`.")), [],
                             mark)

    def test_the_committed_fire_drill_walks_no_runbook_and_lists_none(self):
        drill = package(LIVE["gamedays"], "GD-14")
        self.assertIn("the response of a person", drill["not_claimed"])
        self.assertEqual(drill["runbooks"], [])
        self.assertIn("links the runbook its catalog row names", " ".join(h["clause"] for h in drill["hypothesis"]))
        self.assertIn("every runbook a drilled alarm's catalog row names", " ".join(drill["prerequisites"]))

    def test_each_committed_guide_names_its_counter_rows_in_the_deviation_of_step_g1(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(still_counts(catalog["rows"], entries, committed), [])
        guides = {e["id"] for e in entries if e["kind"] == "investigation"}
        self.assertTrue(any(r["condition"]["op"] == "delta" and r["runbook"] in guides for r in catalog["rows"]))

    def test_a_guide_whose_step_g1_deviation_omits_a_counter_row_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-telemetry.md"
        entries = [{"id": "RB-route-telemetry", "file": guide, "kind": "investigation"},
                   {"id": "RB-attach-slots", "file": f"{rd.RUNBOOKS}RB-attach-slots.md", "kind": "procedure"}]
        rows = [{"id": a, "runbook": slug, "condition": {"op": op}} for a, slug, op in (
            ("report-forged", "RB-route-telemetry", "delta"), ("host-silent", "RB-route-telemetry", "positive"),
            ("attach-failed", "RB-attach-slots", "delta"))]
        steps = ("### Step G1: Read\n\n- **Effect:** READ-ONLY\n- **Deviation:** {}\n- **Evidence:** {}\n\n"
                 "### Step G2: Open\n\n- **Deviation:** {}\n")
        named = "the condition ended.\n  `report-forged`: a still count does not end it."
        self.assertEqual(still_counts(rows, entries, lambda path: steps.format(named, "the field", "none")), [])
        for text in (steps.format("the condition ended.", "`report-forged`", "none"),
                     steps.format("the condition ended.", "the field", "`report-forged`"),
                     steps.format("`report-forgeds`", "the field", "none"),
                     "### Step G1: Read\n\n- **Evidence:** the field\n\n### Step G2: Open\n\n- **Deviation:** "
                     "`report-forged`\n",
                     "`report-forged`\n"):
            self.assertEqual(still_counts(rows, entries, lambda path, t=text: t), [("report-forged", guide)], text)

    def test_each_committed_guide_reads_the_journal_first_for_a_row_on_the_reconcilers_store_alarm(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(journal_unread(catalog["rows"], entries, committed), [])
        guides = {e["id"] for e in entries if e["kind"] == "investigation"}
        judged = {r["id"] for r in catalog["rows"] if r["signal"] == STORE_ALARM and r["runbook"] in guides}
        self.assertLessEqual({"store-regression-reconciler", "store-instance-change-reconciler"}, judged)

    def test_a_guide_whose_row_on_the_reconcilers_store_alarm_reads_the_status_first_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-store.md"
        entries = [{"id": "RB-route-store", "file": guide, "kind": "investigation"},
                   {"id": "RB-store-degraded", "file": f"{rd.RUNBOOKS}RB-store-degraded.md", "kind": "procedure"}]
        rows = [{"id": a, "runbook": slug, "signal": signal} for a, slug, signal in (
            ("store-instance-change-reconciler", "RB-route-store", STORE_ALARM),
            ("store-instance-change", "RB-route-store", "entries.watermark"),
            ("store-unknown-rate-reconciler", "RB-store-degraded", STORE_ALARM))]
        line = "| `{}` | page | x | {} | [RB-store-degraded](RB-store-degraded.md#store-restore) |\n"
        host = line.format("store-instance-change", "`entries.watermark`")
        journal = "the journal's last `ClientWithdrawn` line, then `store_alarm`"
        named = line.format("store-instance-change-reconciler", journal)
        self.assertEqual(journal_unread(rows, entries, lambda path: named + host), [])
        # The status alone, the status ahead of the journal line, the journal line named in another cell, no line
        # and a line of another shape each leave the row's first read at a document that can hold the tick before.
        for text in (line.format("store-instance-change-reconciler", "`store_alarm`"),
                     line.format("store-instance-change-reconciler",
                                 "`store_alarm`, then the journal's last `ClientWithdrawn` line"),
                     line.format("store-instance-change-reconciler",
                                 "`status.json`, whose `store_alarm` the journal's last `ClientWithdrawn` line confirms"),
                     named.replace("| x |", f"| {journal} |").replace(f"| {journal} | [", "| `store_alarm` | ["),
                     "",
                     f"| `store-instance-change-reconciler` | page | {journal} |\n"):
            self.assertEqual(journal_unread(rows, entries, lambda path, t=text: t + host),
                             [("store-instance-change-reconciler", guide)], text)

    def test_each_committed_guide_reads_no_end_where_a_host_watermark_cause_reads_clear_again_or_left_the_report(
            self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(read_as_ended(catalog["rows"], entries, committed), [])
        guides = {e["id"] for e in entries if e["kind"] == "investigation"}
        judged = {(r["id"], cause) for r in catalog["rows"] if r["signal"] == WATERMARK and r["runbook"] in guides
                  for cause in r["condition"]["values"]}
        self.assertLessEqual({("store-regression", "regression"), ("store-regression", "checkpoint"),
                              ("store-regression", "log"), ("store-instance-change", "namespace")}, judged)

    def test_a_guide_whose_step_g1_deviation_reads_an_end_in_a_host_watermark_cause_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-store.md"
        entries = [{"id": "RB-route-store", "file": guide, "kind": "investigation"},
                   {"id": "RB-store-degraded", "file": f"{rd.RUNBOOKS}RB-store-degraded.md", "kind": "procedure"}]
        rows = [{"id": a, "runbook": slug, "signal": signal, "condition": {"op": "in", "values": values}}
                for a, slug, signal, values in (
                    ("store-regression", "RB-route-store", WATERMARK, ["regression", "checkpoint", "log"]),
                    ("store-instance-change", "RB-route-store", WATERMARK, ["namespace"]),
                    ("store-regression-reconciler", "RB-route-store", STORE_ALARM, ["withdrawn"]),
                    ("store-unknown-rate", "RB-store-degraded", WATERMARK, ["unknown"]))]
        steps = ("### Step G1: Read\n\n- **Effect:** READ-ONLY\n- **Deviation:** {}\n- **Evidence:** {}\n\n"
                 "### Step G2: Open\n\n- **Deviation:** {}\n")
        rule = ("the condition ended. That holds for neither `store-regression` nor `store-instance-change`: an "
                "entry that read `regression`, `checkpoint`, `namespace` or `log` and reads `clear` on a later "
                "report, or that a later report no longer holds, shows no end. Open the procedure.")

        def judged(deviation, evidence="the field", second="none"):
            return read_as_ended(rows, entries, lambda path: steps.format(deviation, evidence, second))

        regression, checkpoint, log = (("store-regression", cause, guide) for cause in rows[0]["condition"]["values"])
        namespace = ("store-instance-change", "namespace", guide)
        every = [regression, checkpoint, log, namespace]
        self.assertEqual(judged(rule), [])
        # The sentence wrapped over the field's lines reads as one.
        wrapped = rule.replace(" and reads `clear` on a later ", " and reads `clear` on a\n  later ")
        self.assertEqual(judged(wrapped), [])
        # Each cause left out of the sentence, and each row, is reported alone.
        for left_out, found in ((" `regression`,", [regression]), (" `checkpoint`,", [checkpoint]),
                                (" `namespace` or", [namespace]), ("or `log` ", [log]),
                                ("`store-regression` nor ", [regression, checkpoint, log]),
                                (" nor `store-instance-change`", [namespace])):
            with self.subTest(left_out=left_out):
                self.assertIn(left_out, rule)
                self.assertEqual(judged(rule.replace(left_out, "")), found)
        # A sentence that excepts `log` alone and names one row leaves the other three causes read as ended.
        self.assertEqual(judged("the condition ended; record it. One read is no end: `store-regression` on an entry "
                                "that read `log` and reads `clear` on a later report, or that a later report no "
                                "longer holds."), [regression, checkpoint, namespace])
        # Either later read alone, the two reads in two sentences, a longer id, the sentence in another field or
        # another step, and a guide with no step G1 each leave every cause read as ended.
        for text in (rule.replace(" and reads `clear` on a later report", ""),
                     rule.replace(", or that a later report no longer holds", ""),
                     rule.replace(", or that a later report no longer holds, shows no end.",
                                  " shows no end. The same holds for an entry, or that a later report no longer "
                                  "holds."),
                     "the condition ended."):
            with self.subTest(text=text):
                self.assertEqual(judged(text), every)
        self.assertEqual(judged(rule.replace("`regression`,", "`regressions`,")), [regression])
        self.assertEqual(judged("the condition ended.", evidence=rule), every)
        self.assertEqual(judged("the condition ended.", second=rule), every)
        self.assertEqual(read_as_ended(rows, entries, lambda path: f"- **Deviation:** {rule}\n"), every)

    def test_the_committed_store_guide_sends_each_host_watermark_cause_to_the_step_that_reads_the_store(self):
        # A host owner's client that withdrew ends with its incarnation under each of its four causes, and the next
        # incarnation's client starts admitted over the watermark log as it stands. So `clear` on a later report
        # and an entry that left the report show no repair, and step G1 sends each cause to the step that reads
        # the store: the restore section for a regression, a checkpoint and a namespace, step L1 for a log.
        step = STEP_G1.search(committed(f"{rd.RUNBOOKS}RB-route-store.md"))
        deviation = step and STEP_DEVIATION.search(step.group())
        assert deviation is not None
        text = " ".join(deviation.group(1).split())
        for mark in ("`client_withdrawn` in `host/duties.rs`", "`transfer_done` in `host/duties_roll.rs`"):
            with self.subTest("the code that ends the incarnation under each cause", mark=mark):
                self.assertIn(mark, text)
        with self.subTest("the code that starts the next client admitted"):
            self.assertIn("`Client::open` in `storage/store/client.rs`", text)
        for mark in ("`role` in `host/recover.rs`", "`Rerun` in `host/exit.rs`",
                     "its one status, `Starting`, holds no entry"):
            with self.subTest("a rerun that withdraws again at its role read leaves no entry", mark=mark):
                self.assertIn(mark, text)
        for mark in ("a later report holds no entry for the volume while each rerun ends so",
                     "an entry that reads `unavailable` and then `clear` once a rerun serves",
                     "Neither read shows a repair of the store or of the log"):
            with self.subTest("neither later read shows a repair", mark=mark):
                self.assertIn(mark, text)
        opened = {"store-restore": {"regression", "checkpoint", "namespace"}, "step-l1-read-the-withdrawal": {"log"}}
        for anchor, causes in opened.items():
            sent = [part for part in sentences(text) if ("RB-store-degraded.md", anchor) in GUIDE_LINK.findall(part)]
            with self.subTest("the step each cause opens", anchor=anchor):
                self.assertEqual([set(NAMED_ID.findall(part)) for part in sent], [causes])
        rows = {row["id"]: row for row in json.loads(committed(ALARMS))["rows"]}
        for alarm in ("store-regression", "store-instance-change"):
            with self.subTest("the row ends on a report that holds no entry", alarm=alarm):
                self.assertEqual((rows[alarm]["signal"], rows[alarm]["missing"]), (WATERMARK, "quiet"))
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/duties.rs", "StoreError::Regression(_)\n                | StoreError::Namespace\n"
                            "                | StoreError::Log\n                | StoreError::Withdrawn\n        );\n"
                            "    }\n    withdrawn\n}"),
                           ("host/duties_roll.rs", "StoreError::Log\n                | StoreError::Regression(_)\n"
                            "                | StoreError::Namespace\n                | StoreError::Withdrawn,\n"
                            "            ) => return Some(Exit::Rerun(Rerun::Withdrawn)),"),
                           ("storage/store/client.rs", "let mark = log.reload()?;\n        Ok(Self {\n"
                            "            store,\n            log,\n            mark,\n"
                            "            alarm: Alarm::Clear,"),
                           ("host/recover.rs", "let record = client.read::<ShardRecord>(Key::Shard(shard))?;\n"
                            "    let role = classify(holder, record.value(), volume.value());")):
            with self.subTest("the code the rule is written from", path=path, code=code):
                self.assertEqual((host / path).read_text(encoding="utf-8").count(code), 1)

    def test_each_committed_guide_says_what_a_row_under_the_warm_up_hold_does_on_this_tree_and_names_the_hold(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(unheld(catalog["rows"], entries, committed), [])
        guides = {e["id"] for e in entries if e["kind"] == "investigation"}
        self.assertTrue(any(guard["field"] == WARM_UP_FLAG for r in catalog["rows"] if r["runbook"] in guides
                            for guard in r["guard"]))

    def test_the_committed_standby_capacity_guide_ends_the_warm_up_hold_for_a_run_that_admitted_a_hostless_directory(
            self):
        # The survey's flag for the reports latches: one tick whose admitted directory lists no host in the zone
        # sets it for the rest of the run. So the four guarded rows can fire in a run that admitted such a
        # directory at some tick, also once a later directory lists a host.
        closing = passages(committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md"))[-1]
        for mark in ("in a run that admitted a directory with no host in the zone at some tick", "latches",
                     "`survey` in `failover/zone_loop/plan.rs`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, closing.partition("A row of the four fires on this tree only")[2])
        with self.subTest("the hold's end is not tied to the directory of the tick that ended it"):
            self.assertNotIn("whose warm-up hold ended on an admitted directory", closing)

    def test_a_guide_that_leaves_a_row_under_the_warm_up_hold_untold_or_tells_it_without_the_hold_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-standby-capacity.md"
        entries = [{"id": "RB-route-standby-capacity", "file": guide, "kind": "investigation"},
                   {"id": "RB-census", "file": f"{rd.RUNBOOKS}RB-census.md", "kind": "procedure"}]
        held = [{"field": WARM_UP_FLAG, "in": [True]}, {"field": "zones.flags.store", "in": [False]}]
        rows = [{"id": a, "runbook": slug, "guard": guard} for a, slug, guard in (
            ("fresh-held-zone-host", "RB-route-standby-capacity", held),
            ("need-fresh", "RB-route-standby-capacity", held[1:]),
            ("census-refused-full", "RB-census", held))]
        fires = ("On the service of this\ntree `fresh-held-zone-host` fires with any fresh need, as `need-fresh` and\n"
                 "`census-refused-full` do.\n")
        quiet = fires.replace("fires with", "stays quiet under the warm-up hold with")
        line = "| `fresh-held-zone-host` | ticket | It fires on this tree. | `holds.zone_host` | Observation. |\n"
        other = "| `need-fresh` | ticket | The row guards on no `zones.flags.warm-up`. | x | Observation. |\n"
        # The hold is named in each passage that says what the row does on this tree, in a table line as outside one;
        # a passage that names the row and says nothing of this tree owes no word of the hold.
        for text in (quiet, quiet + "\n`fresh-held-zone-host` counts a fresh need.\n",
                     line.replace("It fires", "The row guards on `zones.flags.warm-up` and stays quiet") + other):
            self.assertEqual(unheld(rows, entries, lambda path, t=text: t), [], text)
        # Told without the hold, to fire and to stay quiet, in a paragraph, in a table line whose neighbor names the
        # hold, and in one passage of two; told to fire under the hold, in a paragraph, beside a sentence that is
        # quiet about another thing, and in a table line; and untold: named in no passage, in a passage that says
        # nothing of this tree, and in another passage than the words.
        contrary = fires.replace("fires with", "fires while the warm-up hold stays on with")
        for text in (fires, fires.replace("fires with", "stays quiet with"), line + other, quiet + "\n" + fires,
                     contrary,
                     contrary.rstrip() + " The page stays quiet at night.\n",
                     line.replace("It fires", "The row guards on `zones.flags.warm-up` and fires"), "",
                     fires.replace("of this\ntree", "of a\nwired tree"),
                     "On the service of this tree the warm-up hold stays on.\n\n`fresh-held-zone-host` is quiet.\n",
                     quiet.replace("`fresh-held-zone-host`", "`fresh-held-zone-hosts`")):
            self.assertEqual(unheld(rows, entries, lambda path, t=text: t), [("fresh-held-zone-host", guide)], text)

    def test_the_committed_deploy_guide_sends_each_restart_label_to_the_procedure_of_the_request_it_ends(self):
        # The planned-exit machine restarts `planned` only for a requested same-host restart or a roll, and a
        # transfer only `transfer-refused` or `transfer-unknown`. So the label names the request that ended: a wave's
        # restart is watched in RB-wave, and a handoff's transfer in RB-handoff after the record read an unknown
        # write asks for.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-deploy.md"), "exit-restarting")
        assert cells is not None
        with self.subTest("Means"):
            self.assertIn("`Planned::withdrawn` in `failover/planned/machine.rs`", cells[2])
        wave, handoff = ("RB-wave.md", "step-3-watch-the-wave"), ("RB-handoff.md", "step-3-watch-the-exit")
        for label, links in (("restarting-planned", [wave]), ("restarting-transfer-refused", [handoff]),
                             ("restarting-transfer-unknown", [("RB-unknown-write.md", ""), handoff])):
            with self.subTest("Procedure", label=label):
                self.assertEqual([GUIDE_LINK.findall(part) for part in sentences(cells[4]) if f"`{label}`" in part],
                                 [links])

    def test_the_committed_telemetry_guide_reads_a_missing_producer_by_the_agents_seal_and_health_rules(self):
        # The gauge counts each owned role with no sealed entry of a phase other than `Standby`, a held restart's
        # among them. The health bit falls with no wait for a held process, a parked or closing one included; the
        # restart grace bounds silence alone.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-telemetry.md"), "producer-missing")
        assert cells is not None
        with self.subTest("Means"):
            self.assertIn("`Agent::seal` in `host/agent.rs`", cells[2])
        for mark in ("`Agent::healthy`", "phase `held`", "parked and closing included"):
            with self.subTest("Procedure, the held case ahead of the grace", mark=mark):
                self.assertIn(mark, cells[4].partition("`RESTART_GRACE_US`")[0])
        with self.subTest("Procedure, the bit falls for more than a process silent past the grace"):
            self.assertNotIn("Any other missing producer does not lower the health bit", cells[4])
        # The host has one health bit, which any of its roles whose record names a standby on another host can
        # lower. A record that names no such standby adds nothing to it and does not hold it up.
        for mark in ("adds nothing to the host's health bit", "another shard of the host can still lower"):
            with self.subTest("Procedure, a record that names no standby on another host", mark=mark):
                self.assertIn(mark, cells[4])
        with self.subTest("Procedure, one such record does not keep the host's bit up"):
            self.assertNotIn("the bit does not fall", cells[4])

    def test_the_committed_telemetry_guide_classes_a_silent_shard_as_the_builder_does_and_blocks_the_sealed_read(self):
        # The builder reads a shard `Blocked` on a held restart's diagnostic entry in the owner's fresh report, and
        # reads the owner's entry only for the shard's active volume. The count and the rows the row reads first are
        # fields of the sealed status alone, whose read is blocked.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-telemetry.md"), "shard-silent")
        assert cells is not None
        for mark in ("`held_entry` in `failover/zone_loop/observe.rs`", "`2E - 2`", "active volume"):
            with self.subTest("Read first, the builder's rule", mark=mark):
                self.assertIn(mark, cells[3])
        with self.subTest("Read first, the sealed status's fields"):
            self.assertIn(rd.TBD, cells[3].partition("ONE-CLASSIFICATION")[0])
        with self.subTest("Procedure, the count while the sealed read is blocked"):
            self.assertIn("record the alarm record in its place and escalate with it", cells[4])

    def test_the_committed_recovery_guide_says_which_row_reports_a_chain_that_stays_at_its_cap(self):
        # A full chain refuses the next tenure's suffix reservation. A tenure with a capture policy then holds a
        # closed log and owes the Publish that reopens it, which its entry reports, so `publication-stuck` follows it;
        # an owner with no capture policy stops and this row alone reports it; and an open log raises the field from
        # its own capacity, so no row follows a full chain under it. The row names the fields to compare across
        # reports, and its escalation.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-recovery.md"), "chain-at-cap")
        assert cells is not None
        with self.subTest("Procedure, no promise that `publication-stuck` follows every chain that does not shorten"):
            self.assertNotIn("`publication-stuck` if it does not", cells[4])
        for mark in ("`publication_due` in `storage/recovery/suffix.rs`", "`settle` in `host/duties.rs`",
                     "`{escalation_owner}`",
                     "`publication-stuck` fires when the state lasts six reports",
                     "this row alone reports it",
                     "no row reports a chain that stays at its cap under an open log"):
            with self.subTest("Procedure", mark=mark):
                self.assertIn(mark, cells[4])
        for field in ("`entries.checkpoint_age_us`", "`entries.publication_due`", "`entries.suffix.blocks`"):
            with self.subTest("Read first, whether a publication is owed and can run", field=field):
                self.assertIn(field, cells[3])

    def test_the_committed_device_guide_routes_a_lost_volume_that_stands_behind_a_retirement_request(self):
        # The status counts each read shard's active volume by its health whatever the row's state, and the plan
        # reads a retirement request ahead of the receipt and of the volume's health. So `volume-lost` can page for a
        # volume whose row reads `RetirementRequested`: the row reads that state, routes it, and no step records the
        # page as ended on the four loss states alone.
        text = committed(f"{rd.RUNBOOKS}RB-route-device.md")
        cells = decision_cells(text, "volume-lost")
        assert cells is not None
        for mark in ("`Builder::shard` in `failover/report/status/build.rs`", "`assess` in `failover/zone_loop/plan.rs`",
                     "`replacements`"):
            with self.subTest("Means", mark=mark):
                self.assertIn(mark, cells[2])
        with self.subTest("Read first"):
            self.assertIn("`RetirementRequested`", cells[3])
        retired = cells[4].partition("A row that reads `RetirementRequested`:")[2]
        # The third sentence bounds the release of the procedure the second one links, and links that step.
        with self.subTest("Procedure, the request goes to RB-retirement and the list to step 1 of RB-correlated-hold"):
            self.assertEqual([GUIDE_LINK.findall(part) for part in sentences(retired)],
                             [[("RB-retirement.md", "")], [("RB-correlated-hold.md", "")],
                              [("RB-correlated-hold.md", "step-4-release-the-hold")], [("RB-retirement.md", "")]])
        # Step 1 of RB-correlated-hold expects two impaired or lost volumes, and its Deviation for one volume speaks
        # of a held replacement. A lone loss behind a retirement request meets neither, so the row ends that
        # procedure there and sends the request to RB-retirement, whose Entry conditions admit the row's state.
        for mark in ("which its Entry conditions admit by the row's state", "reads `replacement#<shard>` behind it",
                     "with two or more volumes in that list, or with a receipt that reads `held: true`",
                     "With the row's volume alone in the list and no held receipt",
                     "stop that procedure there and follow [RB-retirement](RB-retirement.md) alone"):
            with self.subTest("Procedure, a loss alone behind the request", mark=mark):
                self.assertIn(mark, retired)
        hold = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        with self.subTest("the invariant the row states"):
            self.assertEqual(step_field(hold, "1", "Expected invariant"),
                             "at least two volumes read impaired or lost.")
        retirement = committed(f"{rd.RUNBOOKS}RB-retirement.md")
        with self.subTest("the state RB-retirement admits"):
            self.assertIn("a shard row whose state reads `RetirementRequested`",
                          header_row(retirement, "Entry conditions"))
        # RB-retirement leaves a loss the reconciler judged to RB-correlated-hold. A request whose active volume
        # also reads lost is the request's to serve, so the Applies to row admits it and excludes the loss only
        # where no request stands beside it.
        applies = header_row(retirement, "Applies to / excludes")
        for mark in ("A request whose active volume also reads lost is served here",
                     "`assess` in `failover/zone_loop/plan.rs`",
                     "a loss the reconciler judged from EC2 evidence with no retirement request beside it"):
            with self.subTest("RB-retirement, Applies to / excludes", mark=mark):
                self.assertIn(mark, applies)
        # Step 3 chooses its exit from the entry's labels and reads no EC2 state. For a lost active volume it
        # names the exit by the zone's list: exit B for a loss alone, since exit A restarts the owner on the same
        # volume, and neither exit before the zone's diagnosis where another volume reads impaired or lost.
        exit_of = step_field(retirement, "3", "Action")
        # A `RetirementRequested` row beside a volume in `error` shows no match of the two: the row prints no
        # volume. So the rule for a lost active volume applies only to a request whose volume id, read in the
        # shard record, the zone's list reads lost, and step G1 of the device guide records the match as unread.
        for mark in ("This rule applies only where the request's volume id, which step 1 read in the shard record, "
                     "is a volume that list holds in state `error`, impaired or lost",
                     "one pass of the list is one observation, on which a volume in `error` reads impaired",
                     "A request whose volume the list does not show in state `error` takes the rules above",
                     "While the match is unread, take neither exit and escalate to `{escalation_owner}`"):
            with self.subTest("RB-retirement step 3, the match of the request's volume", mark=mark):
                self.assertIn(mark, exit_of)
        for mark in ("the two reads together do not show that it is", "record the match as unread",
                     "applies its rule for a lost active volume only to a request whose volume the zone's list "
                     "holds in state `error`"):
            with self.subTest("step G1 Deviation, the match of the row's volume", mark=mark):
                self.assertIn(mark, step_field(text, "G1", "Deviation"))
        # The match on state `error` keeps the request off exit A. Exit B needs the loss itself: the list reads
        # the volume lost only on `loss_ticks` complete observations in a row, and until then neither exit is taken.
        for mark in ("Exit B waits for the loss itself",
                     "take it only once the list reads that volume lost, in state `error` on `loss_ticks` complete "
                     "observations in a row",
                     "Until then the volume reads impaired: take neither exit and read the list again"):
            with self.subTest("RB-retirement step 3, the loss before exit B", mark=mark):
                self.assertIn(mark, exit_of)
        for mark in ("A request whose active volume the loop reads lost", "whatever cause step 2 read",
                     "With that volume alone in the list and no held receipt behind the row: exit B",
                     "exit A's restart reads the same volume active (step 5)",
                     "With another impaired or lost volume in the list, or a held receipt: take neither exit yet",
                     "find this volume lost on its own evidence",
                     # RB-correlated-hold stops at its step 2 where no receipt stands behind the row, so the
                     # diagnosis of that case is step 3's own: the provider's case and the escalation.
                     "Where that procedure stops at its step 2 short of step 3, it reaches no diagnosis",
                     'with no receipt ("No item", the case on this tree)',
                     "with a receipt whose request's generation is one above the shard record's and that reads "
                     "`held: false`",
                     "with one whose request's generation is at or below the shard record's, an earlier "
                     "replacement's",
                     "Make the diagnosis here in each of the three",
                     "open a case with `{escalation_provider}` that names every impaired or lost volume of the list",
                     "escalate to `{escalation_owner}` with the list, the request and the case id",
                     "Take exit B once the provider's diagnosis and `{approver}` find this volume lost"):
            with self.subTest("RB-retirement step 3, a lost active volume", mark=mark):
                self.assertIn(mark, exit_of)
        # A diagnosis can find the volume not lost on its own evidence, as step 3 of RB-correlated-hold states for
        # a held volume. The loss then names no exit: the list is read again, and a request whose volume it no
        # longer shows in `error` goes by its cause, while one it still shows there stands.
        unlost = "finds this volume not lost on its own evidence"
        recovered = "as when its status checks read `ok` again and its state reads `in-use` or `available`"
        for mark in (f"Where the diagnosis, here or in step 3 of RB-correlated-hold, {unlost}, {recovered}, take no "
                     "exit on the loss: record the diagnosis and read the list again.",
                     "A request whose volume the list no longer shows in state `error` takes the rules above by its "
                     "cause", "while the list still shows it there the request stands and the escalation carries the "
                     "finding"):
            with self.subTest("RB-retirement step 3, a volume the diagnosis finds not lost", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("RB-correlated-hold step 3 names the same finding"):
            self.assertIn(f"The held volume is not lost on its own evidence, {recovered}",
                          step_field(hold, "3", "Deviation"))
        evidence = (ROOT / "crates/kestrike/src/failover/zone_loop/evidence.rs").read_text(encoding="utf-8")
        for code in ("VolumeStatus::Ok => Some(true),",
                     "ListedVolumeState::Available | ListedVolumeState::InUse if ok => Health::Available,"):
            with self.subTest("the code the finding's example is written from", code=code):
                self.assertEqual(evidence.count(code), 1)
        # Exit B's flip passes every receipt but a held one at `Created` with its target, and a later replacement
        # refuses over a receipt left at `Issued` or at `Created` with a volume the record does not name. So
        # exit B is gated on the receipt's phase. `prior` refuses only a volume record short of retired, and a
        # volume's states order deleted behind retired, so the gate admits a record that reads either.
        for mark in ("`unheld` in `failover/reconcile.rs`", "`prior` in the same file",
                     "take exit B only with no receipt, with one at `Open`, or with one at `Created` whose volume "
                     "the shard record names active or spare or whose volume's record reads retired or deleted. "
                     "With a receipt at `Issued`",
                     "With a receipt at `Issued`, or at `Created` with another volume whose record is short of "
                     "retired, take neither exit and escalate to `{escalation_owner}` with the receipt",
                     "A held receipt at `Created` with the spare makes the flip refuse `Held`.",
                     "exit B follows the release"):
            with self.subTest("RB-retirement step 3, the receipt behind the row", mark=mark):
                self.assertIn(mark, exit_of)
        failover = ROOT / "crates/kestrike/src/failover"
        for path, code in (("reconcile.rs", "Ok(if volume.value().state < VolumeState::Retired {\n            "
                            "Prior::Unresolved\n        } else {\n            Prior::Settled\n        })"),
                           ("records.rs", "pub enum VolumeState {\n    Provisioning,\n    Fresh,\n    Active,\n    "
                            "Retired,\n    Deleted,\n}")):
            with self.subTest("the code the receipt's gate is written from", path=path, code=code):
                self.assertEqual((failover / path).read_text(encoding="utf-8").count(code), 1)
        with self.subTest("RB-correlated-hold step 2 stops where no receipt stands"):
            self.assertIn("No item: no receipt exists", step_field(hold, "2", "Deviation"))
        for mark in ("the receipt reads `held: false`: nothing to release; stop",
                     "The request's generation is more than one above the record's",
                     "The request's generation is at or below the shard record's"):
            with self.subTest("RB-correlated-hold step 2 stops short of step 3", mark=mark):
                self.assertIn(mark, step_field(hold, "2", "Deviation"))
        with self.subTest("RB-retirement declares the provider for step 3"):
            self.assertIn("`{escalation_provider}` for the zone's diagnosis of a lost active volume (step 3)",
                          header_row(retirement, "Escalation"))
        for anchor in ("step-1-list-the-zones-impaired-and-lost-volumes", "step-3-diagnose-the-zone",
                       "step-4-release-the-hold"):
            with self.subTest("RB-retirement step 3, the steps of RB-correlated-hold it names", anchor=anchor):
                self.assertIn(("RB-correlated-hold.md", anchor), GUIDE_LINK.findall(exit_of))
                self.assertIn(anchor, rd.anchors(hold))
        ended = step_field(text, "G1", "Deviation")
        for mark in ("`RetirementRequested`", "no volume in state `error`"):
            with self.subTest("step G1 Deviation", mark=mark):
                self.assertIn(mark, ended)
        with self.subTest("step G2 Deviation"):
            self.assertEqual(step_field(text, "G2", "Deviation"),
                             'the row reads "Observation": record the reading and escalate as it says.')

    def test_the_committed_retirement_procedure_takes_no_exit_over_a_receipt_more_than_one_above_its_record(self):
        # Exit B's flip reads the receipt's hold and phase and no generation of it, and raises the shard record by
        # one. A receipt whose request's generation is more than one above the record's stays above the flipped
        # record, so the plan reads it as pending ahead of the new active volume's health. RB-correlated-hold stops
        # and escalates on such a receipt, and step 3 of RB-retirement does too, ahead of its rule by phase. Step 4
        # of RB-correlated-hold releases a held receipt at `Created` with the spare only one above the record:
        # its step 2 releases nothing at or below it, so step 3 escalates that receipt as well.
        exit_of = step_field(committed(f"{rd.RUNBOOKS}RB-retirement.md"), "3", "Action")
        both = ("For a volume lost alone and for a loss behind the diagnosis alike, exit B also waits on the receipt "
                "that step 1 of RB-correlated-hold read behind the row, `replacement#<shard>`.")
        first = "Read its request's generation against the shard record's before `held` and the phase."
        above = ("A receipt whose request's generation is more than one above the shard record's takes neither exit, "
                 "at any phase, whatever `held` reads and whatever a diagnosis finds")
        escalated = ("stop and escalate to `{escalation_owner}` with the receipt and the shard record, as step 2 of "
                     "RB-correlated-hold does")
        by_phase = "For every other receipt the phase decides."
        exits = "So take exit B only with no receipt, with one at `Open`"
        for mark in (both, first, above, escalated, "No loop step writes such a receipt.",
                     "Exit B's flip reads no generation of the receipt (`unheld` in `failover/reconcile.rs`) and "
                     "raises the record by one", "so the receipt would stay above the flipped record and pending",
                     "would read `Replacing` or `ReplacementHeld` ahead of that volume's health (`pending` and "
                     "`assess` in `failover/zone_loop/plan.rs`)", by_phase, exits):
            with self.subTest("a receipt more than one above the record", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("the generation ahead of the phase, in the step's order"):
            places = [exit_of.find(mark) for mark in (both, first, above, escalated, by_phase, exits)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        with self.subTest("no diagnosis and no exit by the phase for every receipt that is not one above"):
            self.assertNotIn("not one above the shard record's", exit_of)
        released = ("Where its request's generation is one above the shard record's, [RB-correlated-hold step 4]"
                    "(RB-correlated-hold.md#step-4-release-the-hold) releases it, behind that procedure's diagnosis: "
                    "exit B follows the release.")
        for mark in ("A held receipt at `Created` with the spare makes the flip refuse `Held`.", released,
                     "Where its request's generation is at or below the record's, step 2 of that procedure releases "
                     "nothing and no step of either procedure clears the hold: take neither exit and escalate to "
                     "`{escalation_owner}` with the receipt and the shard record."):
            with self.subTest("a held receipt at `Created` with the spare", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("no release named for a held receipt at every generation"):
            self.assertNotIn("makes the flip refuse `Held` until", exit_of)
        hold = step_field(committed(f"{rd.RUNBOOKS}RB-correlated-hold.md"), "2", "Deviation")
        for mark in ("The request's generation is more than one above the record's: the loop's replace step refuses "
                     "such a receipt as a conflict, and no step writes one; stop and escalate to `{escalation_owner}` "
                     "with the receipt and the record.",
                     "The request's generation is at or below the shard record's, whatever `held` reads",
                     "Release nothing: `release_hold` reads the receipt alone and would write it."):
            with self.subTest("the stops of RB-correlated-hold step 2 the rule follows", mark=mark):
                self.assertIn(mark, hold)
        failover = ROOT / "crates/kestrike/src/failover"
        for path, code in (("reconcile.rs", "let receipt = self.receipt(shard)?;\n        if let Some(receipt) = "
                            "&receipt {\n            let current = receipt.value();\n            if current.held && "
                            "current.phase == Phase::Created(volume) {\n                return "
                            "Err(ReconcileError::Held);\n            }\n        }\n        Ok(receipt)\n    }"),
                           ("reconcile.rs", "let receipt = self.unheld(after.shard, after.active)?;\n        "
                            "self.fence(receipt.as_ref(), read.value().active)?;\n        "
                            "Ok(Flip::Flipped(self.client.flip(&read)?))"),
                           ("flip.rs", "let generation = ShardGeneration::new(read.generation.get() + 1)\n"),
                           ("zone_loop/plan.rs", "(records.receipt.as_ref())\n        .filter(|receipt| "
                            "receipt.request.generation > records.record.generation)"),
                           ("zone_loop/plan.rs", "if let Some(receipt) = pending(records) {\n            return match "
                            "receipt.held {\n                true => done(ShardState::ReplacementHeld, "
                            "Some(Blocker::CorrelatedHold)),\n                false => done(\n                    "
                            "ShardState::Replacing {")):
            with self.subTest("the code the rule is written from", path=path, code=code):
                self.assertEqual((failover / path).read_text(encoding="utf-8").count(code), 1)

    def test_the_committed_hold_runbook_releases_every_held_receipt_one_above_the_record_behind_a_retirement(self):
        # `release_hold` reads the receipt alone: no shard row, no report entry and no phase. It clears `held` and
        # keeps the phase, so the release runs at every phase. RB-retirement step 3 takes no exit over a held
        # receipt one generation above the record until that release, and reads the phase behind it. So behind a
        # `RetirementRequested` row step 4's Precondition admits the release for every such receipt once step 3
        # found the volume lost; where step 3 did not, the hold stays and the request is escalated. No phase and
        # no volume bounds the release, so the Target proof reads neither, and the device guide's row states the
        # rule where it sends the row into the procedure.
        hold = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        gate = step_field(hold, "4", "Precondition")
        admits = ("While the shard's row reads `RetirementRequested`, on step 1's reads or on their repeat for the "
                  "Target proof, this step releases every held receipt whose request's generation is one above the "
                  "shard record's, at `Open`, at `Issued` and at `Created` alike, once step 3 found the volume lost: "
                  "[RB-retirement](RB-retirement.md) step 3 takes no exit over such a receipt until this step has "
                  "released it, and the phase decides there behind the release.")
        stays = ("Where step 3 did not find the volume lost, issue no release: the hold stays, and the request goes to "
                 "`{escalation_owner}` with the receipt and the shard record.")
        with self.subTest("step 4's Precondition is its two conditions and the rule behind a retirement request"):
            self.assertEqual(gate, "step 3 concluded the volume is lost; `{approver}` is not the requester. "
                                   f"{admits} {stays}")
        for gone in ("runs only for", "For every other held receipt", "no escalation is due", "Over a held receipt",
                     "the shard record's spare"):
            with self.subTest("no phase and no volume bounds the release behind the row", gone=gone):
                self.assertNotIn(gone, gate)
        # RB-retirement step 3 and this Precondition state one rule, each from its own side: no exit over a held
        # receipt one above the record until the release, the release once the diagnosis found the volume lost, and
        # the hold with an escalation where it did not. Each sentence of the one is held to its sentence of the
        # other, so a change to either file alone fails here, and each clause is held to the clause it answers.
        exit_of = step_field(committed(f"{rd.RUNBOOKS}RB-retirement.md"), "3", "Action")
        waits = ("A receipt whose request's generation is one above the shard record's and that reads `held: true` is "
                 "a correlated hold of the shard's replacement, and it takes neither exit at any phase, for every "
                 "cause that chose exit B, until [RB-correlated-hold step 4]"
                 "(RB-correlated-hold.md#step-4-release-the-hold) has released it behind that procedure's diagnosis; "
                 "the phase decides behind the release.")
        kept = ("That step releases only a volume its diagnosis found lost: where none did, the hold stays and the "
                "request goes to `{escalation_owner}` with the receipt and the shard record")
        with self.subTest("both procedures put the release ahead of every exit over a held receipt"):
            self.assertEqual((waits in exit_of, admits in gate), (True, True))
        with self.subTest("both procedures keep the hold and escalate where no diagnosis found the volume lost"):
            self.assertEqual((kept in exit_of, stays in gate), (True, True))
        with self.subTest("RB-retirement reads `held` ahead of its rule by the phase"):
            self.assertLess(-1, exit_of.find(waits))
            self.assertLess(exit_of.find(waits), exit_of.find(kept))
            self.assertLess(exit_of.find(kept), exit_of.find("For every other receipt the phase decides."))
        for clause, theirs, ours in (
                ("the receipt", "A receipt whose request's generation is one above the shard record's and that reads "
                 "`held: true`", "every held receipt whose request's generation is one above the shard record's"),
                ("every phase", "takes neither exit at any phase", "at `Open`, at `Issued` and at `Created` alike"),
                ("no exit ahead of the release", "until [RB-correlated-hold step 4]"
                 "(RB-correlated-hold.md#step-4-release-the-hold) has released it",
                 "[RB-retirement](RB-retirement.md) step 3 takes no exit over such a receipt until this step has "
                 "released it"),
                ("the diagnosis", "behind that procedure's diagnosis", "once step 3 found the volume lost"),
                ("the phase behind the release", "the phase decides behind the release",
                 "the phase decides there behind the release"),
                ("the release of a lost volume alone", "That step releases only a volume its diagnosis found lost",
                 "Where step 3 did not find the volume lost, issue no release"),
                ("the hold that stays", "the hold stays and the request goes to `{escalation_owner}` with the receipt "
                 "and the shard record", "the hold stays, and the request goes to `{escalation_owner}` with the "
                 "receipt and the shard record")):
            with self.subTest("each clause of the rule stands once in each procedure's sentences", clause=clause):
                self.assertEqual(((waits + kept).count(theirs), (admits + stays).count(ours)), (1, 1))
                self.assertEqual((exit_of.count(theirs) > 0, gate.count(ours)), (True, 1))
        for gone in ("with the hold in place", "goes ahead over a held"):
            with self.subTest("neither procedure takes an exit over a held receipt ahead of the release", gone=gone):
                self.assertNotIn(gone, gate)
                self.assertNotIn(gone, exit_of)
        # The rule is taken on reads the procedure already makes: step 1 lists a `RetirementRequested` row, step 2
        # reads the receipt beside the shard record, and step 4's Target proof repeats them at the attempt.
        proof = step_field(hold, "4", "Target proof")
        for step, field, mark in (("1", "Action", "`ReplacementExhausted` or `RetirementRequested`"),
                                  ("2", "Action", "`phase`, `held` and `released`"),
                                  ("2", "Action", "Read the shard record"),
                                  ("2", "Expected invariant", "the request's generation is one above the shard "
                                   "record's"),
                                  ("4", "Target proof", "still reads `held: true`"),
                                  ("4", "Target proof", "the shard record is one generation below the request"),
                                  ("4", "Target proof", "step 1's reads repeated now still show the held volume lost")):
            with self.subTest("the reads the rule is taken on", step=step, mark=mark):
                self.assertIn(mark, step_field(hold, step, field))
        for gone in ("its spare", "`phase` `Created`", "the Precondition's bound"):
            with self.subTest("the Target proof and step 2 read no phase and no spare for the release", gone=gone):
                self.assertNotIn(gone, proof)
                self.assertNotIn(gone, step_field(hold, "2", "Action"))
        with self.subTest("the rule adds no act: step 4's Action stays blocked"):
            self.assertTrue(step_field(hold, "4", "Action").startswith(f"`{rd.TBD}`. The release is"))
        with self.subTest("RB-correlated-hold declares the owner of the release's escalation"):
            self.assertIn("`{escalation_owner}` for the release", header_row(hold, "Escalation"))
        with self.subTest("step 3 keeps the hold and escalates where it does not find the volume lost"):
            self.assertEqual(step_field(hold, "3", "Deviation").count("keep the hold"), 3)
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-device.md"), "volume-lost")
        assert cells is not None
        retired = cells[4].partition("A row that reads `RetirementRequested`:")[2]
        beside = "that procedure goes on from its step 1 beside the retirement."
        runs = ("Behind the `RetirementRequested` row its steps 1 to 3, which write nothing, run as they stand, and "
                "[its step 4](RB-correlated-hold.md#step-4-release-the-hold), the release, runs for every held "
                "receipt one generation above the shard record once its step 3 found the volume lost")
        until = ("the retirement takes no exit over a held receipt until that release, and where no diagnosis found "
                 "the volume lost the hold stays and the request goes to that procedure's escalation.")
        alone = "With the row's volume alone in the list and no held receipt"
        for mark in (runs, until, f"{runs}: {until}"):
            with self.subTest("RB-route-device, the `volume-lost` row", mark=mark):
                self.assertIn(mark, retired)
        with self.subTest("the row states the rule where it sends the list into the procedure"):
            places = [retired.find(mark) for mark in (beside, runs, until, alone)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
            self.assertNotIn("runs only for", retired)
        with self.subTest("the steps the row leaves as they stand write nothing"):
            self.assertIn("Steps 1 to 3 run before the diagnosis is complete, since they produce it: they write "
                          "nothing", header_row(hold, "Global abort"))
        source = "crates/kestrike/src/failover/"
        entries = {entry["id"]: entry for entry in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}
        with self.subTest("the index anchors the declaration of the flip's refusal over a held receipt"):
            self.assertIn({"path": f"{source}reconcile.rs", "symbol": "fn unheld", "sha256": None},
                          entries["RB-correlated-hold"]["actions"])
        for path, code in (("reconcile.rs", "let read = self\n            .client\n            "
                            ".read::<Receipt>(Key::Replacement(request.shard))?;\n        let current = "
                            "read.value();\n        if current.request != request {\n            return "
                            "Err(ReconcileError::Stale);\n        }\n        if !current.held {\n            return "
                            "Ok(read);\n        }\n        let next = Receipt {\n            held: false,\n"
                            "            released: true,\n            ..current.clone()\n        };\n        "
                            "Ok(self.client.replace(&read, next)?)"),
                           ("reconcile.rs", "match self.flip_read(read) {"),
                           ("reconcile.rs", "let receipt = self.unheld(after.shard, after.active)?;"),
                           ("reconcile.rs", "if current.held && current.phase == Phase::Created(volume) {\n"
                            "                return Err(ReconcileError::Held);"),
                           ("flip.rs", "let spare = read.spare.filter(|spare| spare.0 != read.active);\n    let "
                            "(active, owner) = spare.ok_or(FlipRefusal::NoSpare)?;"),
                           ("zone_loop/plan.rs", "let owner = Self::owner_entry(records);\n        if "
                            "owner.is_some_and(requests_retirement) {\n            return done(\n                "
                            "ShardState::RetirementRequested,\n                "
                            "Some(Blocker::RetirementRequested),\n            );\n        }\n        if let "
                            "Some(receipt) = pending(records) {"),
                           ("zone_loop/plan.rs", "let unheld = pending(records).is_none_or(|receipt| !receipt.held "
                            "&& !receipt.released);"),
                           ("zone_loop/replace.rs", "if receipt.held {\n            return "
                            "(Verdict::Wait(Reason::Held), None);\n        }\n        if hold_due(records) {\n"
                            "            return self.latch(gate, receipt.request, budget);\n        }")):
            with self.subTest("the code the rule is written from", path=path, code=code):
                self.assertEqual(committed(f"{source}{path}").count(code), 1)

    def test_the_committed_hold_runbook_reads_a_release_behind_a_retirement_request_in_the_receipt_alone(self):
        # `assess` returns a retirement request ahead of the pending receipt, so a shard row at
        # `RetirementRequested` reads the same over a held receipt, over a released one and over a hold that stays:
        # it reads `ReplacementHeld` and `Replacing` at no time while the owner's entry carries the request, and the
        # plan gives a shard at that row no replace step. The release writes the receipt alone, and exit B of
        # RB-retirement, which the release opens, verifies the shard. Step 5 and the Verification row name these
        # readings, which the row's move from `ReplacementHeld` to `Replacing` does not cover.
        hold = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        retirement = committed(f"{rd.RUNBOOKS}RB-retirement.md")
        ahead = "`assess` in `failover/zone_loop/plan.rs` returns the request ahead of the receipt"
        watch = step_field(hold, "5", "Deviation")
        leads = ("the row reads `RetirementRequested`, the row behind which step 4's Precondition admits a release: "
                 "the row does not show the release.")
        returns = ("The request is [RB-retirement](RB-retirement.md)'s to serve: behind the release its step 3 decides "
                   "by the receipt's phase, and an exit B it takes carries the verification.")
        held = "The row stays `ReplacementHeld`: reread the receipt"
        # A pending receipt that is not held and is past `Open` is a replacement in flight for the plan, released
        # or not and whatever the shard's row reads, and a `RetirementRequested` row prints no receipt. Where
        # RB-retirement takes neither exit over one it holds a unit while the request stands, so step 5 says so
        # behind the reading, names it for both escalations, and sends the row that waits at `Open` for a free
        # unit to every such receipt behind the `RetirementRequested` rows, the unreleased ones among them.
        unit = ("Where it takes neither exit, the released receipt, at `Issued` or at `Created`, stays above the "
                "record and counts as a replacement in flight for as long as the request stands: `fn replacements` "
                "counts every shard's pending receipt that is not held and is past `Open`, whatever the shard's row "
                "reads, and the row prints no receipt.")
        names = ("With `replacements_inflight_max` such receipts in flight, another shard's released replacement at "
                 "`Open` gets no step until this request ends, so the escalation of RB-retirement for this request, "
                 "and the escalation for a row that waits at `Open` for a free unit, name this shard, its request and "
                 "its receipt.")
        with self.subTest("step 5's Deviation opens on the row and goes on to the row that stays held"):
            self.assertTrue(watch.startswith(f"{leads} {ahead}"))
            self.assertIn(f"{returns} {unit} {names} {held}", watch)
        for mark in (f"{ahead}, so the row keeps `RetirementRequested` before the release and after it",
                     "reads neither `ReplacementHeld` nor `Replacing` while the owner's entry carries the request",
                     "The release shows in the receipt alone: `held: false, released: true` once step 4 committed, "
                     "and `held: true` follows step 4's reconcile rule.",
                     "Do not wait out `{replacement_wait}` on that row",
                     "the plan gives a shard at `RetirementRequested` no replace step (`fn replacements`, same "
                     "file), so no replacement advances while the request stands", returns):
            with self.subTest("RB-correlated-hold step 5 Deviation", mark=mark):
                self.assertIn(mark, watch)
        with self.subTest("step 5 sends a row that waits at `Open` to the receipts behind the retirement rows"):
            self.assertIn("the released receipt waits for a free in-flight unit (`replacements_inflight_max`), which a "
                          "receipt behind a `RetirementRequested` row that reads `held: false` and is past `Open`, "
                          "released or not, can hold with no row showing it: read `replacement#<shard>` of each such "
                          "shard, as step 1 does;", watch)
            self.assertNotIn("which a released receipt past `Open`", watch)
        with self.subTest("the reading adds no act: step 5's Action reads the row as before"):
            self.assertEqual(step_field(hold, "5", "Action"),
                             "read the shard row on later ticks: `Replacing` with its `phase` (`Open`, `Issued`, "
                             "`Created`).")
        with self.subTest("the reconcile rule step 5 sends a receipt that still reads held to"):
            self.assertIn("A receipt that still reads held takes the full target proof again before a retry.",
                          step_field(hold, "4", "Retry or reconcile"))
        verified = header_row(hold, "Verification")
        moves = ("A release: the receipt reads `held: false, released: true`, and the shard row moves from "
                 "`ReplacementHeld` to `Replacing`.")
        stays = "the shard row still reads `ReplacementHeld`, and the diagnosis and the escalation are recorded."
        neither = ("Behind a shard row that reads `RetirementRequested` the row shows neither a release nor a hold "
                   f"that stays: {ahead}, so the row keeps `RetirementRequested` under both.")
        released = ("There the release shows in the receipt alone, `held: false, released: true`, and where step 3 of "
                    "[RB-retirement](RB-retirement.md) takes exit B behind the release, by the receipt's phase, that "
                    "exit carries the verification")
        kept = ("a hold that stays shows in the receipt as before, `held: true`, with the diagnosis and the "
                "escalation recorded.")
        unknown = "A release write whose outcome stays unknown (step 4's deviation) verifies as neither"
        for mark in (neither, released, kept):
            with self.subTest("RB-correlated-hold, the Verification row", mark=mark):
                self.assertIn(mark, verified)
        with self.subTest("the reading follows the two readings of the row it sets aside"):
            places = [verified.find(mark) for mark in (moves, stays, neither, released, kept, unknown)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        # The Outcome row states the state the procedure ends in, and holds it in one sentence. A release behind the
        # row does not end in a replacement that goes on: no replace step advances while the request stands, exit
        # B's flip raises the record to the receipt's generation, where the plan reads the receipt no longer, and
        # with neither exit the released receipt waits for the request's end.
        ends = ("Behind a shard row that reads `RetirementRequested` a release ends otherwise: the row stays as it "
                "reads and the release shows in the receipt alone, no replacement advances while the request stands "
                "(`assess` and `replacements` in `failover/zone_loop/plan.rs`), and step 3 of "
                "[RB-retirement](RB-retirement.md) decides by the receipt's phase, so that behind its exit B the flip "
                "raises the shard record to the receipt's generation, the released replacement creates no volume and "
                "the shard goes on with the spare as its active volume, and behind neither exit the receipt stays "
                "released, counts as one of the zone's `replacements_inflight_max` replacements in flight while the "
                "request stands, so that another shard's released replacement at `Open` waits behind it, and goes on "
                "only once the request ends.")
        with self.subTest("the Outcome row states where a release behind the row ends"):
            self.assertIn("either the held replacement is released once and goes on to start the shard cold on a new "
                          "volume, or the hold stays and no later create, spare naming or flip advances it. "
                          f"{ends} A receipt held at `Created` records its volume",
                          header_row(hold, "Outcome"))
        # Exit B is RB-retirement's: its step 3 decides by the phase behind the release, in the sentences that the
        # case of that procedure pins to step 4's Precondition, and its Verification row reads the shard record and
        # the displaced volume.
        with self.subTest("RB-retirement admits the request by the row's state"):
            self.assertIn("a shard row whose state reads `RetirementRequested`",
                          header_row(retirement, "Entry conditions"))
        with self.subTest("RB-retirement verifies exit B"):
            self.assertIn("Exit B: the shard record names the spare active and the displaced volume reads retired.",
                          header_row(retirement, "Verification"))
        source = "crates/kestrike/src/failover/"
        entries = {entry["id"]: entry for entry in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}
        for symbol in ("fn assess", "fn replacements"):
            with self.subTest("the index anchors the declarations the reading names", symbol=symbol):
                self.assertIn({"path": f"{source}zone_loop/plan.rs", "symbol": symbol, "sha256": None},
                              entries["RB-correlated-hold"]["actions"])
        # The plan's choice of the shards that get a replace step: each arm that advances one names the state
        # `ReplacementHeld` or `Replacing`, and every other state ends at the last arm.
        steps = ("let advances = match (plan.state, receipt) {\n"
                 "                (_, Some(receipt)) if receipt.held => false,\n"
                 "                (ShardState::ReplacementHeld, None) => true,\n"
                 "                (ShardState::Replacing { .. }, Some(_)) if hold_due(records) => true,\n"
                 "                _ if held => false,\n"
                 "                (ShardState::Replacing { .. }, Some(receipt)) if unit(receipt) => true,\n"
                 "                (ShardState::Replacing { .. }, Some(_)) if !complete_loss(judged, needed) => true,\n"
                 "                (ShardState::Replacing { .. }, Some(receipt))\n"
                 "                    if receipt.attempt > config.create_attempts_max =>\n"
                 "                {\n"
                 "                    true\n"
                 "                }\n"
                 "                (ShardState::Replacing { .. }, _) if inflight < max => {\n"
                 "                    inflight += 1;\n"
                 "                    true\n"
                 "                }\n"
                 "                _ => false,\n"
                 "            };\n"
                 "            if !advances {\n"
                 "                continue;\n"
                 "            }")
        for path, code in (("zone_loop/plan.rs", "let owner = Self::owner_entry(records);\n        if "
                            "owner.is_some_and(requests_retirement) {\n            return done(\n                "
                            "ShardState::RetirementRequested,\n                "
                            "Some(Blocker::RetirementRequested),\n            );\n        }\n        if let "
                            "Some(receipt) = pending(records) {\n            return match receipt.held {\n"
                            "                true => done(ShardState::ReplacementHeld, "
                            "Some(Blocker::CorrelatedHold)),\n                false => done(\n"
                            "                    ShardState::Replacing {"),
                           ("zone_loop/plan.rs", steps),
                           ("zone_loop/plan.rs", "(records.receipt.as_ref())\n        .filter(|receipt| "
                            "receipt.request.generation > records.record.generation)"),
                           ("flip.rs", "let generation = ShardGeneration::new(read.generation.get() + 1)\n"),
                           ("zone_loop/plan.rs", "let unit = |receipt: &Receipt| !receipt.held && receipt.phase != "
                            "Phase::Open;\n        let mut inflight = read()\n            .filter(|records| "
                            "pending(records).is_some_and(unit))\n            .count();"),
                           ("reconcile.rs", "if !current.held {\n            return Ok(read);\n        }\n        "
                            "let next = Receipt {\n            held: false,\n            released: true,\n"
                            "            ..current.clone()\n        };\n        Ok(self.client.replace(&read, "
                            "next)?)")):
            with self.subTest("the code the reading is written from", path=path, code=code):
                self.assertEqual(committed(f"{source}{path}").count(code), 1)

    def test_the_committed_retirement_procedure_holds_an_exit_by_the_cause_to_the_receipt_behind_the_row(self):
        # Step 3 sends a request whose volume the list does not show in state `error`, or no longer shows there
        # behind a diagnosis that found it not lost, to its rules by the cause, and those rules can choose exit B.
        # Step 1 of RB-correlated-hold read `replacement#<shard>` behind the row, and the flip reads that receipt
        # and no listing: it passes a receipt at `Issued`, over which a later replacement refuses as a conflict on
        # every tick, and refuses `Held` over a held one at `Created` with the spare. So the receipt's rule stands
        # ahead of such an exit B too. RB-correlated-hold releases only a volume its diagnosis found lost, so a
        # held receipt at `Created` with the spare has no release behind any other diagnosis, and step 3 escalates.
        # A request that enters on `retirement-requested` with no volume in `error` never meets the loss rule, and
        # its exit B can stand in a rule below the receipt's: the plan reads the request ahead of the receipt, so a
        # receipt at `Issued` can stand behind its row unseen. So the rule holds every exit B of the step, and the
        # step reads the receipt itself where step 1 of RB-correlated-hold did not.
        exit_of = step_field(committed(f"{rd.RUNBOOKS}RB-retirement.md"), "3", "Action")
        sent = ("A request whose volume the list no longer shows in state `error` takes the rules above by its "
                "cause, with the receipt's rule below ahead of an exit B among them")
        both = ("For a volume lost alone and for a loss behind the diagnosis alike, exit B also waits on the receipt "
                "that step 1 of RB-correlated-hold read behind the row, `replacement#<shard>`.")
        also = ("So does every other exit B this step chooses, by a rule above or below and whatever sent the "
                "request here, a request that no `volume-lost` page sent included")
        why = ("exit B's flip reads the receipt and no listing (step 6), so what follows it over each receipt below "
               "is the same over a volume that is not lost.")
        read = ("Where step 1 of RB-correlated-hold read no receipt for the request's shard, read "
                "`replacement#<shard>` and the shard record now, as [RB-correlated-hold step 2]"
                "(RB-correlated-hold.md#step-2-read-the-held-receipt) reads them")
        unseen = ("the row reads `RetirementRequested` ahead of the receipt, so the row shows none (`assess` in "
                  "`failover/zone_loop/plan.rs`).")
        first = "Read its request's generation against the shard record's before `held` and the phase."
        for mark in (sent, both, also, why, read, unseen, first):
            with self.subTest("an exit B the rules by the cause choose", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("the receipt's rule ahead of the generation and the phase, in the step's order"):
            places = [exit_of.find(mark) for mark in (sent, both, also, why, read, unseen, first)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        with self.subTest("no route to the rules by the cause that names no receipt"):
            self.assertNotIn("takes the rules above by its cause, and while", exit_of)
        with self.subTest("no rule on the receipt for the requests of the loss rule alone"):
            self.assertNotIn("for a request this rule sends to them", exit_of)
        with self.subTest("an exit B the step names below the receipt's rule"):
            self.assertLess(exit_of.find(first), exit_of.find("Exit B is the one exit that serves it."))
        with self.subTest("the read of RB-correlated-hold step 2 the step follows"):
            self.assertIn("read and decode the receipt ([reading a store record](README.md#reading-a-store-record)): "
                          "its `request` (namespace, shard, generation), `attempt`, `phase`, `held` and `released`. "
                          "Read the shard record `shard#<shard>` beside it, for its generation.",
                          step_field(committed(f"{rd.RUNBOOKS}RB-correlated-hold.md"), "2", "Action"))
        released = ("releases it, behind that procedure's diagnosis: exit B follows the release.")
        only = "That step releases only a volume the diagnosis found lost."
        kept = ("Where no diagnosis found this volume lost, that procedure keeps the hold (its step 3) and no step of "
                "either procedure clears it: take neither exit and escalate to `{escalation_owner}` with the receipt "
                "and the shard record.")
        below = "Where its request's generation is at or below the record's"
        for mark in (released, only, kept, below):
            with self.subTest("a held receipt at `Created` with the spare, behind no finding of a loss", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("the release ahead of the hold that stays, in the step's order"):
            places = [exit_of.find(mark) for mark in (released, only, kept, below)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        hold = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        diagnosis = step_field(hold, "3", "Deviation")
        for mark in ("the provider reports a zone event that can return the volumes: keep the hold",
                     "`{diagnosis_wait}` ends with no diagnosis: keep the hold",
                     "The held volume is not lost on its own evidence",
                     "a latched receipt stays held until a release, and this procedure releases only a volume step 3 "
                     "found lost", "The exit of a held receipt whose volume recovered: `TBD - BLOCKS EXECUTION`."):
            with self.subTest("the hold RB-correlated-hold step 3 keeps", mark=mark):
                self.assertIn(mark, diagnosis)
        with self.subTest("the release RB-correlated-hold step 4 gives"):
            self.assertIn("step 3 concluded the volume is lost", step_field(hold, "4", "Precondition"))
        with self.subTest("the read step 1 of RB-correlated-hold makes behind the row"):
            self.assertIn("Read `replacement#<shard>` of each shard whose row reads `RetirementRequested`",
                          step_field(hold, "1", "Action"))
        with self.subTest("the flip's reads, as step 6 states them"):
            self.assertIn("`flip_for` reads no listing",
                          step_field(committed(f"{rd.RUNBOOKS}RB-retirement.md"), r"6 \(exit B\)", "Retry or reconcile"))
        reconcile = (ROOT / "crates/kestrike/src/failover/reconcile.rs").read_text(encoding="utf-8")
        for code in ("Phase::Issued => return Ok(Prior::Unresolved),",
                     "Prior::Unresolved => return Err(ReconcileError::Conflict),",
                     "self.client.replace(&active, displaced)?;\n        }\n        let receipt = "
                     "self.unheld(after.shard, after.active)?;"):
            with self.subTest("the code the rule is written from", code=code):
                self.assertEqual(reconcile.count(code), 1)
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        request = ("if owner.is_some_and(requests_retirement) {\n            return done(\n                "
                   "ShardState::RetirementRequested,")
        receipt = "if let Some(receipt) = pending(records) {"
        with self.subTest("the plan reads the request ahead of the receipt"):
            self.assertEqual((plan.count(request), plan.count(receipt)), (1, 1))
            self.assertLess(plan.find(request), plan.find(receipt))

    def test_the_committed_retirement_procedure_reads_the_receipt_and_the_loss_again_ahead_of_the_flip(self):
        # Step 3 reads the receipt and, for a loss, the zone's list, and a diagnosis can stand between that read and
        # step 6's flip. The flip reads the receipt at call time and stops only over a held one at `Created` with
        # its target, so a receipt that moved to `Issued` behind step 3's read passes it, and it reads no listing,
        # so a volume that lists `in-use` again is flipped and retired all the same. Step 6's Target proof takes
        # both reads again right before the attempt and before every retry, as step 4 of RB-correlated-hold does
        # for its release, and returns to step 3 where either moved. The repeated list takes step 3's rule on the
        # loss whole: step 3 takes neither exit beside another impaired or lost volume, and step 1 of
        # RB-correlated-hold reads a later tick where its list is incomplete, so a loss taken alone must still
        # stand alone in a whole list. The reread binds nothing: the flip writes the receipt back by an exact-version
        # write only where it records the displaced volume, and the replace step moves `Open` to `Issued` by a
        # write of the receipt alone, so a receipt can move between the proof's read and the flip's shard write.
        # The Action states what the release command must carry of the receipt, beside the approved spare. The
        # flip repeats its round on a lost version condition and its own `fence` can have raised the receipt's
        # version, so a retry is compared with what that write left. `fence` fails only a receipt write that rests
        # on a read from before it, and the shard write conditions the shard record alone, so the Action states the
        # window that stays open up to the shard write. That window stands over a receipt at `Open` alone: `fence`
        # writes only a receipt at `Created` with the displaced volume, over which the replace step writes no
        # `Issued` and a later replacement writes the shard record ahead of its receipt.
        retirement = committed(f"{rd.RUNBOOKS}RB-retirement.md")
        proof = step_field(retirement, r"6 \(exit B\)", "Target proof")
        issued = "a shard-record read issued now holds the request's `(g, owner, E)`"
        again = ("Read now as well, right before this attempt and before every retry of it, `replacement#<shard>` "
                 "beside that shard record, and apply step 3's rule on the receipt to this read, the request's "
                 "generation first and then `held` and the phase")
        why = ("the flip reads the receipt at call time and stops only over a held one at `Created` with its target "
               "(`unheld` in `failover/reconcile.rs`), so a receipt that moved behind step 3's read, as from `Open` "
               "to `Issued`, passes it.")
        loss = ("For an exit B that step 3 chose on a loss, repeat now as well the list of [RB-correlated-hold step 1]"
                "(RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes) and apply step 3's rule on "
                "the loss to it.")
        whole = ("The list is whole, with a value for every volume of its set and a count in `unnamed_volumes`, and "
                 "it still reads the request's volume lost.")
        alone = ("Where step 3 took the loss alone, the volume still stands alone in it, with no other volume "
                 "impaired or lost; and where a diagnosis stood behind the choice, both persons confirm that it "
                 "still applies to the same shard, volume and request.")
        unread = ("`flip_for` reads no listing, so it flips and retires a volume that lists `in-use` or `available` "
                  "again all the same, and it flips over a second volume that turned impaired behind step 3's read, "
                  "where step 3 takes neither exit yet.")
        other = ("An exit B on another ground, as on a retained refusal or a foreign format, says nothing of the "
                 "volume's health and repeats no list.")
        back = ("If the receipt's read no longer admits exit B by that rule, the list is incomplete, it no longer "
                "reads the volume lost, it reads another impaired or lost volume beside a loss step 3 took alone, or "
                "the diagnosis changed, do not run the Action: return to step 3.")
        unbound = ("This read is the operator's check and binds nothing: the Action states what the release command "
                   "must carry of it.")
        for mark in (issued, again, why, unbound, loss, whole, alone, unread, other, back):
            with self.subTest("step 6's Target proof", mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("the reads ahead of the return to step 3, in the proof's order"):
            places = [proof.find(mark)
                      for mark in (issued, again, why, unbound, loss, whole, alone, unread, other, back)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        with self.subTest("no reread that asks the lost reading alone"):
            self.assertNotIn("it still reads the request's volume lost, and where a diagnosis stood", proof)
        choice = step_field(retirement, "3", "Action")
        for mark in ("With that volume alone in the list and no held receipt behind the row: exit B",
                     "With another impaired or lost volume in the list, or a held receipt: take neither exit yet, "
                     "since a zone event can return the volumes and exit B flips the record to the spare for good"):
            with self.subTest("the rule of step 3 on the loss the proof applies again", mark=mark):
                self.assertIn(mark, choice)
        listed = step_field(committed(f"{rd.RUNBOOKS}RB-correlated-hold.md"), "1", "Deviation")
        for mark in ("a volume of the set reads no value: its health is unknown.",
                     "do not count it, and read a later tick before any further step.",
                     "`unnamed_volumes` reads null: the tick's count is incomplete; read a later tick before any "
                     "further step."):
            with self.subTest("the list RB-correlated-hold step 1 reads as incomplete", mark=mark):
                self.assertIn(mark, listed)
        with self.subTest("the reads before every repeat"):
            self.assertIn("The Target proof's reads of the receipt and, for a loss, of the zone's list are taken "
                          "again with them.", step_field(retirement, r"6 \(exit B\)", "Retry or reconcile"))
        with self.subTest("the rule of step 3 the proof applies again"):
            self.assertIn("Read its request's generation against the shard record's before `held` and the phase.",
                          step_field(retirement, "3", "Action"))
        release = step_field(committed(f"{rd.RUNBOOKS}RB-correlated-hold.md"), "4", "Target proof")
        for mark in ("read now, right before this attempt and before every retry of it",
                     "step 1's reads repeated now still show the held volume lost",
                     "If any read moved, is incomplete, or the diagnosis changed, keep the hold and return to step 3.",
                     "both persons confirm that step 3's diagnosis still applies to the same namespace, shard, "
                     "active volume and request"):
            with self.subTest("the proof of RB-correlated-hold step 4 the reads follow", mark=mark):
                self.assertIn(mark, release)
        act = step_field(retirement, r"6 \(exit B\)", "Action")
        spare = ("The release command must carry the approved spare (volume and host) and refuse, before any write, a "
                 "shard read that names another spare, on the first round and on every retry")
        window = ("So a receipt that moves between the Target proof's read and the flip's shard write stops neither "
                  "the flip nor the replace step, and no read of an operator closes that window.")
        carried = ("The release command must carry the receipt the Target proof read as well, its version and phase "
                   "or the fact that no item stood, and compare the receipt with it before the first write of a "
                   "round, of the receipt or of the shard record.")
        retried = ("Where an earlier round's `fence` wrote the receipt, as over one at `Created` with the active "
                   "volume, which step 3 admits, a retry compares the receipt with the version that write left, not "
                   "with the carried one.")
        open_still = ("The comparison narrows the window and does not close it. The write of `fence` fails only a "
                      "receipt write that rests on a read from before that write, and the flip's shard write is an "
                      "exact-version write of the shard record alone (`Client::flip` in `storage/store/client.rs`).")
        moved = ("A replace step that reads a receipt at `Open`, which `fence` does not write, behind the comparison "
                 "and ahead of the shard write still moves it to `Issued`, and the flip commits over it.")
        fenced = ("Over a receipt `fence` wrote, one at `Created` with the volume the flip displaces, no such step "
                  "stands: `create_at` writes no `Issued` over a receipt at `Created`, and a later replacement, "
                  "which finds that volume named in the shard record, writes the shard record by an exact-version "
                  "write ahead of its receipt (`replacement` in `failover/reconcile.rs`), so that write or the "
                  "flip's loses its version condition and a round the flip repeats compares the receipt again.")
        closing = ("Closing the window over a receipt at `Open` takes a shard write that is conditioned on the "
                   "receipt as well, which `Client::flip` is not.")
        for mark in ("TBD - BLOCKS EXECUTION", spare,
                     "The Target proof's reread of the receipt does not bind the flip either.",
                     "`flip_for` reads the receipt at call time (`unheld`) and writes it back, by an exact-version "
                     "write, only where it records the volume the flip displaces (`fence` in "
                     "`failover/reconcile.rs`)",
                     "the replace step moves a receipt from `Open` to `Issued` by an exact-version write of the "
                     "receipt alone (`create_at` in the same file)", window, carried,
                     "`flip_for` repeats its round where the shard write loses its version condition, and each "
                     "round reads the receipt again.", retried,
                     "A receipt that reads otherwise is refused, and the mismatch needs the Target proof again.",
                     open_still, moved,
                     "The plan gives a `RetirementRequested` row no work (`assess` in "
                     "`failover/zone_loop/plan.rs`), so such a step comes from a plan made before the request "
                     "appeared.", fenced, closing):
            with self.subTest("what the release command must carry of the receipt", mark=mark):
                self.assertIn(mark, act)
        with self.subTest("the receipt's requirement behind the spare's, in the Action's order"):
            places = [act.find(mark)
                      for mark in (spare, window, carried, retried, open_still, moved, fenced, closing)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        for mark in ("refuse, before the shard write, a receipt that reads otherwise, on the first round and on "
                     "every retry", "a read from before the flip fail", "or behind `fence`'s write",
                     "Closing the window takes"):
            with self.subTest("no refusal of the flip's own retry and no claim past the write of `fence`", mark=mark):
                self.assertNotIn(mark, act)
        with self.subTest("the receipt step 3 admits and the flip's `fence` writes"):
            self.assertIn("with one at `Created` whose volume the shard record names active or spare",
                          step_field(retirement, "3", "Action"))
        reconcile = (ROOT / "crates/kestrike/src/failover/reconcile.rs").read_text(encoding="utf-8")
        for code in ("if current.held && current.phase == Phase::Created(volume) {\n                return "
                     "Err(ReconcileError::Held);",
                     "if let Some(receipt) = receipt\n            && receipt.value().phase == Phase::Created(volume)"
                     "\n        {\n            self.client.replace(receipt, receipt.value().clone())?;\n        }",
                     "let next = Receipt {\n                    phase: Phase::Issued,\n                    "
                     "..current.clone()\n                };\n                self.client.replace(&read, next)?",
                     "Prior::Named => {\n                                match self.client.replace(&record, "
                     "*record.value()) {\n                                    "
                     "Err(StoreError::Refused(Refusal::Condition)) => continue,\n                                    "
                     "fenced => fenced?,\n                                };\n                            }",
                     "if named(record, made) {\n            return Ok(Prior::Named);\n        }",
                     "if let Phase::Created(volume) = current.phase {\n            if !due {\n                "
                     "return Err(ReconcileError::Stale);\n            }\n            "
                     "return Ok(self.client.read(Key::Volume(volume))?);\n        }",
                     "match self.flip_read(read) {\n                "
                     "Err(ReconcileError::Store(StoreError::Refused(Refusal::Condition))) => {}\n                "
                     "result => return result,\n            }",
                     "let receipt = self.unheld(after.shard, after.active)?;\n        "
                     "self.fence(receipt.as_ref(), read.value().active)?;\n        "
                     "Ok(Flip::Flipped(self.client.flip(&read)?))",
                     "Phase::Issued => return Ok(Prior::Unresolved),"):
            with self.subTest("the code the proof is written from", code=code):
                self.assertEqual(reconcile.count(code), 1)
        client = (ROOT / "crates/kestrike/src/storage/store/client.rs").read_text(encoding="utf-8")
        for code in ("let next = flipped(&read.value).map_err(StoreError::Flip)?;\n        "
                     "self.shard_write(read, &next)?;",
                     "let written = self.exact_one(read, *next);\n        self.settle_one(written)"):
            with self.subTest("the shard write the window is written from", code=code):
                self.assertEqual(client.count(code), 1)

    def test_the_committed_retirement_procedure_takes_no_exit_over_a_held_receipt_one_above_its_record(self):
        # The loop writes a receipt at `Open` with the hold set for a loss beside another impaired or lost volume,
        # and latches an unreleased one held. The flip stops only over a held receipt at `Created` with its
        # target, so over a held one at `Open` it commits, the record reaches the receipt's generation and the
        # plan reads the hold no longer. Step 3's rule by phase admits a receipt at `Open`, so the step reads
        # `held` between the generation and the phase: a held receipt one above the record takes neither exit, for
        # every cause, until RB-correlated-hold has released it behind its diagnosis.
        exit_of = step_field(committed(f"{rd.RUNBOOKS}RB-retirement.md"), "3", "Action")
        first = "Read its request's generation against the shard record's before `held` and the phase."
        above = "A receipt whose request's generation is more than one above the shard record's takes neither exit"
        held = ("A receipt whose request's generation is one above the shard record's and that reads `held: true` is "
                "a correlated hold of the shard's replacement, and it takes neither exit at any phase, for every "
                "cause that chose exit B, until [RB-correlated-hold step 4]"
                "(RB-correlated-hold.md#step-4-release-the-hold) has released it behind that procedure's diagnosis; "
                "the phase decides behind the release.")
        stays = ("That step releases only a volume its diagnosis found lost: where none did, the hold stays and the "
                 "request goes to `{escalation_owner}` with the receipt and the shard record, as below for a held "
                 "receipt at `Created` with the spare.")
        why = ("The loop writes such a receipt at `Open` for a loss beside another impaired or lost volume "
               "(`replacement` in `failover/reconcile.rs`), and the flip stops only over a held one at `Created` "
               "with its target: over a held one at `Open` it commits, the record reaches the receipt's generation, "
               "and the plan reads the hold no longer (`pending`), with no diagnosis made and no release.")
        by_phase = "For every other receipt the phase decides."
        exits = "So take exit B only with no receipt, with one at `Open`"
        for mark in (first, above, held, stays, why, by_phase, exits):
            with self.subTest("a held receipt one above the record", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("the hold between the generation and the phase, in the step's order"):
            places = [exit_of.find(mark) for mark in (first, above, held, stays, why, by_phase, exits)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        with self.subTest("the same hold on the route of a loss"):
            self.assertIn("With another impaired or lost volume in the list, or a held receipt: take neither exit "
                          "yet", exit_of)
        hold = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        with self.subTest("the receipt RB-correlated-hold step 2 takes to its diagnosis"):
            self.assertIn("`held: true`, `released: false`, and the request's generation is one above the shard "
                          "record's.", step_field(hold, "2", "Expected invariant"))
        with self.subTest("the release RB-correlated-hold step 4 gives"):
            self.assertIn("step 3 concluded the volume is lost", step_field(hold, "4", "Precondition"))
        failover = ROOT / "crates/kestrike/src/failover"
        for path, code in (("reconcile.rs", "Decision::Hold(Some(request)) => (request, true),"),
                           ("reconcile.rs", "let latch = hold && !current.released && !current.held;"),
                           ("reconcile.rs", "phase: Phase::Open,\n                        held: hold,"),
                           ("loss.rs", "Some(request) if others == 0 => Decision::Provision(request),\n        "
                            "request => Decision::Hold(request),"),
                           ("reconcile.rs", "if current.held && current.phase == Phase::Created(volume) {"),
                           ("zone_loop/plan.rs", ".filter(|receipt| receipt.request.generation > "
                            "records.record.generation)")):
            with self.subTest("the code the rule is written from", path=path, code=code):
                self.assertEqual((failover / path).read_text(encoding="utf-8").count(code), 1)

    def test_the_committed_retirement_procedure_reads_a_flip_behind_a_request_that_ended_by_itself_as_unreleased(
            self):
        # The plan reads a retirement request ahead of the receipt and gives a shard in that state no replace step,
        # so the loop latches no correlated hold while the request stands. `hold_due` reads each tick's own count of
        # the other impaired and lost volumes, so a request that ends by itself after the other volume recovered
        # leaves nothing that carries the impairment forward, and the loop's own step flips the shard with no hold
        # and no release. Step 3 has the operator read the lists taken while the request stood and treat the flip
        # behind such a span as one made with no release, on the route of a loss beside another impaired volume.
        exit_of = step_field(committed(f"{rd.RUNBOOKS}RB-retirement.md"), "3", "Action")
        route = "With another impaired or lost volume in the list, or a held receipt: take neither exit yet"
        act = ("For a request that ended by itself, with no exit taken, read in each pass of the list taken while it "
               "stood whether another volume of the zone read impaired or lost, and treat the shard's flip behind "
               "such a span as a flip made with no release")
        why = ("since nothing carries the impairment forward: the plan gives the row no replace step while the "
               "request stands, the latch of a correlated hold included")
        count = ("behind the request's end it reads each tick's own count of the other impaired and lost volumes "
                 "(`assess`, `replacements` and `hold_due` in `failover/zone_loop/plan.rs`)")
        flip = ("so once none reads impaired or lost the loop's own step goes on to the flip with no hold, no "
                "release and no diagnosis of the zone")
        record = ("record the span and the flip, record the span as unread where no pass of the list was taken, and "
                  "escalate to `{escalation_owner}` with the lists and the shard record.")
        for mark in (route, act, why, count, flip, record):
            with self.subTest("RB-retirement step 3, a request that ended by itself", mark=mark):
                self.assertEqual(exit_of.count(mark), 1)
        with self.subTest("the reading stands behind the route of a loss beside another volume, in order"):
            places = [exit_of.find(mark) for mark in (route, act, why, count, flip, record)]
            self.assertEqual(places, sorted(places))
            self.assertLess(-1, places[0])
        with self.subTest("the revision that brought the reading"):
            self.assertLessEqual(15, int(header_row(committed(f"{rd.RUNBOOKS}RB-retirement.md"), "Revision")))
        # The request stands ahead of the receipt in `assess`, each arm of `replacements` that plans a step reads
        # `Replacing` or `ReplacementHeld`, and `hold_due` holds only beside another impaired or lost volume.
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        for code in ("        if owner.is_some_and(requests_retirement) {\n            return done(\n                "
                     "ShardState::RetirementRequested,\n                Some(Blocker::RetirementRequested),\n"
                     "            );\n        }\n        if let Some(receipt) = pending(records) {",
                     "                (_, Some(receipt)) if receipt.held => false,\n"
                     "                (ShardState::ReplacementHeld, None) => true,\n"
                     "                (ShardState::Replacing { .. }, Some(_)) if hold_due(records) => true,\n"
                     "                _ if held => false,",
                     "    let unheld = pending(records).is_none_or(|receipt| !receipt.held && !receipt.released);\n"
                     "    lost && judged.others > 0 && unheld"):
            with self.subTest("the code the reading is written from", code=code):
                self.assertEqual(plan.count(code), 1)
        with self.subTest("no arm of `replacements` plans a step for another state"):
            arms = plan[plan.index("            let advances = match (plan.state, receipt) {"):
                        plan.index("            if !advances {")]
            named = [line for line in arms.splitlines() if line.startswith(" " * 16 + "(")]
            self.assertEqual(named[0], " " * 16 + "(_, Some(receipt)) if receipt.held => false,")
            self.assertEqual(len(named), 7)
            for line in named[1:]:
                self.assertRegex(line, r"^ {16}\(ShardState::(Replacing \{ \.\. \}|ReplacementHeld), ")
            self.assertEqual([line.strip() for line in arms.splitlines() if line.startswith(" " * 16 + "_ ")],
                             ["_ if held => false,", "_ => false,"])
        # The case of the zone loop's tests that runs the history: the request over a created receipt beside an
        # impaired volume, and the flip behind the request's end with no hold and no release.
        case = (ROOT / "crates/kestrike/src/failover/zone_loop_tests/replace.rs").read_text(encoding="utf-8")
        for code in ("fn a_retirement_request_over_a_created_receipt_writes_no_hold_beside_an_impaired_volume() {",
                     "\"the loop's own step flips the shard once the request has ended\"",
                     "\"the receipt takes no hold, no release and no further attempt\""):
            with self.subTest("the case that runs the history", code=code):
                self.assertEqual(case.count(code), 1)
        entries = {entry["id"]: entry for entry in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}
        for symbol in ("fn assess", "fn replacements", "pub(crate) fn hold_due"):
            with self.subTest("the index anchors the declarations the reading names", symbol=symbol):
                self.assertIn({"path": "crates/kestrike/src/failover/zone_loop/plan.rs", "symbol": symbol,
                               "sha256": None}, entries["RB-retirement"]["actions"])

    def test_the_committed_retirement_procedure_reads_no_class_of_the_volume_record_from_a_foreign_label(self):
        # A serving authority judges each Report against the pairs it recorded at its activation or at the last
        # owner's poll that read a volume record, and reads no volume record for it. While its deferrals hold fewer
        # than the registrant bound it asks for no flip on a registrant outside those pairs, and the flip comes from
        # an owner's poll over a volume record that classes the registrant unknown. With the deferrals at the bound,
        # a Report that lists one more keeps its trigger and the flip, and so does a Report the parser refuses for
        # one key under two host IDs or for an identity outside the codec. The entry then reads `foreign-registrant`
        # over a registrant the volume record may list or class `Registration::Ended`. So step 3 defines the foreign
        # registrant by the record's class and names no label for it, and holds a request under either foreign label
        # to the label alone where step 2's reads do not show the case.
        text = committed(f"{rd.RUNBOOKS}RB-retirement.md")
        exit_of = step_field(text, "3", "Action")
        case = ("A foreign registrant is one the volume record neither records nor classes `Registration::Ended`, and "
                "the serving owner's removal refuses its key while the record classes it so "
                "(`EndedRefusal::Unknown`), whoever serves. For these two the escalation decides.")
        rule = ("A `foreign-holder` or `foreign-registrant` request is held to the same rule where step 2's reads do "
                "not show its holder to be one the volume record does not list, or its registrant to be one the "
                "record classes unknown: neither label reads the record's class.")
        holder = ("The holder label reads a recorded holder and an unrecorded one alike (`NotSole` in "
                  "`failover/evidence.rs`), and a serving authority whose last recorded set lacks a newly enrolled "
                  "pair asks for the flip on a holder that a later read of the volume record lists.")
        registrant = ("The registrant label reads a registrant outside the set the authority recorded at its "
                      "activation or at the last owner's poll that read a volume record, and it reads a Report the "
                      "parser refuses for one key under two host IDs or for an identity outside the codec "
                      "(`Volume::authority_terminal` in `storage/volume/authority.rs`).")
        within = ("While its deferrals hold fewer than `owner.registrant_max` pairs, the authority asks for no flip "
                  "on such a registrant: the flip then comes from an owner's poll, over a volume record that "
                  "classes the registrant unknown.")
        full = ("The authority asks for the flip itself, and reads no volume record for it, on every Report the parser "
                "refuses in that way and, once its deferrals hold that many pairs, on the Report that lists one more "
                "registrant outside the set.")
        covers = ("So a `foreign-registrant` request can stand over a registrant that a later read of the volume "
                  "record lists or classes `Registration::Ended`.")
        marks = (case, rule, holder, registrant, within, full, covers)
        for mark in marks:
            with self.subTest("RB-retirement step 3, a request under a foreign label", mark=mark):
                self.assertEqual(exit_of.count(mark), 1)
        with self.subTest("the definition ahead of the rule"):
            self.assertLess(-1, exit_of.find(case))
            self.assertLess(exit_of.find(case), exit_of.find(rule))
        with self.subTest("the rule's sentences follow the rule they name, one behind the other"):
            self.assertEqual(exit_of.count("such a request waits on nothing this procedure can name, and the "
                                           "escalation decides. " + " ".join(marks[1:])), 1)
        with self.subTest("the Action names the registrant label in the rule alone"):
            label = "`foreign-registrant`"
            self.assertEqual(exit_of.count(label), sum(mark.count(label) for mark in marks[1:]))
        deviation = step_field(text, "3", "Deviation")
        for mark in ("with the Action's registrant case where those reads show it. They do not always show it, and "
                     "the escalation then carries the label alone.",
                     "Every other registrant cause, one whose case the reads do not show included, waits on nothing "
                     "this procedure can name: the escalation decides."):
            with self.subTest("the Deviation carries the case only where the reads show it", mark=mark):
                self.assertEqual(deviation.count(mark), 1)
        with self.subTest("the revision that brought the rule"):
            self.assertLessEqual(16, int(header_row(text, "Revision")))
        source = ROOT / "crates/kestrike/src"
        terminal = "storage/volume/authority.rs"
        for path, code in (
                # The Report is judged against the recorded set, and a registrant outside it takes a deferral while
                # the deferrals hold fewer than the bound.
                (terminal, "            let recorded = self.authority.recorded.as_deref();"),
                (terminal, "                    None if pending.len() < bounds.registrant_max() as usize => {\n"
                 "                        pending.push((*pair, submitted_at));\n                    }\n"
                 "                    None => within_bound = false,"),
                # Past the bound nothing defers, holds or lapses, so the verdict's refusal keeps its trigger.
                (terminal, "            let within_window = within_bound && unlapsed;"),
                (terminal, "            let deferred = defers && within_window;"),
                (terminal, "                (Err(NotSole::ForeignHolder), Some(holders)) if within_bound => {"),
                (terminal, "                ) if within_bound && (recorded.is_some() || !pre_boundary) => {"),
                (terminal, "            let lapsed = within_bound && !unlapsed && !duplicate && (defers || "
                 "holds.is_some());"),
                # A Report the parser refused has no census: its refusal is the parser's.
                (terminal, "                let refusal = parsed\n                    .as_ref()\n"
                 "                    .err()\n                    .copied()\n                    .flatten()\n"
                 "                    .map(|error| error.refusal());"),
                ("storage/device/reservation.rs",
                 "            Self::DuplicateKey | Self::Identity(_) => NotSole::ForeignRegistrant,"),
                # The judgment is the entry's label, and the refusal's trigger withdraws with the flip.
                (terminal, "            self.authority.registrants = Some(judgment);"),
                ("failover/report.rs", "            NotSole::ForeignRegistrant => Self::ForeignRegistrant,"),
                (terminal, "        let trigger = refusal.and_then(|refusal| retirement(refusal, pre_boundary));"),
                (terminal, "            (Some(trigger), ..) => {\n"
                 "                self.authority_apply(Event::Withdraw(Cause::Report(trigger)));"),
                # The verdict names a registrant outside the caller's pairs, ahead of the own holding.
                ("failover/evidence.rs", "        if census.unknown && read {\n"
                 "            return Err(NotSole::ForeignRegistrant);\n        }\n        if !census.held {"),
                # The owner's poll judges the Report against the volume record it read, withdraws on its trigger,
                # and keeps the deferrals of the pairs that record classes unknown.
                ("failover/poll.rs",
                 "            let admitted = volume.map(|record| record.admitted(report.entries));\n"
                 "            let judged = report.verdict(&census, own, admitted, bounds);"),
                ("host/duties.rs",
                 "                owner.authority_event(Event::Withdraw(cause(retirement.trigger())), now);"),
                (terminal, "                .retain(|(pair, _)| record.registrant(pair) == Registration::Unknown);"),
                # The field's contract: the label reads the pairs of the last read, deferred or not, and a Report
                # the parser refuses in either way, with no registrant judged.
                ("failover/report/contract.json", "a non-holding registrant outside those pairs that no such read "
                 "admitted reads foreign-registrant when no earlier check refuses, deferred or not; a Report the "
                 "parser refuses for one key under two host IDs or for a key or host ID outside the ownership "
                 "identity codec reads foreign-registrant with no registrant judged against those pairs"),
                # The cases that run the two histories with no read of a volume record.
                ("storage/volume/authority_tests.rs",
                 "fn an_unrecorded_registrant_withdraws_after_one_window_or_without_the_own_holding() {"),
                ("storage/volume/authority_tests.rs", "                (true, false) => (\n"
                 "                    ReportTrigger::new(NotSole::ForeignRegistrant).map(Cause::Report),\n"
                 "                    Some(target),\n                ),"),
                ("storage/volume/authority_tests.rs",
                 "fn a_ninth_unrecorded_pair_beside_a_serving_hold_keeps_its_trigger_and_flip() {"),
                ("storage/volume/authority_tests.rs",
                 "fn a_report_refused_at_parse_after_the_boundary_withdraws_with_the_flip_request() {"),
                ("storage/volume/authority_tests.rs", "            Some(ReportError::DuplicateKey),\n"
                 "            NotSole::ForeignRegistrant,\n            None,")):
            with self.subTest("the code the rule is written from", path=path, code=code):
                self.assertEqual((source / path).read_text(encoding="utf-8").count(code), 1)
        with self.subTest("the recorded set is written at the activation and in the owner's poll alone"):
            writes = re.findall(r"^ *((?:\w+\.)*recorded(?:: | = ).*)$",
                                (source / terminal).read_text(encoding="utf-8"), re.M)
            self.assertEqual(writes, ["recorded: None,", "recorded: Some(recorded.into()),",
                                      "a.recorded = Some(next.into_boxed_slice());"])
        entries = {entry["id"]: entry for entry in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}
        with self.subTest("the index anchors the declaration the rule names"):
            self.assertIn({"path": f"crates/kestrike/src/{terminal}",
                           "symbol": "pub(super) fn authority_terminal", "sha256": None},
                          entries["RB-retirement"]["actions"])

    def test_the_committed_procedures_start_an_owners_next_tenure_only_over_a_type_2_report_with_one_host_id_a_key(
            self):
        # The restart's parse refuses a Report of reservation type 1 or 3 to 6, and one that holds a key under two
        # host IDs, at its Report #1 and ahead of its bump, and the restart asks for the retirement again. It
        # refuses the second also where the volume record lists one of the two pairs and classes the other
        # `Registration::Ended`, a table the record's own tests admit. It refuses a row outside the identity codec
        # the same way: an all-zero host ID, also where the row stands alone under an ended attach's key, which the
        # record's membership test would class as ended, and a key whose epoch or incarnation is 0 or the reserved
        # `0xFFFF_FFFF`. So each of the five places that send a registrant cause to the requester's own next tenure
        # names a type-2 reservation, one host ID a key and rows inside the codec among its conditions, and says
        # where a Report that fails one of them goes.
        retirement = committed(f"{rd.RUNBOOKS}RB-retirement.md")
        hold = committed(f"{rd.RUNBOOKS}RB-hold-device.md")
        table = re.search(r"^## A full registrant table\n(.*?)(?=^#)", hold, re.M | re.S)
        self.assertIsNotNone(table)
        refused = "A Report of reservation type 1 or 3 to 6"
        codec = "no row carries an all-zero host ID or a key whose epoch or incarnation is 0 or `0xFFFF_FFFF`"
        sites = (
            ("RB-retirement step 2", step_field(retirement, "2", "Action"),
             "For a `foreign-registrant` request step 4's Action names the tenure that removes the registrant, once "
             "the volume record classes it as an ended attach's, the Report shows a type-2 reservation with this "
             f"owner's pair the one holder, no key stands under two host IDs, and {codec}.",
             "Over a Report of reservation type 1 or 3 to 6, or one with a key under two host IDs, an all-zero host "
             "ID or such a key, that tenure does "
             "not start: this owner's restart refuses such a Report at its Report #1, ahead of its bump (step 5's "
             "Precondition), and the request stands at step 3's escalation."),
            ("RB-retirement step 4, the first case", step_field(retirement, r"4 \(exit A\)", "Action"),
             "At or below `owner.registrant_max`, where the Report shows a type-2 reservation that this owner's pair "
             f"holds, no other row carries this owner's host ID, no key stands under two host IDs, {codec}, and "
             "every other "
             "registrant holds nothing and is a pair the volume record lists or one it classes "
             "`Registration::Ended`: the issuer is this owner's own next tenure.",
             f"{refused}, or one with a key under two host IDs, an all-zero host ID or a key whose epoch or "
             "incarnation is 0 or `0xFFFF_FFFF`, is outside this case: this owner's restart refuses "
             "it at its Report #1, ahead of its bump (step 5's Precondition), and the request takes the rule for "
             "every other case below."),
            ("RB-retirement step 5", step_field(retirement, r"5 \(exit A\)", "Precondition"),
             "both issued right before the restart, show a type-2 reservation, at most `owner.registrant_max` "
             "registrants, this owner's pair the one holder, this owner's host ID on the row of that pair and on no "
             "other, no key under two host IDs, no row with an all-zero host ID, no key whose epoch or incarnation "
             "is 0 or `0xFFFF_FFFF`, and every other registrant a pair the volume record lists or one "
             "that test 4 of "
             "[RB-hold-device step F1](RB-hold-device.md#step-f1-find-the-registration-under-an-ended-key) classes "
             "`Registration::Ended`.",
             f"{refused} puts the table outside this case, and so does one key under two host IDs, also where the "
             "volume record lists one of the two pairs and test 4 classes the other `Registration::Ended`. So does "
             "a row outside the identity codec: one whose host ID is all zeros, also where it stands alone under an "
             "ended attach's key and test 4 classes it `Registration::Ended`, and one whose key holds 0 or "
             "`0xFFFF_FFFF` in its epoch, bits 63 to 32, or in its incarnation, bits 31 to 0 (`Key::decode` in "
             "`failover/identity.rs`). The restart's parse refuses each such Report at its Report #1, ahead of its "
             "bump, and the restart asks for the retirement again as `not-holding` (`ReportError::ReservationType`, "
             "`ReportError::DuplicateKey` and `ReportError::Identity` in `storage/device/reservation.rs`; "
             "`parse_first` in `failover/restart.rs`). With any of them, the request stands at step 3's "
             "escalation: no operator act changes a device's reservation or its registrants (step 4's Action)."),
            ("RB-hold-device, a full registrant table", " ".join(table.group(1).split()),
             "At or below `N_reg`, where the Report shows a type-2 reservation that its pair still holds, its host "
             f"ID stands on no second row, no key stands under two host IDs, {codec}, and every other registrant is "
             "a recorded pair or a registration under an ended key and holds nothing, that owner's own next tenure "
             "is the issuer, and RB-retirement step 5 starts it on step F1's classification.",
             "Over a Report of reservation type 1 or 3 to 6, or one with a key under two host IDs, an all-zero host "
             "ID or such a key, that owner's "
             "restart refuses at its Report #1, ahead of its bump, and asks for the retirement again (RB-retirement "
             "step 5's Precondition)."),
            ("RB-hold-device step F2", step_field(hold, "F2", "Deviation"),
             "Where the Report shows a type-2 reservation and counts at most `N_reg`, the owner's pair holds, no "
             f"other row carries the owner's host ID, no key stands under two host IDs, {codec}, and step F1 reads "
             "every "
             "other registrant as a pair the record lists or as `Registration::Ended`, none of them holding, the "
             "owner's own next tenure is the issuer:",
             "Where the Report shows a reservation of type 1 or 3 to 6, a key under two host IDs, an all-zero host "
             "ID or a key whose epoch or incarnation is 0 or `0xFFFF_FFFF`, the owner's "
             "restart refuses it at its Report #1, ahead of its bump, and asks for the retirement again "
             "(RB-retirement step 5's Precondition): stop, and the request stands at that escalation as well."))
        for site, text, conditions, refusal in sites:
            with self.subTest("the conditions stand once among the site's conditions", site=site):
                self.assertEqual(text.count(conditions), 1)
            with self.subTest("the site says once where a Report that fails one of them goes", site=site):
                self.assertEqual(text.count(refusal), 1)
            with self.subTest("the conditions stand ahead of the refused Reports", site=site):
                self.assertLess(-1, text.find(conditions))
                self.assertLess(text.find(conditions), text.find(refusal))
        gate = sites[2][1]
        with self.subTest("step 5 names the refused Reports behind the second own row and ahead of the blocked read"):
            own_row = "under that step's rule for a `duplicate-own-record` cause. "
            blocked = " That Report's read is `TBD - BLOCKS EXECUTION` (step F1)"
            self.assertEqual(gate.count(own_row + sites[2][3] + blocked), 1)
        for name, text, revision in (("RB-retirement", retirement, 18), ("RB-hold-device", hold, 15)):
            with self.subTest("the revision that brought the conditions", runbook=name):
                self.assertLessEqual(revision, int(header_row(text, "Revision")))
        source = ROOT / "crates/kestrike/src"
        parser, restart, rows = "storage/device/reservation.rs", "failover/restart.rs", "failover/restart_tests.rs"
        codec_source = "failover/identity.rs"
        for path, code in (
                # The parse reads types 0 and 2 and refuses every other type byte. The refusal of a type NVMe defines
                # rests on an observed Report, and so does the refusal of one key under two host IDs.
                (parser, "        0 => ReservationType::None,\n        2 => ReservationType::ExclusiveAccess,\n"
                 "        value => return Err(ReportError::ReservationType(value)),"),
                (parser, "            Self::ReservationType(1 | 3..=6) => NotSole::ReservationType,"),
                (parser, "    if entries.windows(2).any(|pair| {\n"
                 "        pair[0].pair.key == pair[1].pair.key && pair[0].pair.exhid != pair[1].pair.exhid\n"
                 "    }) {\n        return Err(ReportError::DuplicateKey);\n    }"),
                (parser, "            Self::DuplicateKey | Self::Identity(_) => NotSole::ForeignRegistrant,"),
                # The parse decodes each row's key and host ID through the identity codec and refuses the Report on
                # the first value outside it: a key's epoch, bits 63 to 32, then its incarnation, bits 31 to 0,
                # each at 0 or `0xFFFF_FFFF`, and an all-zero host ID.
                (parser, "        let key = Key::decode(raw).map_err(ReportError::Identity)?;"),
                (parser, "        if exhid == [0; 16] {\n"
                 "            return Err(ReportError::Identity(IdentityError::ExhidZero));\n        }"),
                (codec_source, "        0 => Err(IdentityError::Zero(field)),\n"
                 "        0xFFFF_FFFF => Err(IdentityError::Reserved(field)),"),
                (codec_source, "        let epoch = Epoch::new((raw >> 32) as u32)?;\n"
                 "        let incarnation = Incarnation::new(raw as u32)?;"),
                ("failover/evidence.rs", "            Self::Unreadable => false,\n            Self::Excess\n"
                 "            | Self::ReservationType\n            | Self::DuplicateOwnRecord\n"
                 "            | Self::ForeignHolder\n            | Self::ForeignRegistrant\n"
                 "            | Self::NotHolder => true,"),
                # The restart parses Report #1 ahead of its admission and its bump, and an observed refusal there
                # asks for the flip.
                (restart, "            parse_first(own, &first, self.limits, &self.bounds, &mut entries)\n"
                 "                .map_err(|refusal| refuse(Check::NotHolding(refusal)))?;"),
                (restart, "    parse_extended_report(bytes, limits, 0, entries).map_err(|error| error.refusal())"),
                (restart, "        Check::NotHolding(refusal) | Check::NotSole(refusal) if refusal.observed() => {\n"
                 "            Disposition::Flip"),
                # The record classes a second host ID under a listed ended pair's spent key as ended.
                ("failover/records.rs", "        match self.spent_key(pair.key) {\n"
                 "            true => Registration::Ended,"),
                # The rows that run the two refusals at the restart, and the case that holds the second row's premise.
                (rows, '        "Report #1 two host IDs under an ended key",\n'
                 '        "Report #2 two host IDs under an ended key",\n'
                 "        Some(NotSole::ForeignRegistrant),\n        || with_ended_twin().0,"),
                (rows, '        ("Report #1 rtype 1", 1),\n        ("Report #1 rtype 3", 3),\n'
                 '        ("Report #1 rtype 4", 4),\n        ("Report #1 rtype 5", 5),\n'
                 '        ("Report #1 rtype 6", 6),'),
                (rows, "        let mut row = report_row(name, Some(NotSole::ReservationType), ReportStep::First);\n"
                 "        row.card.rtype = rtype;"),
                (rows, "fn each_host_id_under_an_ended_key_alone_passes_the_restart() {"),
                (rows, "    assert_eq!(record.registrant(&late), Registration::Recorded);\n"
                 "    assert_eq!(record.registrant(&twin), Registration::Ended);"),
                # The rows that run a Report outside the codec at the restart, each over the table of the own pair
                # holding beside one late Register under an ended key, and the case that ties each row to its
                # identity error.
                (rows, '    ("Report #1 all-zero host ID under an ended key", |bytes| {\n'
                 "        bytes[144..160].fill(0)\n    }),"),
                (rows, '    ("Report #1 key with epoch 0", |bytes| {\n        bytes[140..144].fill(0)\n    }),'),
                (rows, '    ("Report #1 key with epoch 0xFFFF_FFFF", |bytes| {\n'
                 "        bytes[140..144].fill(0xFF)\n    }),"),
                (rows, '    ("Report #1 key with incarnation 0", |bytes| {\n'
                 "        bytes[136..140].fill(0)\n    }),"),
                (rows, '    ("Report #1 key with incarnation 0xFFFF_FFFF", |bytes| {\n'
                 "        bytes[136..140].fill(0xFF)\n    }),"),
                (rows, "    for (name, raw) in OUTSIDE_THE_CODEC {\n"
                 "        let mut row = report_row(name, Some(NotSole::ForeignRegistrant), ReportStep::First);\n"
                 "        let (ended, late) = with_ended_late();\n        row.volume = ended;"),
                (rows, "        row.card.raw = Some(raw);"),
                (rows, "fn each_row_outside_the_codec_refuses_the_parse_with_its_identity_error() {"),
                (rows, "            Some(ReportError::Identity(error)),")):
            with self.subTest("the code the sentences are written from", path=path, code=code):
                self.assertEqual((source / path).read_text(encoding="utf-8").count(code), 1)
        entries = {entry["id"]: entry for entry in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}
        with self.subTest("the index anchors the declaration step 5 names in the parser"):
            self.assertIn({"path": f"crates/kestrike/src/{parser}", "symbol": "pub enum ReportError",
                           "sha256": None}, entries["RB-retirement"]["actions"])
        with self.subTest("the index anchors the declaration step 5 names in the identity codec"):
            self.assertIn({"path": f"crates/kestrike/src/{codec_source}", "symbol": "pub fn decode",
                           "sha256": None}, entries["RB-retirement"]["actions"])

    def test_the_committed_device_guide_records_no_end_of_a_lost_volume_on_a_status_that_can_leave_it_uncounted(self):
        # The count leaves out the active volume of a shard the tick did not read, whose row reads `Unobserved`, and
        # the alarm row's guard holds a record whose store read was incomplete and whose count is not above 0. A
        # tick with no whole volume listing judges no volume's health, and the run of `error` listings starts again
        # behind it, so the volume reads impaired until the run is whole. So step G1 records no end on such a
        # status while the listing shows a volume in state `error`. A volume in `error` with no status value, which
        # reads `insufficient-data` or which the status listing leaves out, has no health on a whole listing: its
        # run starts again, the count takes it as unknown and its row reads no state the step names. The step
        # keeps the page open on that status too. EC2 names `insufficient-data` among the values of a volume's status
        # checks, so the closing sentence asks of every such volume status checks the reply holds and that read
        # another value: a reading of "a status value" by EC2's term would end the page on the status the step keeps.
        text = committed(f"{rd.RUNBOOKS}RB-route-device.md")
        ended = step_field(text, "G1", "Deviation")
        with self.subTest("no end on the absence of a retirement request alone"):
            self.assertNotIn("With no such row, or with no volume in state `error`", ended)
        closing = ("On a status that reads none of these, where that reply holds status checks other than "
                   "`insufficient-data` for each volume the listing shows in state `error`, record the condition as "
                   "ended.")
        for mark in ("a status does not show the end where a row reads `Unobserved` or `VolumeImpaired`",
                     "keep the page open and read the next status", "`plan` in `failover/zone_loop/plan.rs`",
                     "`Builder::shard`", "guard on `zones.flags.store`", "`failover/report/alarms.json`",
                     "`VolumeMemory::health` in `failover/zone_loop/evidence.rs`", "`volume_health`", closing):
            with self.subTest(mark=mark):
                self.assertIn(mark, ended)
        with self.subTest("no end on the rows' states alone"):
            self.assertNotIn("On a status that reads none of these, record the condition as ended.", ended)
        with self.subTest("no end on a status value that can read `insufficient-data`"):
            self.assertNotIn("with a status value for each volume", ended)
        unvalued = ("Nor does a status show the end while a volume the listing shows in state `error` has no status "
                    "value")
        kept = "or that reply leaves the volume out: keep the page open and read the next status"
        for mark in (unvalued,
                     "where its status checks read `insufficient-data` in the `describe-volume-status` reply of this "
                     "step's Action", kept, "`error_run` in the same file",
                     "Where it is a shard's active volume, the count takes it as unknown, not as lost "
                     "(`Builder::shard`)", "`assess` in `failover/zone_loop/plan.rs`",
                     "so the shard's row reads none of the states this step names while the volume stands in `error`"):
            with self.subTest("a volume in `error` with no status value", mark=mark):
                self.assertIn(mark, ended)
        with self.subTest("a volume in `error` with no status value, in the step's order"):
            self.assertLess(-1, ended.find(unvalued))
            self.assertLess(ended.find(unvalued), ended.find(kept))
            self.assertLess(ended.find(kept), ended.find(closing))
        with self.subTest("the reply the step reads the status value in"):
            self.assertIn("their status checks with `describe-volume-status` under the same zone filter",
                          step_field(text, "G1", "Action"))
        crates = ROOT / "crates"
        for path, code in (("kestrike-aws/src/ec2/volumes.rs",
                            "status: status.unwrap_or(VolumeStatus::InsufficientData),"),
                           ("kestrike-aws/src/ec2/volumes.rs",
                            '"insufficient-data" => VolumeStatus::InsufficientData,'),
                           ("kestrike/src/failover/zone_loop/evidence.rs",
                            "VolumeStatus::InsufficientData => None,"),
                           ("kestrike/src/failover/zone_loop/evidence.rs",
                            "VolumeStatus::Ok => Some(true),\n        VolumeStatus::Warning | VolumeStatus::Impaired "
                            "=> Some(false),"),
                           ("kestrike/src/failover/zone_loop/evidence.rs",
                            "let condition = condition?;\n    let ok = status_ok(condition.status)?;\n"),
                           ("kestrike/src/failover/zone_loop/evidence.rs",
                            "if condition.state != ListedVolumeState::Error || status_ok(condition.status).is_none() "
                            "{\n        return 0;\n    }"),
                           ("kestrike/src/failover/zone_loop/plan.rs", "Some(Health::Available) | None => {}"),
                           ("kestrike/src/failover/report/status/build.rs",
                            "count_one(&mut self.part.volumes[health_at(records.judgement.health)]);"),
                           ("kestrike/src/failover/report/status/part.rs", "None => unjudged,")):
            with self.subTest("the code the case is written from", path=path, code=code):
                self.assertEqual((crates / path).read_text(encoding="utf-8").count(code), 1)
        # The guard holds a record whose store read was incomplete, so the alarm stands whatever EC2 lists, and a
        # tick with no whole volume listing judges no health, so its count says nothing of the volume: the step
        # reads both flags ahead of the listing, and its exit on a listing with no volume in `error` follows them.
        store = "A status on which either reads false shows no end, whatever the listing shows"
        clean = "With both true and no volume in state `error` in the listing, record the condition as ended."
        for mark in ("Read `complete.store` and `complete.volumes` ahead of the listing.", store, clean,
                     "so it counts none as lost while the volume stands as it was"):
            with self.subTest("the store guard ahead of the listing", mark=mark):
                self.assertIn(mark, ended)
        with self.subTest("the store guard ahead of the listing, in the step's order"):
            self.assertLess(ended.find(store), ended.find(clean))
            self.assertNotIn("With no volume in state `error` in the listing, record the condition as ended.", ended)
        row = next(row for row in json.loads(committed(ALARMS))["rows"] if row["id"] == "volume-lost")
        with self.subTest("the guard the step states"):
            self.assertEqual(row["guard"], [{"field": "zones.flags.store", "in": [False]}])

    def test_the_committed_ownership_guide_routes_a_foreign_enumeration_by_the_flip_request(self):
        # The entry carries the listing's check whatever the poll decided, and the alarm reads no `entries.flip`. A
        # poll that deposes the holder first, a successor observation and a planned exit each leave the label beside
        # a clear flip bit, a tenure RB-retirement does not admit. So the row branches on the bit, as the
        # `registrant-foreign` row does.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-ownership.md"), "enumeration-foreign")
        assert cells is not None
        for mark in ("`owner_listing` in `failover/poll.rs`", "`owner_poll` in `storage/volume/authority.rs`",
                     "`flip_open` in `failover/serving.rs`"):
            with self.subTest("Means", mark=mark):
                self.assertIn(mark, cells[2])
        with self.subTest("Read first"):
            self.assertIn("`entries.withdrawal`", cells[3])
        # A hold whose flip closed behind it keeps its label beside `entries.flip` false, and steps R1, U1 and L1
        # admit such an entry by `entries.withdrawal`. So the row routes those three labels to the held sections,
        # as the `registrant-foreign` row does, and every other withdrawal to the section on a withdrawn tenure.
        held = [("RB-blocker.md", "a-recorded-holder-hold"), ("RB-blocker.md", "a-restart-that-finds-nobody-holding"),
                ("RB-blocker.md", "a-tenure-withdrawn-on-an-unverified-registrant")]
        section = ("RB-blocker.md", "a-tenure-withdrawn-with-no-flip-request-and-no-hold")
        for branch, links in (("`entries.flip` true", [("RB-retirement.md", "")]), ("`entries.flip` false", held),
                              ("Any other withdrawal", [section])):
            with self.subTest("Procedure", branch=branch):
                self.assertEqual([GUIDE_LINK.findall(part) for part in sentences(cells[4]) if branch in part],
                                 [links])
        blocker = committed(f"{rd.RUNBOOKS}RB-blocker.md")
        for step, label in (("R1", "recorded-holder"), ("U1", "unheld"), ("L1", "unverified")):
            with self.subTest("the held sections admit the entry by its withdrawal", step=step):
                self.assertRegex(step_field(blocker, step, "Precondition"),
                                 rf"`entries\.withdrawal` `{label}` with `entries\.flip` false")

    def test_the_committed_blocker_runbook_admits_a_foreign_enumeration_with_no_flip_request_to_step_w1(self):
        # The ownership guide sends an `enumeration-foreign` entry with `entries.flip` false to the section on a
        # tenure withdrawn with no flip request and no hold. The entry's registrant label can read clean, so the
        # section, its step W1 and the header admit the entry by its `entries.enumeration` label.
        text = committed(f"{rd.RUNBOOKS}RB-blocker.md")
        with self.subTest("step W1 Precondition"):
            self.assertIn("or the entry reads `entries.enumeration` `foreign` or `duplicate`, `entries.flip` false and "
                          "an `entries.withdrawal` other than those three", step_field(text, "W1", "Precondition"))
        with self.subTest("Entry points"):
            self.assertIn("`enumeration-foreign` with `entries.flip` false (page), through the ownership guide, by its "
                          "`entries.withdrawal` as the three `registrant-foreign` entries before it",
                          header_row(text, "Entry points"))
        with self.subTest("Applies to / excludes"):
            self.assertIn("or under an attachment listing that reads `foreign` or `duplicate`",
                          header_row(text, "Applies to / excludes"))
        section = text.partition("## A tenure withdrawn with no flip request and no hold")[2]
        section = " ".join(section.partition("### Step W1")[0].split())
        for mark in ("`enumeration-foreign` (page), from the ownership guide, with `entries.flip` false and an "
                     "`entries.withdrawal` other than those three",
                     "`owner_listing` in `failover/poll.rs`", "`Machine::flip_open` in `failover/serving.rs`"):
            with self.subTest("the section's opening", mark=mark):
                self.assertIn(mark, section)
        row = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-ownership.md"), "enumeration-foreign")
        assert row is not None
        with self.subTest("the row links the section the entry is admitted to"):
            self.assertIn(("RB-blocker.md", "a-tenure-withdrawn-with-no-flip-request-and-no-hold"),
                          GUIDE_LINK.findall(row[4]))

    def test_the_committed_deploy_guide_blocks_the_sealed_schema_count_and_the_return_of_a_host_outside_the_format_set(
            self):
        # `status.json` prints no refusal count, so the row's first read is a field of the sealed status alone, whose
        # read is blocked. A rollback is refused while a fresh report names a build outside the release's format
        # sets, and a host whose reports the loop refuses leaves the gate held, so RB-rollback returns no such host:
        # the row links it only where it states the refusal. The gate's state is read from `status.json` too.
        text = committed(f"{rd.RUNBOOKS}RB-route-deploy.md")
        cells = decision_cells(text, "report-schema")
        assert cells is not None
        count = cells[3].partition("`gate`")[0]
        for mark in ("`status.sealed`", rd.TBD, "carries no count"):
            with self.subTest("Read first, the count", mark=mark):
                self.assertIn(mark, count)
        with self.subTest("Read first, the gate"):
            self.assertIn("`gate.state`", cells[3].partition("`gate`")[2])
        rollback = [part for part in sentences(cells[4]) if ("RB-rollback.md", "") in GUIDE_LINK.findall(part)]
        with self.subTest("Procedure, the one sentence that links RB-rollback"):
            self.assertEqual(len(rollback), 1)
        for mark in ("`digest` or `incompatible`", "`Gate::start` in `failover/rollout/gate.rs`", "Global abort",
                     "`Gate::unknown_build`", "`stale`"):
            with self.subTest("Procedure, the refusal", mark=mark):
                self.assertIn(mark, "".join(rollback))
        # A report refused for its schema replaces no accepted report, so the gate reads the host by its last
        # accepted report while that one is fresh: the build the host ran before, for which it refuses nothing and
        # holds no `stale`. The row states that window between the refusal and the `stale` hold.
        for mark in ("`ZoneLoop::intake` in `failover/zone_loop/observe.rs`",
                     "while the host's last accepted report, from the build it ran before, is still fresh",
                     "holds no `stale` for it", "`Gate::candidates`", "while it holds no restart of that host"):
            with self.subTest("Procedure, the window of the retained report", mark=mark):
                self.assertIn(mark, "".join(rollback))
        with self.subTest("Procedure, no rollback is ruled out for every case"):
            self.assertNotIn("A rollback does not return it", cells[4])
        for mark in ("`ZoneLoop::gate_view` in `failover/zone_loop/deploy.rs`", "one fresh window",
                     "name the three cases in the escalation"):
            with self.subTest("Procedure, the window's end", mark=mark):
                self.assertIn(mark, cells[4])
        returned = [part for part in sentences(cells[4]) if "outside the format set" in part]
        for mark in (rd.TBD, "`{escalation_owner}`"):
            with self.subTest("Procedure, the host's return", mark=mark):
                self.assertIn(mark, "".join(returned))
        halted = decision_cells(text, "wave-halted")
        assert halted is not None
        for mark in ("`status.json`", "`gate.state`", "`gate.reason`"):
            with self.subTest("`wave-halted`, Read first", mark=mark):
                self.assertIn(mark, halted[3])
        with self.subTest("step G1 Deviation"):
            self.assertIn("an alarm record carries none", step_field(text, "G1", "Deviation"))

    def test_the_committed_control_plane_guide_reads_a_null_directory_version_and_an_instance_listing_short_beside_others(
            self):
        # `status.json` prints the version of the directory the tick admitted, so it reads null on every tick whose
        # directory read failed or was refused, and the loop fills the shard rows of such a tick from the directory
        # it last admitted: before the first admission there is no row to read a source from. On this tree `reports`
        # reads false beside every incomplete instance listing while the directory lists a host in the zone.
        action = step_field(committed(f"{rd.RUNBOOKS}RB-route-control-plane.md"), "G1", "Action")
        with self.subTest("the instance listing, not alone"):
            self.assertNotIn("`instances` false alone", action)
        for mark in ("`instances` false, alone or beside `reports` or `volumes` and short of all four",
                     "`directory_version` null", "`Context::of` in `crates/kestrike-reconciler/src/status.rs`",
                     "has admitted no directory in this run",
                     "`read_directory` in `crates/kestrike-reconciler/src/run.rs`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, action)

    def test_the_committed_network_guide_blocks_the_sealed_count_and_the_partition_read_and_ends_at_an_observation(
            self):
        # `status.json` prints no count of self-suspecting hosts, so the zone row's first read is a field of the
        # sealed status alone, whose read is blocked. A host's partition is a field of the directory, which the read
        # role cannot read, so the step that lists a host's partition marks that read blocked for both rows. The zone
        # row ends at an observation, which the header's Outcome and Verification rows admit.
        text = committed(f"{rd.RUNBOOKS}RB-route-network.md")
        cells = decision_cells(text, "self-suspect-zone")
        assert cells is not None
        for mark in ("`status.sealed`", rd.TBD, "carries no count"):
            with self.subTest("Read first", mark=mark):
                self.assertIn(mark, cells[3])
        action = step_field(text, "G1", "Action")
        with self.subTest("step G1 Action, the listing of the zone's hosts and the partition of each"):
            self.assertEqual(action.count(rd.TBD), 2)
        with self.subTest("step G1 Action"):
            self.assertIn("record that the partitions were not read", action)
        with self.subTest("step G1 Deviation"):
            self.assertIn("While the partitions are unread", step_field(text, "G1", "Deviation"))
        # The zone row's count is unread while the sealed read is blocked, so the step's target proof for the row
        # is the zone of the alarm's series and no status that names a count.
        proof = step_field(text, "G1", "Target proof")
        for mark in ("`self-suspect-zone`: the zone of the alarm's series",
                     "The count is the sealed status's and is unread while that read is blocked"):
            with self.subTest("step G1 Target proof", mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("step G1 Target proof, no status that names a count"):
            self.assertNotIn("the status names the zone and a count", proof)
        for row in ("Outcome", "Verification"):
            with self.subTest(row):
                self.assertIn("observation", header_row(text, row))
        note = " ".join(text.rpartition("### Step G2")[2].split())
        with self.subTest("the closing note names the gauge that reads 0"):
            self.assertIn("`zones.hosts.self_suspect` reads 0 there and `self-suspect-zone` stays quiet", note)

    def test_the_committed_ownership_guide_blocks_the_sealed_budget_gauges_and_escalates_with_the_alarm_record(self):
        # `status.json` prints no budget field, so each budget row's gauge is a field of the sealed status alone,
        # whose read is blocked beside the decoder that would name the shard. The alarm record holds no value, so
        # the escalation carries the record itself and waits for neither read.
        text = committed(f"{rd.RUNBOOKS}RB-route-ownership.md")
        for alarm in ("budget-attempts", "budget-generation"):
            cells = decision_cells(text, alarm)
            assert cells is not None
            with self.subTest("Read first, the gauge is sealed", alarm=alarm):
                self.assertIn("which only `status.sealed` holds", cells[3])
            with self.subTest("Read first, the sealed read and the decoder are blocked", alarm=alarm):
                self.assertEqual(cells[3].count(rd.TBD), 2)
            with self.subTest("Procedure", alarm=alarm):
                self.assertIn("with the alarm record, which waits neither for the gauge's value nor for", cells[4])
                self.assertNotIn("with the gauge", cells[4])

    def test_the_committed_ownership_guide_states_which_listed_ended_pair_the_owner_drops(self):
        # Beside the ended entry, the owner drops a recorded pair only when it saw that entry ended before it
        # submitted the Report that shows the pair's key absent, and the shard record its view read names the pair's
        # host neither owner nor standby. A named host's pair stays recorded, and so does every pair while that
        # shard read fails.
        text = committed(f"{rd.RUNBOOKS}RB-route-ownership.md")
        listed = " ".join(text.partition("- **Listed:**")[2].partition("- **Not listed:**")[0].split())
        for mark in ("saw the entry ended before it submitted that Report",
                     "EndOrder, `owner_reclaim` in `storage/volume/authority.rs`",
                     "NAMED-PAIR-KEPT, `droppable` in `host/duties.rs`",
                     "a pair of a host the record names owner or standby, and every pair while that shard read fails, "
                     "stay recorded"):
            with self.subTest(mark=mark):
                self.assertIn(mark, listed)

    def test_the_committed_telemetry_guide_counts_a_host_with_no_report_advance_silent_and_blocks_the_sealed_gauge(
            self):
        # The loop reads a host silent while its memory holds no report advance, and a host's first accepted report
        # sets a baseline and stamps none, so a host with one accepted report counts. `status.json` prints no such
        # gauge: it is a field of the sealed status alone, whose read is blocked beside the host listing.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-telemetry.md"), "host-silent")
        assert cells is not None
        for mark in ("that have no report advance", "`ReportMemory::advance` in `failover/zone_loop/evidence.rs`",
                     "a host with one accepted report counts", "which only `status.sealed` holds"):
            with self.subTest("Read first", mark=mark):
                self.assertIn(mark, cells[3])
        with self.subTest("Read first, the sealed read and the host listing are blocked"):
            self.assertEqual(cells[3].count(rd.TBD), 2)
        with self.subTest("Read first, a host with a report can count"):
            self.assertFalse(cells[3].endswith("or that have no report"))

    def test_the_committed_telemetry_guide_states_when_each_silent_row_fires_once_the_warm_up_hold_ends(self):
        # The end of the warm-up hold lifts a guard and fires nothing by itself. `shard-silent` needs a silent class
        # on six statuses. `host-silent` needs a host the directory does not retire: with none the gauge has no
        # population and reads null, which the row's `missing` reads quiet.
        text = committed(f"{rd.RUNBOOKS}RB-route-telemetry.md")
        note = " ".join(text.rpartition("### Step G2")[2].split())
        with self.subTest("no fire promised at the hold's end"):
            self.assertNotIn("the two rows then fire", note)
        for mark in ("`zones.classes.silent` is above 0 on six statuses in a row",
                     "lists a host in the zone that it does not retire",
                     "`Builder::host` in `failover/report/status/build.rs`", "`missing` is `quiet`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, note)

    def test_the_committed_standby_capacity_guide_reads_the_fresh_need_count_as_sealed_and_over_every_read_shard(self):
        # The status counts a fresh need for every shard the tick read, with no test of the row's state, and the plan
        # returns six states before it reads the need. So the count covers rows of those states, and the bound it
        # gives on the undecided rows includes them. `status.json` prints no need count: the field is the sealed
        # status's alone, whose read is blocked.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md"), "need-fresh")
        assert cells is not None
        count = sentences(cells[3])[0]
        for mark in ("`zones.needs.fresh`, which only `status.sealed` holds", rd.TBD, "carries no count"):
            with self.subTest("Read first, the sentence that names the count", mark=mark):
                self.assertIn(mark, count)
        with self.subTest("Read first, the bound rests on a count that is unread"):
            self.assertIn("That bound is unread while the read of the sealed status is blocked: record each "
                          "undecided row as undecided, and take no number of fresh rows from it", cells[3])
        for state in ("RetirementRequested", "Replacing", "ReplacementHeld", "ReplacementExhausted", "LossUnconfirmed",
                      "VolumeImpaired"):
            with self.subTest("Read first, a state the plan returns before the need", state=state):
                self.assertIn(f"`{state}`", cells[3])
        for mark in ("`Builder::shard` in `failover/report/status/build.rs`", "`assess`",
                     "is an upper bound on the fresh rows among all the undecided rows"):
            with self.subTest("Read first", mark=mark):
                self.assertIn(mark, cells[3])

    def test_the_committed_standby_capacity_guide_routes_a_shard_past_the_target_by_its_state_ahead_of_its_blocker(
            self):
        # The plan returns six states before it reads the need, each with the blocker of its state or, for
        # `Replacing`, with none, and the exposure clock of such a shard runs while it has no enrolled standby. So
        # `no-standby-past-target` fires for a shard in each of them, and none of those blockers names a procedure
        # of the cell: the cell routes such a row by its state, ahead of the blocker routes. `Initial` precedes the
        # need as well and reads `unneeded`, which the row does not count.
        text = committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md")
        cells = decision_cells(text, "no-standby-past-target")
        assert cells is not None
        lone = [("RB-correlated-hold.md", "a-volume-lost-alone")]
        routes = {"RetirementRequested": [("RB-retirement.md", "")],
                  "ReplacementHeld": [("RB-correlated-hold.md", "")], "Replacing": lone, "LossUnconfirmed": lone,
                  "ReplacementExhausted": [("RB-correlated-hold.md", "an-exhausted-generation")],
                  "VolumeImpaired": [("RB-hold-device.md", "an-impaired-volume")]}
        by_state, opener, by_blocker = cells[4].partition("In every other state the blocker names it:")
        with self.subTest("Procedure, each state's route stands ahead of the blocker routes"):
            self.assertEqual(named_routes(by_state), routes)
        with self.subTest("Procedure, the blocker routes follow for every other state"):
            self.assertTrue(opener)
        # `LossUnconfirmed` is the blocker of `StandbyUnknown` and `NoCandidate` rows too, which end at the
        # observation: a blocker route under that name would send them to the procedure of a lone loss.
        with self.subTest("Procedure, no blocker route bears the name of a state routed ahead of it"):
            self.assertEqual(sorted(named_routes(by_blocker).keys() & routes.keys()), [])
        with self.subTest("Procedure, a row that neither its state nor its blocker routes is an observation"):
            self.assertTrue(by_blocker.endswith("; otherwise observation."))
        source = ROOT / "crates/kestrike/src/failover"
        plan = (source / "zone_loop/plan.rs").read_text(encoding="utf-8")
        with self.subTest("the states the plan returns ahead of the need are the states the cell routes"):
            self.assertEqual(plan.count("    fn assess("), 1)
            ahead = plan.partition("    fn assess(")[2].partition("need_of(")[0]
            self.assertEqual(set(re.findall(r"ShardState::(\w+)", ahead)) - {"Initial"}, set(routes))
        with self.subTest("the code that keeps an `Initial` row out of the row's count"):
            build = (source / "report/status/build.rs").read_text(encoding="utf-8")
            self.assertEqual(build.count("ShardState::Initial => Standby::Unneeded,"), 1)
        for field, mark in (("Action", "Where the row names one for the shard row's `state`"),
                            ("Action", "read the `blocker` routes only for a shard row in another state"),
                            ("Deviation", "Under `no-standby-past-target` a shard row reads so only where neither its `state` "
                             "nor its `blocker` names a procedure")):
            with self.subTest("step G2 opens the state's procedure first", field=field, mark=mark):
                self.assertIn(mark, step_field(text, "G2", field))
        # The `need-fresh` row sends a row of the six states to its own state's procedure and reads every
        # undecided row again through this cell, so its reference names the order the cell routes in.
        fresh = decision_cells(text, "need-fresh")
        assert fresh is not None
        with self.subTest("the `need-fresh` row reads an undecided row again in the same order"):
            self.assertIn("read again by its state and then its blocker, as the `no-standby-past-target` row "
                          "reads it", fresh[4])

    def test_a_run_of_routes_is_read_by_the_variants_each_clause_names_ahead_of_its_link(self):
        lone, held = ("RB-correlated-hold.md", "a-volume-lost-alone"), ("RB-correlated-hold.md", "")
        by_state = ("The shard row's `state` names it first (`assess` in `failover/zone_loop/plan.rs`): `Replacing` "
                    "or `LossUnconfirmed` [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone); "
                    "`ReplacementHeld` [RB-correlated-hold](RB-correlated-hold.md).")
        self.assertEqual(named_routes(by_state),
                         {"Replacing": [lone], "LossUnconfirmed": [lone], "ReplacementHeld": [held]})
        # A cell that routes by the blocker alone names no state, and its last clause names no variant.
        by_blocker = "The blocker names it: `CensusFull` [RB-census](RB-census.md); otherwise observation."
        self.assertEqual(named_routes(by_blocker), {"CensusFull": [("RB-census.md", "")]})
        # A variant with no link is routed nowhere, and the page shows a link inside a code span as code.
        self.assertEqual(named_routes("`Replacing`; `VolumeImpaired` `[x](RB-hold-device.md)`"),
                         {"Replacing": [], "VolumeImpaired": []})
        # A variant two clauses name holds both links, so a second route for it shows.
        self.assertEqual(named_routes(by_state + "; `Replacing` [RB-census](RB-census.md)")["Replacing"],
                         [lone, ("RB-census.md", "")])
        # The lead-in ends at the clause's last colon: a variant it names is not a route. A span in lower case names
        # a field and no variant.
        self.assertEqual(named_routes("Not `Initial`: `Closed` by its `phase` [RB-attach-slots](RB-attach-slots.md)"),
                         {"Closed": [("RB-attach-slots.md", "")]})

    def test_the_committed_standby_capacity_guide_states_the_need_rule_beside_an_ended_owner_attach(self):
        # `need` returns no need at `E = 0`, and none for a named standby that the evidence does not show lost. The
        # status builder reads a host lost only on a lost verdict. So an ended owner attach fires `need-fresh` only
        # past `E = 0` and only without such a standby, whatever that standby's host reads.
        text = committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md")
        section = text.partition("## Reading `need-fresh` beside `owner-attach-ended`")[2]
        section = " ".join(section.partition("On the reconciler service of this tree")[0].split())
        with self.subTest("the rule is not a standby that reads live"):
            self.assertNotIn("names no live standby", section)
        for mark in ("while `E` is above 0", "`need` in `failover/standbys.rs`", "live, unknown or in conflict",
                     "At `E = 0`", "`Initial`", "`{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, section)

    def test_the_committed_standby_capacity_guide_ties_a_lost_host_to_answered_report_reads_and_ends_the_wait(self):
        # An unanswered report read stamps its host, and so does a tick behind a gap of more than
        # `LISTING_GAP_TICKS` tick periods, which `complete.reports` does not show. The loop keeps a host that is not
        # retired unknown while the time since that stamp is at or below the silent window. So a host whose instance
        # is down or impaired reads lost only behind one silent window of answered reads, and beside a stamp in each
        # window no later document reads it lost: the cell ends that wait with a record and an escalation. A report
        # that marks a recorded earlier boot as returning stamps its host too, on a tick that shows neither sign, so
        # the cell also ends the wait for a host that stays unknown behind a window with no sign. `status.json` holds
        # one tick, so the cell reads both signs in the journal, which keeps a status line and a gap line a tick.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md"), "fresh-held-zone-host")
        assert cells is not None
        parts = sentences(cells[4])
        lost = [part for part in parts if "reads lost once its windows have passed" in part]
        with self.subTest("Procedure, one sentence says when a host beside such an instance reads lost"):
            self.assertEqual(len(lost), 1)
        for mark in ("every read of its report was answered through one silent window",
                     "while the time since its last unanswered read is at or below the silent window",
                     "`tick_evidence` and `ReportMemory::answered_us` in `failover/zone_loop/evidence.rs`",
                     "a tick whose `observed_us` is more than `LISTING_GAP_TICKS` (2) tick periods above that of the "
                     "tick before it counts as an unanswered read of every host"):
            with self.subTest("Procedure, the lost reading rests on answered report reads", mark=mark):
                self.assertIn(mark, "".join(lost))
        returning = [part for part in parts if "marks a recorded earlier boot of the host as returning" in part]
        with self.subTest("Procedure, one sentence names the returning boot's report"):
            self.assertEqual(len(returning), 1)
        for mark in ("restarts that time as well", "`ReportMemory::advance` in the same file",
                     "on a tick that reads `complete.reports` true and shows no gap"):
            with self.subTest("Procedure, a returning boot's report restarts the time and shows no sign", mark=mark):
                self.assertIn(mark, "".join(returning))
        journal = [part for part in parts if part.startswith("Read the two signs in the journal")]
        with self.subTest("Procedure, one sentence reads the two signs in the journal"):
            self.assertEqual(len(journal), 1)
        for mark in ("which keeps every tick where `status.json` holds the latest alone",
                     "the status line of a tick with an unanswered read leaves `reports` out of `complete=`",
                     "the service names each gap on standard error as `tick started <n> us after the previous one, "
                     "more than 2 tick periods`"):
            with self.subTest("Procedure, the journal keeps each tick's two signs", mark=mark):
                self.assertIn(mark, "".join(journal))
        waits = [part for part in parts if "read `verdicts` on later documents until" in part]
        with self.subTest("Procedure, the wait for a lost reading holds while the last silent window shows a sign"):
            self.assertEqual([part.partition(", read `verdicts` on later documents until")[0] for part in waits],
                             ["While a status line of the last silent window leaves `reports` out, or a gap line "
                              "stands in that window"])
        with self.subTest("Procedure, no exit reads a sign on a sampled document"):
            self.assertNotIn("on a document in each silent window", cells[4])
        opener = "Such a line in each silent window"
        found, rest = cells[4].partition(opener)[1:]
        exit_of = sentences(found + rest.partition("Unknown verdicts that outlast the windows")[0])
        with self.subTest("Procedure, the exit opens at a silent window that holds an unanswered read or a gap"):
            self.assertTrue(found)
        with self.subTest("Procedure, the exit opens once, behind the wait"):
            self.assertEqual((cells[4].count(opener), parts.index(waits[0]) + 1 if len(waits) == 1 else None),
                             (1, next((at for at, part in enumerate(parts) if part.startswith(opener)), None)))
        for state in ("stopping", "stopped", "ended", "impaired", "absent"):
            with self.subTest("Procedure, the exit names each instance reading it stands beside", state=state):
                self.assertRegex("".join(exit_of[:1]), rf"beside an instance that reads [a-z, ]*\b{state}\b")
        for mark in ("stays unknown on every later document", "the status names no host whose read went unanswered"):
            with self.subTest("Procedure, the exit says why no later document ends the wait", mark=mark):
                self.assertIn(mark, "".join(exit_of[:1]))
        with self.subTest("Procedure, the exit says which ticks of this tree's service read so"):
            self.assertIn("On the reconciler service of this tree every tick whose directory lists a host in the zone "
                          "reads `complete.reports` false", "".join(exit_of[1:-1]))
        unsigned = [part for part in exit_of[1:-1] if part.startswith("A silent window whose every status line "
                                                                      "lists `reports` and that holds no gap line")]
        with self.subTest("Procedure, the exit has one branch for a window with no sign"):
            self.assertEqual(len(unsigned), 1)
        for mark in ("beside such an instance and a host that still reads unknown",
                     "neither sign bounds that wait", "a returning boot's report shows as neither"):
            with self.subTest("Procedure, a host unknown behind a window with no sign ends the wait", mark=mark):
                self.assertIn(mark, "".join(unsigned))
        for mark in ("In each of the two the reading stays undecided",
                     "record the journal's lines of the window, the instance listing and `verdicts`",
                     "escalate to `{escalation_owner}`"):
            with self.subTest("Procedure, the exit ends at a record and an escalation", mark=mark):
                self.assertIn(mark, "".join(exit_of[-1:]))
        with self.subTest("Procedure, the wait is not on the stopped dwell for every instance"):
            self.assertNotIn("the silent window and the stopped dwell have passed", cells[4])
        with self.subTest("Procedure, the wait is on the dwell or absence count of each host's own instance"):
            self.assertIn("once the silent window and the dwell or absence count that applies to each host's instance "
                          "have passed", cells[4])
        zone_loop = ROOT / "crates/kestrike/src/failover/zone_loop"
        for path, code in (("evidence.rs", "        HostEvidence::Lost if state != DirectoryState::Retired && "
                            "answered_us <= rule.silent_us => {\n            HostEvidence::Unknown\n        }"),
                           ("evidence.rs", "        now_us.saturating_sub(since.max(seen.unanswered_us.unwrap_or(0)))"),
                           ("evidence.rs", "pub const LISTING_GAP_TICKS: u64 = 2;"),
                           ("observe.rs", "        let gap_us = (self.bounds.config().tick_us).saturating_mul("
                            "LISTING_GAP_TICKS);\n        let gapped = (self.observed_us)\n            "
                            ".is_some_and(|observed_us| now_us.saturating_sub(observed_us) > gap_us);"),
                           ("observe.rs", "        if gapped {\n            for entry in directory.zone_hosts() {\n"
                            "                self.reports.unanswered(entry.host, now_us);"),
                           ("observe.rs", "        for &host in &unanswered {\n            "
                            "self.reports.unanswered(host, now_us);\n        }"),
                           ("observe.rs", "            reports: unanswered.is_empty(),"),
                           ("evidence.rs", "        } else {\n            seen.boots[slot] = Some(Boot {\n"
                            "                rose: true,\n                ..arrived\n            });\n"
                            "            seen.unanswered_us = Some(now_us);\n        }\n        promoted"),
                           ("observe.rs", "                Ok((report, admission)) => {\n"
                            "                    if let Some(tag) = tag {\n"
                            "                        self.tags.insert(host, tag);\n                    }\n"
                            "                    self.telemetry.forget(host);\n"
                            "                    self.reports.accepted(report, admission, now_us);\n"
                            "                }")):
            with self.subTest("the code the rule is written from", path=path, code=code):
                self.assertEqual((zone_loop / path).read_text(encoding="utf-8").count(code), 1)
        service = ROOT / "crates/kestrike-reconciler/src"
        for path, code in (("sources.rs", "impl ReportSource for NoReports {\n    fn latest(&mut self, _: Host) -> "
                            "Result<Option<Vec<u8>>, Unreachable> {\n        Err(Unreachable)\n    }\n}"),
                           ("run.rs", "        reports: NoReports,")):
            with self.subTest("the code the reading on this tree's service is written from", path=path, code=code):
                self.assertEqual((service / path).read_text(encoding="utf-8").count(code), 1)
        for path, code in (("status.rs", "        set(&[\n            (\"reports\", complete.reports),"),
                           ("status.rs", "cap={} inflight={} holds={} complete={} client={store_client}\","),
                           ("run.rs", "                let _ = writeln!(std::io::stdout(), \"{}\", "
                            "status::line(status, &context));"),
                           ("run.rs", "    let gap_us = tick_us.saturating_mul(LISTING_GAP_TICKS);"),
                           ("run.rs", "            && now_us.saturating_sub(previous) > gap_us\n        {\n"
                            "            cli::report(format_args!(\n                \"tick started {} us after the "
                            "previous one, more than {LISTING_GAP_TICKS} tick periods ({gap_us} us), \\")):
            with self.subTest("the code the journal's two signs are written from", path=path, code=code):
                self.assertEqual((service / path).read_text(encoding="utf-8").count(code), 1)

    def test_each_committed_guide_declares_in_its_escalation_row_each_escalation_parameter_its_text_names(self):
        # README: the Escalation row says where to go when a step deviates, for every runbook. So the rule holds
        # each file of the index, the procedures beside the investigation guides.
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        guides = sorted({e["file"] for e in entries})
        self.assertEqual({file: lacks for file in guides if (lacks := unescalated(committed(file)))}, {})
        self.assertTrue(any(len(set(ESCALATION.findall(committed(file)))) > 1 for file in guides))
        self.assertLess({e["file"] for e in entries if e["kind"] == "investigation"}, set(guides))

    def test_a_guide_whose_text_names_an_escalation_parameter_that_its_escalation_row_omits_is_reported(self):
        declared = ("| Escalation | `{escalation_store}`; `{escalation_owner}` for `coverage-saturated`. |\n"
                    "| `coverage-saturated` | ticket | x | y | Observation; escalate to `{escalation_owner}`. |\n"
                    "- **Deviation:** escalate to `{escalation_store}`.\n")
        self.assertEqual(unescalated(declared), [])
        # A contact named by a decision row alone, by a step alone, and by both, each beside a row that omits it.
        row = declared.replace("; `{escalation_owner}` for `coverage-saturated`", "")
        self.assertEqual(unescalated(row), ["{escalation_owner}"])
        step = declared.replace("`{escalation_store}`; ", "")
        self.assertEqual(unescalated(step), ["{escalation_store}"])
        self.assertEqual(unescalated(declared.replace("| Escalation | `{escalation_store}`; `{escalation_owner}` for",
                                                      "| Escalation | `{oncall}` for")),
                         ["{escalation_owner}", "{escalation_store}"])

    def test_the_committed_store_guide_reads_a_record_that_does_not_decode_as_the_observation_does(self):
        # The observation reads the volume record of a later-generation receipt's created replacement with the
        # shard's own records, so that record leaves its shard unread too. A lookup or a reread that does not decode
        # leaves every shard read and every listed volume's membership unknown, so no lone loss is decided while
        # `store-unread` stays quiet. The volume keys need ids from decoded records, whose decoder is blocked.
        text = committed(f"{rd.RUNBOOKS}RB-route-store.md")
        cells = decision_cells(text, "store-unread")
        assert cells is not None
        with self.subTest("`store-unread`, Means"):
            self.assertIn("or a shard whose active, spare or later-generation replacement volume has no record",
                          cells[2])
        section = " ".join(text.partition("## A record that does not decode")[2].split())
        for mark in ("or the volume record of the replacement that a later-generation receipt records as created",
                     "`shard_records` in `failover/zone_loop/observe.rs`",
                     "`Lookup::unknown` in `failover/zone_loop/observe.rs`", "`store-unread` stays quiet",
                     "`volume#<volume id>` of the volume that a later-generation receipt records as created"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        with self.subTest("the section, the decoder and the repair are blocked"):
            self.assertEqual(section.partition("To find the record:")[2].count(rd.TBD), 2)
        with self.subTest("the section names no change that brought the rule"):
            self.assertNotIn("from #", section)

    def test_no_committed_runbook_states_what_a_branch_of_the_repository_does(self):
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        files = sorted({e["file"] for e in entries})
        self.assertEqual([file for file in files if "on this branch" in " ".join(committed(file).split())], [])
        self.assertGreater(len(files), 9)

    def test_the_committed_recovery_guide_marks_the_generation_gauge_of_an_exhausted_shard_sealed_and_zone_wide(self):
        # `status.json` prints no budget field. The gauge is one maximum over the zone's read shards, names no shard
        # and lives in the sealed status alone, whose read is blocked, as step X1 of the row's procedure states.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-recovery.md"), "replacement-exhausted")
        assert cells is not None
        state, _, gauge = cells[3].partition("`zones.budgets.generation`")
        with self.subTest("Read first, the state"):
            self.assertIn("`ReplacementExhausted`", state)
        for mark in ("names no shard", "only `status.sealed` holds", rd.TBD, "step X1"):
            with self.subTest("Read first, the gauge", mark=mark):
                self.assertIn(mark, gauge)

    def test_the_committed_recovery_guide_reads_an_ended_owner_attach_by_the_sealed_count_and_the_need_rule(self):
        # `zones.owners_ended` is a field of the sealed status alone, whose read is blocked beside the decoder that
        # would name the shards. `status.json` prints `need` on `Enrolling` rows alone, so the rows to record beside
        # the count include the `Initial` ones. `need` returns no need for a named standby the evidence does not show
        # lost, whatever verdict its host reads short of lost.
        text = committed(f"{rd.RUNBOOKS}RB-route-recovery.md")
        cells = decision_cells(text, "owner-attach-ended")
        assert cells is not None
        with self.subTest("Read first, the count is sealed"):
            self.assertIn("that only `status.sealed` holds", cells[3])
        with self.subTest("Read first, the sealed read and the decoder are blocked"):
            self.assertEqual(cells[3].count(rd.TBD), 2)
        for mark in ("the `Initial` rows", "prints `need` on `Enrolling` rows alone"):
            with self.subTest("Procedure, the rows beside the count", mark=mark):
                self.assertIn(mark, cells[4])
        # At `E = 0` `need` returns no need, so no `need-fresh` fires beside the row: the fallback records the
        # companion alarm where one fired and its absence where none did.
        for mark in ("the `need-fresh` alarm where one fired beside it and its absence where none did",
                     "at `E = 0` none fires"):
            with self.subTest("Procedure, the companion alarm", mark=mark):
                self.assertIn(mark, cells[4])
        with self.subTest("Procedure, the companion alarm is no condition of the record"):
            self.assertNotIn("with the `need-fresh` alarm beside it", cells[4])
        # The count has no test of the row's state, so a counted shard can stand behind a row of the fresh need,
        # an `Initial` row, a row of the six states the plan returns ahead of both, or a `Protected` or
        # `StandbyUnknown` row whose named standby gives no need. The fallback records the first three groups and
        # names the last in the escalation.
        for mark in ("`Builder::shard` in `failover/report/status/build.rs`",
                     "the rows where the need is fresh, which read `Enrolling` with `need` `Fresh`;",
                     # `NoCandidate` and `Closed` stand under either need, so the fallback keeps them undecided.
                     "the rows that read `NoCandidate` or `Closed`, which stand for a fresh need or a standby need "
                     "and stay undecided between the two", "`failover/zone_loop/plan.rs`",
                     "`Protected` or `StandbyUnknown`", "say so in the escalation",
                     # Under a displaced census entry the plan takes a standby need where `need` gives none, so
                     # a counted shard can read `OwnerUnknown` or `Enrolling` with `need` `Standby`.
                     "`OwnerUnknown` or `Enrolling` with `need` `Standby`", "`displaced` in the same file",
                     "With no displaced entry that shard reads `Protected` or `StandbyUnknown`",
                     "not every row a counted shard can read"):
            with self.subTest("Procedure, the rows a counted shard can stand behind", mark=mark):
                self.assertIn(mark, cells[4])
        for state in ("RetirementRequested", "Replacing", "ReplacementHeld", "ReplacementExhausted", "LossUnconfirmed",
                      "VolumeImpaired"):
            with self.subTest("Procedure, a state the plan returns ahead of `Initial` and the need", state=state):
                self.assertIn(f"`{state}`", cells[4].partition("Until the decoder exists")[2])
        with self.subTest("Procedure, the rule is not a standby that reads live"):
            self.assertNotIn("no live standby with an enrolled pair is named", cells[4])
        section = text.partition("## Reading `owner-attach-ended` beside `need-fresh`")[2]
        section = " ".join(section.partition("\n## ")[0].split())
        for gone in ("names no live standby", "With a live named standby"):
            with self.subTest("the section, the rule is not a standby that reads live", gone=gone):
                self.assertNotIn(gone, section)
        for mark in ("`live`, `unknown` or `conflict`", "`need` in `failover/standbys.rs`"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)

    def test_the_committed_guides_take_no_count_from_an_alarm_record_and_name_the_sealed_status_as_its_one_home(self):
        # The reference evaluator's firing holds the row, the series, the time and the severity, and no reading of
        # the signal. So a row whose count lives in the sealed status alone names that status as the count's one
        # home, says that the alarm record carries none, and escalates with the record. The rows name the
        # reference evaluator, since `Fired` is test code and the deployed evaluator stands outside the tree.
        fired = re.search(r"^pub\(crate\) struct Fired \{\n(.*?)^\}", committed(FIRED), re.M | re.S)
        assert fired is not None
        with self.subTest("the fields of a firing"):
            self.assertEqual(re.findall(r"^\s*pub\(crate\) (\w+):", fired.group(1), re.M),
                             ["row", "series", "at_us", "severity"])
        rows = (("deploy", "report-schema", "count"), ("network", "self-suspect-zone", "count"),
                ("ownership", "budget-attempts", "value"), ("ownership", "budget-generation", "value"),
                ("recovery", "owner-attach-ended", "count"), ("standby-capacity", "need-fresh", "count"),
                ("telemetry", "report-forged", "count"), ("telemetry", "host-silent", "count"),
                ("telemetry", "shard-silent", "count"), ("ownership", "stale-serving", "count"))
        for guide, alarm, what in rows:
            cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md"), alarm)
            assert cells is not None
            for mark in (f"the {what} is read nowhere else", f"and carries no {what}",
                         "names the row, the series, the time and the severity",
                         "`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`",
                         "record the alarm record and that the"):
                with self.subTest("Read first", alarm=alarm, mark=mark):
                    self.assertIn(mark, cells[3])
            for cell in cells[3:]:
                with self.subTest("no reading taken from the alarm record", alarm=alarm):
                    self.assertIsNone(re.search(r"the (count|value) (the|each) alarm record carries", cell))
        for guide in ("deploy", "telemetry"):
            ended = step_field(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md"), "G1", "Deviation")
            with self.subTest("step G1 Deviation", guide=guide):
                self.assertIn("an alarm record carries none (`Fired` of the reference evaluator in "
                              "`failover/report/alarm_tests/mod.rs`)", ended)
                self.assertIn("each record of the series shows a rise at its time", ended)
                self.assertNotIn("the count each alarm record carries", ended)
        for alarm, mark in (("report-schema", "with the alarm record and the gate's state"),
                            ("owner-attach-ended", "stop at the alarm: record the alarm record, the `need-fresh`"),
                            ("owner-attach-ended", "is read only in `status.sealed`")):
            guide = "deploy" if alarm == "report-schema" else "recovery"
            cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md"), alarm)
            assert cells is not None
            with self.subTest("Procedure", alarm=alarm, mark=mark):
                self.assertIn(mark, cells[4])
        for guide in ("standby-capacity", "recovery"):
            section = " ".join(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md").split())
            with self.subTest("the section on `owner-attach-ended` beside `need-fresh`", guide=guide):
                self.assertIn("with the alarm record of `owner-attach-ended` and the `Initial` rows", section)
                self.assertNotIn("with the count and the `Initial` rows", section)
        # Step V1 of RB-blocker finds the stale pairs behind `stale-serving`. Its count is the sealed status's, so
        # while that read is blocked the step takes no count from the page and leaves its bound unchecked.
        blocker = committed(f"{rd.RUNBOOKS}RB-blocker.md")
        proof = step_field(blocker, "V1", "Target proof")
        for mark in ("the count and `stale_oldest_us` are unread", "the page carries no count",
                     "`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`"):
            with self.subTest("RB-blocker step V1, Target proof", mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("RB-blocker step V1, no count from the page"):
            self.assertNotIn("the count is the page's", proof)
        with self.subTest("RB-blocker step V1, Expected invariant"):
            self.assertIn("that count is unread and this bound is unchecked",
                          step_field(blocker, "V1", "Expected invariant"))
        with self.subTest("RB-blocker step V1, Deviation"):
            self.assertIn("no read shows the count, at the page or after it", step_field(blocker, "V1", "Deviation"))
        for path in sorted({e["file"] for e in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}):
            with self.subTest("no runbook of the index takes a reading from the alarm record or the page", path=path):
                self.assertIsNone(re.search(r"the (count|value) (the|each) (alarm record|page) carries|"
                                            r"the count is the page's", " ".join(committed(path).split())))

    def test_each_committed_guide_marks_a_first_read_of_a_sealed_status_field_blocked(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(sealed_unmarked(catalog["rows"], entries, committed), [])
        # With the words that say where the field lives taken out, each row whose first read names a sealed label is
        # reported: the rows the rule judges, pages and tickets on counts, gauges and events.
        judged = {alarm for alarm, _ in sealed_unmarked(
            catalog["rows"], entries, lambda path: committed(path).replace("`status.sealed`", ""))}
        self.assertLessEqual({"report-forged", "stale-serving", "need-fresh", "owner-attach-ended", "host-silent",
                              "budget-generation", "self-suspect-zone", "report-schema"}, judged)
        self.assertNotIn("wave-halted", judged)

    def test_a_guide_that_reads_a_sealed_status_field_first_with_no_block_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-ownership.md"
        entries = [{"id": "RB-route-ownership", "file": guide, "kind": "investigation"},
                   {"id": "RB-retirement", "file": f"{rd.RUNBOOKS}RB-retirement.md", "kind": "procedure"}]
        rows = [{"id": a, "runbook": slug} for a, slug in (("budget-attempts", "RB-route-ownership"),
                                                          ("retirement-requested", "RB-retirement"))]
        line = "| `budget-attempts` | ticket | The highest `E` is at 90 %. | {} | Observation. |\n"
        sealed = "which only `status.sealed` holds; its read is `TBD - BLOCKS EXECUTION`"
        marked = line.format(f"`zones.budgets.attempts`, {sealed}")
        gate = "`gate` in `status.json`, which the sealed status holds as `zones.gate.state`"
        # A marked first read; the gate's labels alone, which `status.json` prints; a sealed label that another cell
        # names beside a first read of a report field; and a line that names no label.
        for text in (marked, line.format(gate), line.format("`entries.flip`").replace("`E`", "`zones.budgets.attempts`"),
                     line.format("the shard rows' `state`")):
            self.assertEqual(sealed_unmarked(rows, entries, lambda path, t=text: t), [], text)
        # No mark of the block, no word of where the field lives, neither, and a sealed label beside the gate's.
        for text in (marked.replace("`TBD - BLOCKS EXECUTION`", "blocked"), marked.replace("`status.sealed`", "x"),
                     line.format("`zones.budgets.attempts`"), line.format(f"`zones.owners_ended`, then {gate}")):
            self.assertEqual(sealed_unmarked(rows, entries, lambda path, t=text: t), [("budget-attempts", guide)],
                             text)

    def test_each_committed_runbook_header_agrees_with_its_index_entries(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        severities = {r["id"]: r["severity"] for r in catalog["rows"]}
        by_file = {}
        for e in entries:
            by_file.setdefault(e["file"], []).append(e)
        for path, group in by_file.items():
            text = committed(path)
            header = dict(HEADER_ROW.findall(text))
            self.assertEqual({header["Status"]}, {e["status"] for e in group}, path)
            named = set(NAMED_ID.findall(header["Entry points"]))
            self.assertLessEqual({a for e in group for a in e["alarms"]}, named, path)
            admitted = set(NAMED_ID.findall(header["Entry conditions"])) & set(severities)
            if admitted:
                self.assertLessEqual({a for a in named if severities.get(a) == "page"}, admitted, path)
            if all(e["kind"] == "investigation" for e in group):
                self.assertEqual(header["Highest effect and overlays"], "READ-ONLY", path)
                self.assertEqual(not_read_only(text), [], path)

    def test_a_guide_step_that_states_no_effect_or_another_than_read_only_is_reported(self):
        guide = ("### Step G1: Read\n\n- **Effect:** READ-ONLY\n\n### Step G2: Open\n\n{}- **Action:** open it.\n\n"
                 "## After the steps\n\n{}\n")
        stated, other, step = "- **Effect:** READ-ONLY\n", "- **Effect**: READ-ONLY\n", "### Step G2: Open"
        for field in (stated, other):
            self.assertEqual(not_read_only(guide.format(field, "")), [], field)
            self.assertEqual(not_read_only(guide.format(field, field)), [], field)
        for field, values in (
                ("", []),
                ("- **Effect**: IRREVERSIBLE\n", ["IRREVERSIBLE"]),
                ("- **Effect:** REVERSIBLE\n", ["REVERSIBLE"]),
                ("- **Effect**: READ-ONLY, HIGH-BLAST-RADIUS\n", ["READ-ONLY, HIGH-BLAST-RADIUS"]),
                (stated + other, ["READ-ONLY", "READ-ONLY"]),
                (f"```\n{stated}```\n", []),
                (f"<!--\n{stated}-->\n", [])):
            with self.subTest(field):
                self.assertEqual(not_read_only(guide.format(field, "")), [(step, values)])
        # A field behind the steps is no field of the last step, and one inside a block of a step is none of the step.
        self.assertEqual(not_read_only(guide.format("", stated)), [(step, [])])
        self.assertEqual(not_read_only(guide.format(stated, "- **Effect**: REVERSIBLE")),
                         [("elsewhere", ["REVERSIBLE"])])
        self.assertEqual(not_read_only(guide.format(f"{stated}```\n- **Effect:** IRREVERSIBLE\n```\n", "")),
                         [("elsewhere", ["IRREVERSIBLE"])])
        self.assertEqual(not_read_only(guide.replace("### Step", "#### Step").format(stated, "")), [("### Step", [])])
        self.assertEqual(not_read_only(guide.replace("### Step", "#### Step").format(stated, "- **Effect:** x")),
                         [("### Step", []), ("elsewhere", ["x"])])

    def test_a_guide_that_drops_a_row_or_links_no_procedure_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-store.md"
        entries = [{"id": "RB-route-store", "file": guide, "kind": "investigation"},
                   {"id": "RB-store-degraded", "file": f"{rd.RUNBOOKS}RB-store-degraded.md", "kind": "procedure"},
                   {"id": "RB-hold-store", "file": f"{rd.RUNBOOKS}RB-blocker.md", "kind": "procedure"}]
        rows = [{"id": a, "severity": s, "runbook": slug} for a, s, slug in (
            ("store-regression", "page", "RB-route-store"), ("store-unread", "ticket", "RB-route-store"),
            ("hold-store", "page", "RB-hold-store"), ("store-orphan", "page", "RB-missing"))]
        routed = ("| `store-regression` | page | x | y | [RB-store-degraded](RB-store-degraded.md#store-restore) |\n"
                  "| `store-unread` | ticket | x | y | Observation |\n")
        files = {f"{rd.RUNBOOKS}RB-store-degraded.md": "# Store\n\n## Store restore\n",
                 f"{rd.RUNBOOKS}RB-blocker.md": "# Blocker\n", "docs/agents/guide.md": "# Guide\n\n## Status\n"}

        def reader(table, extra=None):
            pages = {**files, **(extra or {}), guide: table}
            return lambda path: pages[path]

        self.assertEqual(unrouted(rows, entries, reader(routed)), [
            ("store-orphan", "runbook RB-missing has no index entry")])
        renamed = {f"{rd.RUNBOOKS}RB-store-degraded.md": "# Store\n\n## Restoring the store\n"}
        self.assertEqual(unrouted(rows[:2], entries, reader(routed, renamed)), [
            ("store-regression", f"{guide} links RB-store-degraded.md#store-restore, which is no anchor of it")])
        for table, why in (
                ("| `store-unread` | ticket | x | y | Observation |\n", "holds 0 decision table lines"),
                (routed + "| `store-regression` | page | again | y | z |\n", "holds 2 decision table lines"),
                ("```\n" + routed.splitlines()[0] + "\n```\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                ("````\n```\n" + routed.splitlines()[0] + "\n```\n````\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                ("```\n~~~\n" + routed.splitlines()[0] + "\n```\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                ("<!--\n" + routed.splitlines()[0] + "\n-->\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                (routed.replace("| page |", "| ticket |"), "reads no severity page"),
                (routed.replace("| page | x |", "| page | `a | b` |"), "reads no severity page"),
                (routed.replace("RB-store-degraded](RB-store-degraded", "RB-route-store](RB-route-store"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "Observation; [RB-store-degraded](RB-store-degraded.md) |"), "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "observation; [RB-store-degraded](RB-store-degraded.md) |"), "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "**Observation:** watch [RB-store-degraded](RB-store-degraded.md). |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "_`OBSERVATION`_ of [RB-store-degraded](RB-store-degraded.md) |"),
                 "links no procedure entry"),
                (routed.replace("| y | [RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "| [RB-store-degraded](RB-store-degraded.md) | Escalate |"), "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                f"`a`: [RB-store-degraded](RB-store-degraded.md#store-restore). `b`: `{rd.TBD}`; "
                                "escalate. |"), "ends a branch of it at a blocked act"),
                (routed.replace("#store-restore) |", "#store-restore). `b`: observation. |"),
                 "links no procedure entry"),
                (routed.replace("#store-restore) |", "#store-restore). `b`: escalate to the owner. |"),
                 "links no procedure entry"),
                (routed.replace("#store-restore) |", "#store-restore). `b`: [RB-route-store](RB-route-store.md). |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "Open [RB-store-degraded](RB-store-degraded.md) and ask whether it recovered? "
                                "Otherwise escalate. |"), "links no procedure entry"),
                (routed.replace("#store-restore) |", "#store-restore) now! Then escalate. |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "[Did it recover?](RB-store-degraded.md) Otherwise escalate. |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "Open [RB-store-degraded](RB-store-degraded.md) (*if it holds.*) Otherwise escalate. |"),
                 "links no procedure entry"),
                (routed.replace("RB-store-degraded.md#store-restore", "RB-gone.md"), "links RB-gone.md, which is no file"),
                (routed.replace("RB-store-degraded.md#store-restore", "RB-store-degraded.md) [x](#missing"),
                 "links #missing, which is no anchor of it"),
                (routed.replace("| y | [RB-store-degraded]", "| y [x](../gone/RB-gone.md) | [RB-store-degraded]"),
                 "links ../gone/RB-gone.md, which is no file"),
                (routed.replace("| y | [RB-store-degraded]",
                                "| y [x](../../agents/guide.md#gone) | [RB-store-degraded]"),
                 "links ../../agents/guide.md#gone, which is no anchor of it"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "`[RB-store-degraded](RB-store-degraded.md#store-restore)` |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "``[RB-store-degraded](RB-store-degraded.md#store-restore) ` `` |"),
                 "links no procedure entry")):
            found = "; ".join(w for a, w in unrouted(rows[:2], entries, reader(table)) if a == "store-regression")
            self.assertIn(why, found, table)
        served = routed.replace("RB-store-degraded.md#store-restore", "RB-blocker.md")
        self.assertEqual(unrouted(rows[:2], entries, reader(served)), [])
        nested = f"{rd.RUNBOOKS}routes/RB-route-store.md"
        below = [{**entries[0], "file": nested}, *entries[1:]]
        up = routed.replace("](RB-store-degraded.md#", "](../RB-store-degraded.md#")
        self.assertEqual(unrouted(rows[:2], below, lambda path: {**files, nested: up}[path]), [])
        self.assertEqual(unrouted(rows[:2], below, lambda path: {**files, nested: routed}[path]), [
            ("store-regression", f"{nested} links RB-store-degraded.md, which is no file"),
            ("store-regression", f"{nested} links no procedure entry for it")])
        # A link that leaves the repository is read from nowhere, also where the reader could give its path.
        outside = {"/tmp/notes.md": "# Notes\n", "../notes.md": "# Notes\n", "notes.md": "# Notes\n"}
        for link in ("/tmp/notes.md", "../../../../notes.md"):
            table = routed.replace("| y | [RB-store-degraded]", f"| y [x]({link}) | [RB-store-degraded]")
            self.assertEqual(unrouted(rows[:2], entries, reader(table, outside)),
                             [("store-regression", f"{guide} links {link}, which is no file")])
        inside = routed.replace("| y | [RB-store-degraded]", "| y [x](../../../notes.md) | [RB-store-degraded]")
        self.assertEqual(unrouted(rows[:2], entries, reader(inside, outside)), [])
        for elsewhere in (routed.replace("| y | [RB-store-degraded]", f"| `{rd.TBD}` | [RB-store-degraded]"),
                          routed.replace("| Observation |", f"| `{rd.TBD}`; escalate |"),
                          routed.replace("#store-restore) |", "#store-restore). `b`: [RB-hold-store](RB-blocker.md). |"),
                          routed.replace("[RB-store-degraded](", "`a. b`: [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "After the observation, [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "When needed, e.g., after a retry open [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "On a hold (5 min.): or a halt.; open [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "`a? b! c`: [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "Open ``recovered? no. yes`` then [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "Open `` `recovered`? no `` then [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "Recovered?No!Then [RB-store-degraded]("),
                          routed.replace("| page | x |", "| page | a \\| b |"),
                          routed.replace("| page | x |", "| page | a \\\\| b |"),
                          routed.replace("| page | x |", "| page | a \\\\\\| b |"),
                          routed.replace("](RB-store-degraded.md#", "](./RB-store-degraded.md#"),
                          routed.replace("](RB-store-degraded.md#", "](../failover/RB-store-degraded.md#"),
                          routed.replace("| y | [RB-store-degraded]",
                                         "| y [x](../../agents/guide.md#status) | [RB-store-degraded]"),
                          routed.replace("[RB-store-degraded](", "`[x](RB-route-store.md)` [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "`[old](gone.md)` [RB-store-degraded]("),
                          routed.replace("| y | [RB-store-degraded]", "| y ``[x](#missing) ` `` | [RB-store-degraded]")):
            self.assertEqual(unrouted(rows[:2], entries, reader(elsewhere)), [], elsewhere)
        self.assertEqual(sentences("`a. b`: [x](RB-x.md#a. b). Two. Three"),
                         ["`a. b`: [x](RB-x.md#a. b).", "Two.", "Three"])
        self.assertEqual(sentences("`a? b`: [x](RB-x.md#a! b)? Two! Three?! Four"),
                         ["`a? b`: [x](RB-x.md#a! b)?", "Two!", "Three?!", "Four"])
        self.assertEqual(sentences('[One?](RB-x.md) Two.) **Three!** "Four?" v1.2 holds. `a.` b'),
                         ["[One?](RB-x.md)", "Two.)", "**Three!**", '"Four?"', "v1.2 holds.", "`a.` b"])
        dropped = "| `store-regression` | page | x | y | [RB-store-degraded](RB-store-degraded.md) |\n"
        self.assertEqual(unrouted(rows[:2], entries, reader(dropped)), [
            ("store-unread", f"{guide} holds 0 decision table lines for it")])
