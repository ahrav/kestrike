"""readiness.py judge, the admission of a game-day record and the owning-judge adapters.

The judge cases run readiness.py judge over Fake owning-judge results the test supplies: the grade rules,
aging, the exception register, the verdict, the gates a lift contradicts and the class cells, each grade
row under the tests' ages and under the committed null ages. The admission cases judge a run record
against the seal its inputs entry pins and the game-day judge's rerun over copies of the held fixture. The
adapter cases run the real owning-judge adapters over files in a temp directory, with a stub hardware lane
where the lane must refuse or credit."""

from readiness_tests.support import *


class Judge(unittest.TestCase):
    """The judge over a record whose deferred hardware scope is taken as delivered, so every gate can lift; the check
    cases cover the deferral itself."""

    def setUp(self):
        deferred = mock.patch.dict(rd.DEFERRED, clear=True)
        deferred.start()
        self.addCleanup(deferred.stop)

    def test_no_evidence_grades_every_applicable_item_missing_and_reads_not_ready(self):
        receipt = judged(BASE, CTX, {"revision": REV}, {})
        applicable = [i["id"] for i in BASE["items"] if i["applicability"] == "applicable"]
        self.assertEqual({receipt["items"][n]["grade"] for n in applicable}, {"MISSING"})
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertFalse(receipt["ready"])
        self.assertEqual(list(receipt["gates"]), list(BASE["gates"]))
        self.assertEqual(receipt["contradicted"], {})
        self.assertEqual(receipt["domains"]["dependencies"], [i["id"] for i in BASE["items"]
                                                              if i["domain"] == "dependencies"])

    def test_every_item_passing_with_gates_open_is_not_ready_and_names_them(self):
        receipt = judged(*passing())
        self.assertEqual({i["grade"] for i in receipt["items"].values()}, {"VERIFIED", "NOT APPLICABLE"})
        self.assertEqual(receipt["recommended_verdict"], "READY")
        self.assertFalse(receipt["ready"])
        self.assertIn("gamedays", receipt["gates"])
        self.assertTrue(all(i.get("reviewer_graded") for i in receipt["items"].values()
                            if i["source"] == "review" and i["grade"] == "VERIFIED"))

    def test_a_lifted_gate_whose_items_are_unresolved_is_contradicted(self):
        record, ctx, inputs, results = passing()
        record["gates"]["gamedays"]["lifted"] = True
        results["gd-GD-9"] = run_record("GD-9", verdict="DISPROVEN")
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["contradicted"]["gamedays"],
                         "gate gamedays is lifted while its items ['census-full-staging'] are unresolved")
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "FAILED")
        self.assertEqual(receipt["classes"]["census-full"]["staging"]["grade"], "FAILED")
        self.assertFalse(receipt["ready"])

    def test_a_package_no_script_judges_reads_unjudged_on_its_producers_met_and_never_verified(self):
        record, ctx, inputs, results = passing(stand_ins=False)
        receipt = judged(record, ctx, inputs, results)
        drill = receipt["items"]["paging-route-drill-staging"]
        self.assertEqual(results["gd-GD-14"]["record"]["verdict"], "MET")
        self.assertEqual(rd.check(record, ctx)["gamedays"]["GD-14"]["blocked"], [])
        self.assertEqual((drill["grade"], drill.get("unjudged"), drill["reason"]), (
            "UNVERIFIED", True, "GD-14 reads MET, unjudged: no script under scripts/ re-derives GD-14's result from "
                                "its run records, so the producer's verdict is not verified"))
        unjudged = {i["id"] for i in BASE["items"] if (i["source"] or "").startswith("gameday:")
                    and i["source"] != f"gameday:{rd.RERUN}"}
        self.assertEqual({n for n, i in receipt["items"].items() if i.get("unjudged")}, unjudged)
        self.assertEqual({receipt["items"][n]["grade"] for n in unjudged}, {"UNVERIFIED"})
        self.assertEqual({receipt["items"][i["id"]]["grade"] for i in BASE["items"]
                          if i["source"] == f"gameday:{rd.RERUN}"}, {"VERIFIED"})
        self.assertEqual(receipt["classes"]["census-full"]["staging"],
                         {"grade": "UNVERIFIED", "citations": ["gameday:GD-9"], "unjudged": ["census-full-staging"]})
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertFalse(receipt["ready"])
        # With every age null, as the committed record holds them, the run record's VERIFIED grade leaves
        # `grade_item` where no age is read, and reads unjudged there too.
        unaged(record)
        drill = judged(record, ctx, inputs, results)["items"]["paging-route-drill-staging"]
        self.assertEqual((drill["grade"], drill.get("unjudged")), ("UNVERIFIED", True))
        self.assertEqual(judged(*passing())["items"]["paging-route-drill-staging"]["grade"], "VERIFIED")

    def test_an_unjudged_run_record_ages_and_doubts_before_it_reads_unjudged(self):
        record, ctx, inputs, results = passing(stand_ins=False)
        results["gd-GD-9"] = run_record("GD-9", date="2026-09-01")
        results["gd-GD-14"] = run_record("GD-14", status="HALTED")
        receipt = judged(record, ctx, inputs, results)
        census, drill = receipt["items"]["census-full-staging"], receipt["items"]["paging-route-drill-staging"]
        self.assertEqual((census["grade"], "unjudged" in census), ("STALE", False))
        self.assertEqual((drill["grade"], "unjudged" in drill), ("UNVERIFIED", False))
        self.assertEqual(drill["reason"], "GD-14 reads MET, but the run reads HALTED, not COMPLETED")

    def test_a_package_named_a_judge_that_the_grader_dispatches_no_confirmation_for_still_reads_unjudged(self):
        record, ctx, inputs, results = passing(stand_ins=False)
        package(ctx["gamedays"], "GD-14")["judge"] = "scripts/gameday-judge.py"
        with mock.patch.dict(rd.GAMEDAY_JUDGES, {"GD-14": "scripts/gameday-judge.py"}):
            self.assertIn("GD-14", rd.check(record, ctx)["gamedays"])
            receipt = rd.judge(record, inputs, ctx, Fake(results), "a" * 64, "b" * 64)
        drill = receipt["items"]["paging-route-drill-staging"]
        self.assertEqual((drill["grade"], drill.get("unjudged")), ("UNVERIFIED", True))
        self.assertNotIn("rerun", receipt["evidence"]["gamedays"]["GD-14"])

    def test_a_game_day_record_reads_verified_only_through_its_packages_confirming_call(self):
        record, ctx, inputs, results = passing()
        refusal = rd.graded("MISSING", "the stand-in judge refuses the record")
        for confirms, expected in (((None, None), ("VERIFIED", "GD-14 reads MET")),
                                   ((None, "the stand-in judge read no evidence"),
                                    ("UNVERIFIED", "GD-14 reads MET, but the stand-in judge read no evidence")),
                                   ((refusal, None), ("MISSING", "the stand-in judge refuses the record"))):
            with self.subTest(confirms), stand_in_judges(ctx), mock.patch.dict(
                    rd.GAMEDAY_CONFIRMS, {"GD-14": lambda ev, identity, confirms=confirms: confirms}):
                drill = rd.judge(record, inputs, ctx, Fake(results), "a" * 64, "b" * 64)["items"][
                    "paging-route-drill-staging"]
                self.assertEqual((drill["grade"], drill["reason"], "unjudged" in drill), (*expected, False))
        self.assertEqual(set(rd.GAMEDAY_CONFIRMS), set(rd.GAMEDAY_JUDGES))

    def test_the_owning_judge_of_a_package_is_an_owning_script_named_by_its_path_under_scripts(self):
        source = (ROOT / "scripts/readiness.py").read_text()
        table = f'GAMEDAY_JUDGES = {{RERUN: "{rd.GAMEDAY_JUDGES[rd.RERUN]}"}}\n'
        self.assertEqual(source.count(table), 1)
        self.assertEqual(set(rd.GAMEDAY_JUDGES.values()), {"scripts/gameday-judge.py"})
        # The module refuses to load under a table that names a judge any other way: an owning script by its
        # bare name or by another spelling of its path, and a script under scripts/ that is no owning one.
        for judge in ("gameday-judge.py", "./scripts/gameday-judge.py", "scripts/readiness.py"):
            with self.subTest(judge):
                module = importlib.util.module_from_spec(SPEC)
                changed = source.replace(table, f'GAMEDAY_JUDGES = {{RERUN: "{judge}"}}\n')
                with self.assertRaises(SystemExit) as caught:
                    exec(compile(changed, SPEC.origin, "exec"), module.__dict__)
                self.assertEqual(str(caught.exception), "an owning judge of a game-day package is not an OWNING script")

    def test_a_lifted_gamedays_gate_needs_a_judge_for_each_package_that_grades_an_applicable_item(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            package(ctx["gamedays"], "GD-9")["judge"] = None
            census = next(i for i in record["items"] if i["id"] == "census-full-staging")
            self.assertIsNone(census["floor"])
            receipt = judged(record, ctx, inputs, results)
            item = receipt["items"]["census-full-staging"]
            self.assertEqual((item["grade"], item.get("unjudged")), ("UNVERIFIED", True))
            self.assertEqual(receipt["contradicted"], {
                "gamedays": "gate gamedays is lifted while its items ['census-full-staging'] are unresolved"})
            self.assertFalse(receipt["ready"])
            # A package whose items are all approved not applicable has no run record graded, so it needs no judge.
            census["applicability"] = {"not_applicable": "the release changes no census path",
                                       "approver": "risk-authority"}
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "NOT APPLICABLE")
            self.assertEqual((receipt["contradicted"], receipt["recommended_verdict"], receipt["ready"]),
                             ({}, "READY", True))
        for text in (rd.STANDING["gamedays"], BASE["gates"]["gamedays"]["lifts_when"]):
            self.assertIn("each package that grades an applicable item has", text)

    def test_a_lifted_runbooks_gate_with_operator_procedures_ungraded_is_contradicted(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "operator-procedures"]
            receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["operator-procedures"]["grade"], "MISSING")
        self.assertEqual(receipt["contradicted"]["runbooks"],
                         "gate runbooks is lifted while its items ['operator-procedures'] are unresolved")
        self.assertFalse(receipt["ready"])

    def test_a_lifted_runbooks_gate_with_a_runbook_item_unresolved_is_contradicted(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            item(record, "runbook-coverage").update(kind="rehearsal", source=f"runbook:{SLUG}")
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "runbook-coverage"]
            inputs["runbooks"], results["rehearsal"] = {SLUG: "rehearsal"}, {"record_sha256": "d" * 64}
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["contradicted"], receipt["ready"]), ({}, True))
            receipt = judged(record, ctx, {**inputs, "runbooks": {}}, results)
        self.assertEqual(receipt["items"]["runbook-coverage"]["grade"], "MISSING")
        self.assertEqual(receipt["contradicted"], {
            "runbooks": "gate runbooks is lifted while its items ['runbook-coverage'] are unresolved"})
        self.assertFalse(receipt["ready"])

    def test_a_runbook_item_whose_paging_runbook_lacks_a_live_rung_grades_unverified(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            record["gates"]["runbooks"]["lifted"] = False
            index = json.loads(ctx["files"]["runbooks_sha256"])
            index["entries"][0]["rungs"] = ["tabletop"]
            with_index(record, ctx, *index["entries"])
            item(record, "runbook-coverage").update(kind="rehearsal", source=f"runbook:{SLUG}")
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "runbook-coverage"]
            inputs["runbooks"], results["rehearsal"] = {SLUG: "rehearsal"}, {"record_sha256": "d" * 64}
            graded = judged(record, ctx, inputs, results)["items"]["runbook-coverage"]
            self.assertEqual(graded["grade"], "UNVERIFIED")
            self.assertIn("without the isolated-live or game-day rung", graded["reason"])
            # The runbook's header states a mild effect over plain text, so the paging row alone holds the entry.
            self.assertIn("which paging alarm hold-device asks of it", graded["reason"])
            index["entries"][0]["rungs"] = ["tabletop", "isolated-live"]
            with_index(record, ctx, *index["entries"])
            self.assertEqual(judged(record, ctx, inputs, results)["items"]["runbook-coverage"]["grade"], "VERIFIED")

    def test_a_runbook_edited_after_verification_grades_its_item_stale(self):
        record, ctx, inputs, results = passing()
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            root = Path(temp)
            (root / RUNBOOK).parent.mkdir(parents=True)
            body = MILD_BODY
            (root / RUNBOOK).write_bytes(body)
            slug = SLUG
            (root / "docs/runbooks/failover/other.md").write_bytes(b"# Another procedure\n")
            other = entry("RB-other", file="docs/runbooks/failover/other.md")
            with_index(record, ctx, other, entry(**rehearsed(body)))
            ctx["root"] = root
            item = next(i for i in record["items"] if i["id"] == "runbook-coverage")
            item.update(kind="rehearsal", source=f"runbook:{slug}")
            # The inputs name each rehearsal record by its file, and the judge compares the digest of the bytes it
            # read with the one the index entry records. The entry's digest copied into the inputs names no file.
            unread = rd.Refusal(f"rehearsal record {'d' * 64!r} is unreadable")
            results.update({"rehearsal": {"record_sha256": "d" * 64}, "other": {"record_sha256": "e" * 64},
                            "d" * 64: unread})
            inputs["runbooks"] = {slug: "rehearsal"}
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "runbook-coverage"]
            verified = judged(record, ctx, inputs, results)["items"]["runbook-coverage"]
            self.assertEqual((verified["grade"], verified["identity"]),
                             ("VERIFIED", {"record_sha256": "d" * 64, "date": "2026-11-21"}))
            for runbooks, grade in (({slug: "other"}, "STALE"), ({}, "MISSING"), ({slug: "d" * 64}, "UNVERIFIED")):
                self.assertEqual(judged(record, ctx, {**inputs, "runbooks": runbooks}, results)["items"][
                    "runbook-coverage"]["grade"], grade, runbooks)
            copied = judged(record, ctx, {**inputs, "runbooks": {slug: "d" * 64}}, results)["items"]["runbook-coverage"]
            self.assertEqual(copied["reason"], f"refused: Refusal: {unread}")
            for runbooks in ({slug + "x": "rehearsal"}, {slug: ""}, {slug: 5}, {slug: None}):
                with self.assertRaises(rd.Refusal, msg=runbooks):
                    judged(record, ctx, {**inputs, "runbooks": runbooks}, results)
            gap = "the release path is unrehearsed"
            partial = {**rehearsed(body), "status": "VERIFIED WITH LIMITATIONS", "limitations": [gap]}
            limited_record, limited = copy.deepcopy(record), copy.deepcopy(ctx)
            with_index(limited_record, limited, entry(**partial))
            item = judged(limited_record, limited, inputs, results)["items"]["runbook-coverage"]
            self.assertEqual((item["grade"], item["reason"]),
                             ("UNVERIFIED", f"runbook {slug} is VERIFIED WITH LIMITATIONS: {gap}"))
            draft_record, draft = copy.deepcopy(record), copy.deepcopy(ctx)
            with_index(draft_record, draft, entry())
            self.assertEqual(judged(draft_record, draft, inputs, results)["items"]["runbook-coverage"]["grade"],
                             "UNVERIFIED")
            for runbooks in ({}, {slug: "d" * 64}):
                item = judged(draft_record, draft, {**inputs, "runbooks": runbooks}, results)["items"][
                    "runbook-coverage"]
                self.assertEqual((item["grade"], item["reason"]), ("UNVERIFIED", f"runbook {slug} is DRAFT"), runbooks)
            unaged(draft_record)
            self.assertEqual(judged(draft_record, draft, inputs, results)["items"]["runbook-coverage"]["grade"],
                             "UNVERIFIED")
            for today, grade in (("2026-12-21", "VERIFIED"), ("2026-12-22", "STALE"), ("2026-11-20", "UNVERIFIED")):
                self.assertEqual(judged(record, ctx, {**inputs, "date": today}, results)["items"]["runbook-coverage"][
                    "grade"], grade, today)
            # A runbook binds by its bytes: the entry's `verified_revision` names the commit the rehearsal ran
            # against, an earlier commit than any that holds the entry, and the judge compares it with no revision.
            earlier_record, earlier = copy.deepcopy(record), copy.deepcopy(ctx)
            with_index(earlier_record, earlier, other, entry(**{**rehearsed(body), "verified_revision": "d" * 40}))
            self.assertEqual(judged(earlier_record, earlier, inputs, results)["items"]["runbook-coverage"]["grade"],
                             "VERIFIED")
            (root / RUNBOOK).write_bytes(body + b"An edited step.\n")
            for runbooks in (inputs["runbooks"], {slug: "d" * 64}):
                self.assertEqual(judged(record, ctx, {**inputs, "runbooks": runbooks}, results)["items"][
                    "runbook-coverage"]["grade"], "STALE", runbooks)

    def test_a_record_of_another_catalog_entry_or_revision_grades_stale(self):
        record, ctx, inputs, results = passing()
        next(g for g in inputs["gamedays"] if g["id"] == "GD-9")["catalog_sha256"] = "0" * 64
        results["gd-GD-10"] = run_record("GD-10", revision="d" * 40)
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "STALE")
        self.assertEqual(receipt["items"]["attach-slots-exhausted-staging"]["grade"], "STALE")

    def test_a_failed_injection_with_a_green_service_grades_missing(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-2"] = run_record("GD-2", verdict="HELD", status="FAILED_TO_INJECT")
        results["fis"]["episode"]["status"] = "FAILED_TO_INJECT"
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["host-loss-multi-shard-staging"]["grade"], "MISSING")
        self.assertEqual(receipt["items"]["fis-pause"]["grade"], "MISSING")
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")

    def test_a_tabletop_result_offered_for_a_staging_item_is_refused(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-11"] = run_record("GD-11", verdict="PARTIAL",
                                         objectives={"unknown-write-tabletop": "MET", "census-full-staging": "MET"})
        inputs["gamedays"] = [g for g in inputs["gamedays"] if g["id"] != "GD-9"]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "MISSING")
        self.assertEqual(receipt["items"]["unknown-write-tabletop"]["grade"], "VERIFIED")
        self.assertTrue(receipt["evidence"]["gamedays"]["GD-11"]["refused"][0].startswith(
            "objective census-full-staging names an item GD-11 does not grade"))

    def test_a_partial_rehearsal_grades_each_objective_on_its_own_result(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL",
                                         objectives={"deploy-restart-staging": "MET", "wave-halt": "NOT_MET"})
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["deploy-restart-staging"]["grade"], "VERIFIED")
        self.assertEqual(receipt["items"]["wave-halt"]["grade"], "FAILED")

    def exception(self, item, **changes):
        value = {"item": item, "reason": "accepted for one wave", "risk_owner": "service-owner",
                 "approver": "risk-authority", "expiry": "2026-12-31", "compensating_control": "manual watch"}
        value.update(changes)
        return value

    def test_a_floor_item_admits_no_exception(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL",
                                         objectives={"deploy-restart-staging": "MET", "wave-halt": "NOT_MET"})
        inputs["exceptions"] = [self.exception("wave-halt")]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertEqual(receipt["reasons"],
                         ["floor items ['wave-halt', 'deploy-restart-staging-safety'] are unresolved"])
        self.assertEqual(receipt["exceptions"][0]["state"], "rejected: the item is a floor, which no exception covers")

    def test_an_exception_covers_an_item_of_no_floor(self):
        record, ctx, inputs, results = passing()
        record["gates"]["end-contract"]["lifted"] = False
        results["acc"] = acceptance_receipt(verdict="fail")
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL", objectives={
            "deploy-restart-staging": "MET", "deploy-restart-staging-safety": "MET", "wave-halt": "NOT_MET"})
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "safety-alarm-routing-production"]
        floors = {"activation": "end-contract", "safety": "host-loss-safety", "retention": "host-loss-retention",
                  "wave-halt": "wave-halt", "safety-alarms": "safety-alarm-routing-production"}
        self.assertEqual({item(record, name)["floor"]: name for name in floors.values()}, floors)
        self.assertEqual(list(floors), list(record["floors"]))
        inputs["exceptions"] = [self.exception(name) for name in floors.values()]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual({name: receipt["items"][name]["grade"] for name in floors.values()}, {
            "end-contract": "MISSING", "host-loss-safety": "FAILED", "host-loss-retention": "FAILED",
            "wave-halt": "FAILED", "safety-alarm-routing-production": "MISSING"})
        self.assertEqual([e["state"] for e in receipt["exceptions"]],
                         ["rejected: the item is a floor, which no exception covers"] * len(floors))
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        for name in floors.values():
            self.assertIn(f"'{name}'", receipt["reasons"][0])

    def test_an_incomplete_exception_counts_as_none_and_a_complete_one_reads_ready_with_exceptions(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        inputs["exceptions"] = [self.exception("support-model", expiry=None)]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["support-model"]["grade"], "MISSING")
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertEqual(receipt["reasons"],
                         ["items ['support-model'] are unresolved and no accepted exception covers them"])
        self.assertTrue(receipt["exceptions"][0]["state"].startswith("rejected: incomplete"))
        absent = {k: v for k, v in self.exception("support-model").items() if k != "expiry"}
        listed = judged(record, ctx, {**inputs, "exceptions": [absent]}, results)["exceptions"][0]
        self.assertEqual((set(listed), listed["state"]),
                         (set(absent) | {"state"}, "rejected: incomplete, it lacks ['expiry']"))
        inputs["exceptions"] = [self.exception("support-model")]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["recommended_verdict"], "READY WITH EXPLICIT EXCEPTIONS")
        self.assertFalse(receipt["ready"])
        inputs["exceptions"] = [self.exception("support-model", expiry="2026-11-01")]
        self.assertEqual(judged(record, ctx, inputs, results)["recommended_verdict"], "NOT READY")

    def test_lane_receipts_of_another_revision_grade_stale(self):
        record, ctx, inputs, results = passing()
        results["lane"] = {"obligations": [], "refusals": [], "revision": "d" * 40, "receipt_sha256": "3" * 64,
                           "judge_sha256": None}
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual({receipt["items"][i]["grade"] for i in ("route-monotonic", "deposition-withdraws")}, {"STALE"})
        self.assertEqual(receipt["items"]["route-monotonic"]["identity"], {
            "job": "workspace", "module": None, "receipt_sha256": "3" * 64, "judge_sha256": None})
        self.assertEqual(receipt["evidence"]["lanes"]['["workspace", null]']["receipt_sha256"], "3" * 64)

    def test_an_unaccepted_acceptance_receipt_reads_its_verdict_and_keeps_the_acceptance_gate_open(self):
        record, ctx, inputs, results = passing()
        results["acc"] = acceptance_receipt(verdict="fail", accepted=False)
        record["gates"]["acceptance"]["lifted"] = False
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["host-loss-safety"]["grade"], "FAILED")
        self.assertEqual(receipt["classes"]["host-loss"]["simulation"]["grade"], "FAILED")
        self.assertIn("acceptance", receipt["gates"])
        stale = acceptance_receipt(revision="d" * 40)
        aged = judged(record, ctx, {**inputs, "acceptance": "stale"}, {**results, "stale": stale})
        self.assertEqual((aged["items"]["host-loss-safety"]["grade"], aged["items"]["host-loss-safety"]["identity"]),
                         ("STALE", stale["identity"]))

    def test_a_null_launch_authority_reads_not_ready_and_names_the_authority_gate(self):
        record, ctx, inputs, results = passing()
        record["authority"]["launch"] = None
        record["gates"]["authority"]["lifted"] = False
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertIn("the authority gate is open: role launch is null", receipt["reasons"])
        self.assertIn("authority", receipt["gates"])
        record["authority"].update(launch="launch-authority", risk=None)
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual((receipt["recommended_verdict"], receipt["reasons"]),
                         ("NOT READY", ["the authority gate is open: role risk is null"]))

    def test_evidence_older_than_its_age_grades_stale(self):
        record, ctx, inputs, results = passing()
        receipt = judged(record, ctx, {**inputs, "date": "2027-06-01"}, results)
        self.assertEqual(receipt["items"]["support-model"]["grade"], "STALE")
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "STALE")
        aged = receipt["items"]["support-model"]
        self.assertEqual((aged["reviewer_graded"], aged["identity"]["reviewer"]), (True, "reviewer-a"))
        self.assertEqual(aged["reason"], "the evidence of 2026-11-20 is older than 30 days")
        self.assertIsNone(receipt["valid_until"])

    def test_with_every_age_null_dated_evidence_binds_by_revision_and_digest_alone(self):
        record, ctx, inputs, results = passing()
        unaged(record)
        for today in ("2026-11-21", "2036-01-01", "2026-01-01", None):
            receipt = judged(record, ctx, {**inputs, "date": today}, results)
            self.assertEqual({i["grade"] for i in receipt["items"].values()}, {"VERIFIED", "NOT APPLICABLE"}, today)
            self.assertIsNone(receipt["valid_until"], today)
            self.assertEqual(receipt["recommended_verdict"], "READY")
            self.assertIn("evidence-age", receipt["gates"])

    def test_the_receipt_names_every_input_and_reads_as_a_recommendation(self):
        record, ctx, inputs, results = passing()
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual((receipt["record_sha256"], receipt["inputs_sha256"]), ("a" * 64, "b" * 64))
        self.assertEqual((receipt["judge_sha256"], receipt["pins"]), (rd.JUDGE_SHA256, record["pins"]))
        self.assertEqual((receipt["envelope"], receipt["revision"], receipt["date"]),
                         ({"version": 1, "section": "readiness"}, REV, "2026-11-21"))
        owning = ("acceptance.py", "verify-receipts.py", "hit-gate.py", "hardware-lane.py", "recovery-packages.py",
                  "measurement-frame.py", "sizing-worksheet.py", "reproduce-test.py", "select-tests.py",
                  "gameday-judge.py")
        self.assertEqual(receipt["owning_judges_sha256"],
                         {name: sha((ROOT / "scripts" / name).read_bytes()) for name in owning})

        def scripts_of(module, seen):
            """The repository scripts `module` holds as loaded modules, followed through each of them."""
            for value in vars(module).values():
                file = getattr(value, "__file__", None) if isinstance(value, types.ModuleType) else None
                if file and Path(file).parent == ROOT / "scripts" and Path(file).name not in seen:
                    seen.add(Path(file).name)
                    scripts_of(value, seen)
            return seen

        # Every script the judge loads into its own process is named: the game-day judge, those the acceptance judge
        # loads and those the hardware lane loads, whose code decides a fault-injection grade.
        loaded = scripts_of(rd, set()) | scripts_of(gate.lane_module(), set())
        self.assertLessEqual({"sizing-worksheet.py", "reproduce-test.py", "select-tests.py", "gameday-judge.py"},
                             loaded)
        self.assertLessEqual(loaded, set(receipt["owning_judges_sha256"]))
        self.assertEqual(receipt["items"]["support-model"]["identity"],
                         {"reviewer": "reviewer-a", "date": "2026-11-20", "artifact_sha256": "7" * 64,
                          "revision": REV})
        self.assertEqual(receipt["owning_judges_sha256"]["hardware-lane.py"], hashlib.sha256(
            (ROOT / "scripts/hardware-lane.py").read_bytes()).hexdigest())
        evidence = receipt["evidence"]
        self.assertEqual(evidence["hit_gate"], {"campaign_sha256": "5" * 64, "receipt_sha256": "a" * 64})
        self.assertEqual(evidence["gamedays"]["GD-1"]["identity"]["record_sha256"], "8" * 64)
        self.assertEqual(evidence["lanes"], {'["workspace", null]': {"receipt_sha256": "3" * 64,
                                                                     "judge_sha256": "4" * 64, "revision": REV}})
        self.assertEqual(evidence["fis"]["fis-pause"], {"episode_sha256": "6" * 64, "lane_sha256": "f" * 64})
        self.assertEqual(evidence["acceptance"], {"inputs_sha256": "1" * 64, "receipt_sha256": "2" * 64,
                                                  "accepted": True, "evidence": {"lanes": {"lane": "3" * 64}}})
        self.assertEqual(receipt["exception_register_sha256"], mf.canonical([]))
        self.assertIn("a named human authorizes each wave", receipt["authorization"])

    def test_a_refused_input_names_the_digest_of_the_bytes_it_refused(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            judges = rd.Judges(LIVE, gate.lane_module())
            paths, digests = [], []
            for name, data in (("a.json", b"[]"), ("b.json", b"null")):
                path = Path(temp) / name
                path.write_bytes(data)
                paths.append(str(path))
                digests.append(hashlib.sha256(data).hexdigest())
            record, ctx, inputs, results = passing()
            receipts = []
            for path in (*paths, str(Path(temp) / "absent.json")):
                inputs["gamedays"][8]["record"] = path
                with stand_in_judges(ctx):
                    receipts.append(rd.judge(record, inputs, ctx, judges, "a" * 64, "b" * 64))
            grades = [r["items"]["census-full-staging"]["grade"] for r in receipts]
            self.assertEqual(grades, ["UNVERIFIED"] * 3)
            reads = [r["evidence"]["gamedays"]["GD-9"]["identity"]["read"] for r in receipts]
            self.assertEqual(reads, [{paths[0]: digests[0]}, {paths[1]: digests[1]}, {}])
            self.assertEqual(receipts[0]["items"]["census-full-staging"]["identity"], {"read": {paths[0]: digests[0]}})

    def test_a_paging_runbook_rehearsed_at_the_tabletop_alone_never_reads_ready(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            index = json.loads(ctx["files"]["runbooks_sha256"])
            index["entries"][0]["rungs"] = ["tabletop"]
            with_index(record, ctx, *index["entries"])
            with self.assertRaises(rd.Refusal) as caught:
                judged(record, ctx, inputs, results)
        self.assertIn(f"gate runbooks is lifted while runbook {SLUG} reads VERIFIED without the isolated-live or "
                      "game-day rung, which paging alarm hold-device asks of it", str(caught.exception))

    def test_all_gates_lifted_and_every_item_passing_reads_ready(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["ready"], receipt["gates"],
                              receipt["contradicted"]), ("READY", True, {}, {}))
            self.assertEqual(receipt["domains"], {d: [] for d in rd.DOMAINS})
            record["gates"]["budgets"]["lifted"] = False
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["ready"], list(receipt["gates"])), (False, ["budgets"]))
            record["gates"]["budgets"]["lifted"] = True
            results["gd-GD-9"] = run_record("GD-9", verdict="DISPROVEN")
            receipt = judged(record, ctx, inputs, results)
            self.assertIn("gamedays", receipt["contradicted"])
            self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "FAILED")

    def test_each_evidence_verdict_maps_to_its_grade(self):
        def gd(name, **changes):
            def edit(record, ctx, inputs, results):
                results[f"gd-{name}"] = run_record(name, **changes)
            return edit

        def at(key, path, value):
            def edit(record, ctx, inputs, results):
                target = results[key]
                for part in path[:-1]:
                    target = target[part]
                target[path[-1]] = value
            return edit

        def review(grade):
            def edit(record, ctx, inputs, results):
                next(r for r in inputs["reviews"] if r["item"] == "support-model")["grade"] = grade
            return edit

        def unapproved(record, ctx, inputs, results):
            waived = next(i for i in record["items"] if i["id"] == "rollback-refusal-retention")
            waived["applicability"]["approver"] = None
            record["gates"]["authority"]["lifted"] = False

        def edits(*each):
            def edit(*args):
                for one in each:
                    one(*args)
            return edit

        def hit(**fields):
            return at("hit", ("receipt",), {"candidate": REV, "cells": {}, "pacing": {"verdict": "pass"}, **fields})

        handoff = {"verdict": "handoff", "handoff": {"obligation": "#123", "reason": "preservation is unqualified"}}
        episode_at = functools.partial(at, "fis")
        gd12 = {"deploy-restart-staging": "INVALID", "wave-halt": "MET"}
        safety = ("receipt", "classes", "host-loss", "columns", "safety", "structural", "kinds")

        def uncited(record, ctx, inputs, results):
            target = results["acc"]
            for part in safety:
                target = target[part]
            target.pop("simulation")

        rows = [(gd("GD-9", verdict="INVALID"), "census-full-staging", "MISSING"),
                (gd("GD-9", verdict="INCONCLUSIVE"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", status="HALTED"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-12", verdict="PARTIAL", objectives={}), "wave-halt", "UNVERIFIED"),
                (gd("GD-11", verdict="NOT_MET"), "unknown-write-tabletop", "FAILED"),
                (at("hit", ("receipt", "verdict"), "handoff"), "hit-latency", "FAILED"),
                (at("hit", ("receipt", "verdict"), "inconclusive"), "hit-latency", "UNVERIFIED"),
                (at("hit", ("receipt", "candidate"), "d" * 40), "hit-latency", "STALE"),
                (at("fis", ("reasons",), ["role owner has 0 receipts"]), "fis-pause", "UNVERIFIED"),
                (at("fis", ("revision",), "d" * 40), "fis-pause", "STALE"),
                (at("fis", ("episode", "verdict"), "DISPROVEN"), "fis-pause", "FAILED"),
                (at("fis", ("episode", "status"), "NOT_STARTED"), "fis-pause", "UNVERIFIED"),
                (at("acc", ("receipt", "classes", "host-loss", "columns", "safety", "structural", "reasons"),
                    ["preservation is unqualified"]), "host-loss-safety", "UNVERIFIED"),
                (review("FAILED"), "support-model", "FAILED"),
                (review("UNVERIFIED"), "support-model", "UNVERIFIED"),
                (unapproved, "rollback-refusal-retention", "MISSING"),
                (gd("GD-9", verdict="INVALID", status="HALTED"), "census-full-staging", "MISSING"),
                (gd("GD-9", status="FAILED_TO_INJECT", revision="d" * 40), "census-full-staging", "STALE"),
                (gd("GD-9", revision=None), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", catalog_sha256="0" * 64), "census-full-staging", "STALE"),
                (gd("GD-9", package_sha256="0" * 64), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", mode="rehearsal"), "census-full-staging", "MISSING"),
                (gd("GD-12", objectives={"wave-halt": "NOT_MET"}), "wave-halt", "FAILED"),
                (gd("GD-12", objectives={"wave-halt": "NOT_MET"}), "deploy-restart-staging", "VERIFIED"),
                (gd("GD-12", objectives={"wave-halt": "MET"}), "wave-halt", "VERIFIED"),
                (gd("GD-12", objectives={"wave-halt": "maybe"}), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", verdict="PARTIAL", objectives=gd12), "deploy-restart-staging", "MISSING"),
                (gd("GD-12", verdict="PARTIAL", objectives=gd12), "wave-halt", "VERIFIED"),
                (gd("GD-11", executor="Operator-A ", author="operator-a"), "unknown-write-tabletop", "UNVERIFIED"),
                (gd("GD-11", executor=None), "unknown-write-tabletop", "UNVERIFIED"),
                (edits(episode_at(("revision",), "d" * 40), episode_at(("reasons",), [
                    "role owner ran at revision d, not c"])), "fis-pause", "STALE"),
                (episode_at(("drift",), ["the episode ran 'aws:ebs:volume-io-latency'"]), "fis-pause", "STALE"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "verdict"), "INVALID")),
                 "fis-pause", "MISSING"),
                (edits(episode_at(("episode", "verdict"), "DISPROVEN"), episode_at(("reasons",), [
                    "role owner is uncredited"])), "fis-pause", "FAILED"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "abort"), "stopped")),
                 "fis-pause", "VERIFIED"),
                (episode_at(("episode", "status"), "HALTED"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "release_proof"), False), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "quarantine"), "marker stays"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "hardware_manifest"), {"sha256": "0" * 64}), "fis-pause", "UNVERIFIED"),
                (hit(**handoff), "hit-latency", "UNVERIFIED"),
                (hit(**handoff), "suffix-damage", "FAILED"),
                (hit(**{**handoff, "pacing": {"verdict": "handoff"}}), "hit-latency", "FAILED"),
                (hit(**{**handoff, "cells": {"request-weighted/idle/0": {"verdict": "fail"}}}), "hit-latency",
                 "FAILED"),
                (hit(**{**handoff, "cells": {"request-weighted/publish/50": {"verdict": "fail"}}}), "hit-latency",
                 "UNVERIFIED"),
                (hit(**{**handoff, "candidate": "d" * 40}), "suffix-damage", "VERIFIED"),
                (gd("GD-9", verdict="DISPROVEN", status="HALTED"), "census-full-staging", "FAILED"),
                (gd("GD-12", status="HALTED", objectives={"wave-halt": "NOT_MET"}), "wave-halt", "FAILED"),
                (gd("GD-12", status="HALTED", objectives={"wave-halt": "NOT_MET"}), "deploy-restart-staging",
                 "UNVERIFIED"),
                (gd("GD-11", verdict="NOT_MET", executor="operator-a"), "unknown-write-tabletop", "FAILED"),
                (gd("GD-11", author=None), "unknown-write-tabletop", "UNVERIFIED"),
                (gd("GD-12", objectives={"wave-halt": None}), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", objectives=["wave-halt"]), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", objectives={"deploy-restart-staging": "MET"}), "wave-halt", "VERIFIED"),
                (gd("GD-9", id="GD-10"), "census-full-staging", "MISSING"),
                (episode_at(("episode", "lane_receipt_sha256"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "lane_receipt_sha256"), "0" * 64), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "profile_sha256"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "fis_profiles_sha256"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "custody_unknown"), "the lane was killed"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "fault_end_unconfirmed"), True), "fis-pause", "UNVERIFIED"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "abort"), "issued")),
                 "fis-pause", "UNVERIFIED"),
                (edits(episode_at(("episode", "status"), "FAILED_TO_INJECT"), episode_at(("revision",), "d" * 40)),
                 "fis-pause", "STALE"),
                (edits(episode_at(("episode", "verdict"), "DISPROVEN"), episode_at(("drift",), ["moved"])),
                 "fis-pause", "STALE"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "verdict"), "DISPROVEN")),
                 "fis-pause", "FAILED"),
                (hit(candidate=None), "hit-latency", "UNVERIFIED"),
                (hit(candidate=None, **handoff), "suffix-damage", "VERIFIED"),
                (at("hit", ("receipt", "verdict"), "inconclusive"), "real-path", "UNVERIFIED"),
                (at("hit", ("receipt", "verdict"), "fail"), "real-path", "FAILED"),
                (gd("GD-9", verdict="MET"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", verdict="PASSED"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", verdict="MET", objectives={"census-full-staging": "MET"}), "census-full-staging",
                 "UNVERIFIED"),
                (gd("GD-9", verdict="PARTIAL", objectives={"census-full-staging": "MET"}), "census-full-staging",
                 "UNVERIFIED"),
                (gd("GD-12", verdict="HELD"), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", verdict="PARTIAL"), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", verdict="NOT_MET", objectives={"wave-halt": "MET"}), "wave-halt", "FAILED"),
                (gd("GD-12", verdict="INCONCLUSIVE", objectives={"wave-halt": "MET"}), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", status="FAILED_TO_INJECT"), "wave-halt", "MISSING"),
                (gd("GD-11", status="FAILED_TO_INJECT"), "unknown-write-tabletop", "MISSING"),
                (gd("GD-9", verdict="DISPROVEN", revision="d" * 40), "census-full-staging", "STALE"),
                (gd("GD-11", verdict="NOT_MET", revision="d" * 40), "unknown-write-tabletop", "STALE"),
                (gd("GD-9", verdict="DISPROVEN", catalog_sha256="0" * 64), "census-full-staging", "STALE"),
                (gd("GD-9", revision="not-a-commit"), "census-full-staging", "UNVERIFIED"),
                (episode_at(("episode", "hardware_manifest"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "verdict"), "PASSED"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "verdict"), "MET"), "fis-pause", "UNVERIFIED"),
                (uncited, "host-loss-safety", "MISSING"),
                (at("acc", (*safety, "simulation"), {}), "host-loss-safety", "MISSING"),
                (at("acc", (*safety, "simulation", "verdict"), "inconclusive"), "host-loss-safety", "UNVERIFIED"),
                (at("acc", (*safety, "simulation", "verdict"), "credited"), "host-loss-safety", "UNVERIFIED"),
                (at("hit", ("receipt",), {"candidate": REV, "cells": {}, "verdict": "pass"}), "hit-latency",
                 "VERIFIED"),
                (hit(verdict="fail", handoff=handoff["handoff"]), "hit-latency", "FAILED"),
                (hit(verdict="credited"), "hit-latency", "UNVERIFIED"),
                (hit(**handoff), "end-contract", "VERIFIED"),
                (hit(**handoff), "store-qualification", "VERIFIED"),
                (review("STALE"), "support-model", "STALE"),
                (review("MISSING"), "support-model", "MISSING"),
                (at("lane", ("refusals",), [{"record": None, "code": "stale-evidence", "reason": "a step is unbound"}]),
                 "route-monotonic", "UNVERIFIED")]
        for ages in (30, None):
            for number, (edit, item, grade) in enumerate(rows):
                record, ctx, inputs, results = passing()
                if ages is None:
                    unaged(record)
                edit(record, ctx, inputs, results)
                self.assertEqual(judged(record, ctx, inputs, results)["items"][item]["grade"], grade,
                                 (ages, number, item))

    def test_each_grade_states_the_reason_its_evidence_gives(self):
        def reason(name, **changes):
            record, ctx, inputs, results = passing()
            for key, value in changes.items():
                target = results[key]
                for part in value[0][:-1]:
                    target = target[part]
                target[value[0][-1]] = value[1]
            return judged(record, ctx, inputs, results)["items"][name]["reason"]

        handoff = {"obligation": "#123", "reason": "preservation is unqualified"}
        rows = [("census-full-staging", {"gd-GD-9": (("record", "mode"), "rehearsal")},
                 "a rehearsal record of GD-9 offered for the causal package GD-9 is refused"),
                ("census-full-staging", {"gd-GD-9": (("record", "id"), "GD-10")},
                 "a causal record of GD-10 offered for the causal package GD-9 is refused"),
                ("wave-halt", {"gd-GD-12": (("record", "objectives"), {"wave-halt": "NOT_MET"})},
                 "GD-12 reads MET and its objective for wave-halt reads NOT_MET"),
                ("fis-pause", {"fis": (("episode",), {**episode()["episode"], "verdict": "DISPROVEN",
                                                    "first_failure": "a takeover command was issued"})},
                 "the episode reads DISPROVEN: a takeover command was issued"),
                ("hit-latency", {"hit": (("receipt",), {"verdict": "fail", "candidate": REV, "cells": {},
                                                       "reasons": ["the scan phase missed its bound"],
                                                       "pacing": {"verdict": "fail", "reason": "pacing fell short"}})},
                 "the hit gate reads fail: the scan phase missed its bound; pacing fell short"),
                ("hit-latency", {"hit": (("receipt",), {"verdict": "handoff", "candidate": REV, "cells": {},
                                                       "pacing": {"verdict": "pass"}, "handoff": handoff})},
                 "the hit gate reads inconclusive: preservation #123 hands off: preservation is unqualified"),
                ("hit-latency", {}, "the hit gate reads pass"),
                ("real-path", {"hit": (("receipt", "verdict"), "fail")},
                 "gate real-path is lifted, and the hit gate it qualifies reads FAILED: the hit gate reads fail"),
                ("route-monotonic", {}, "credited"),
                ("route-monotonic", {"lane": (("refusals",), [{"record": None, "code": "stale-evidence",
                                                                "reason": "a step is unbound"}])},
                 "stale-evidence: a step is unbound")]
        for name, changes, expected in rows:
            self.assertEqual(reason(name, **changes), expected, (name, changes))
        record, ctx, inputs, results = passing()
        inputs["lanes"] = []
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["route-monotonic"]["reason"],
                         "no lane evidence for job workspace")

    def test_a_refused_run_record_grades_unverified_and_the_receipt_is_written(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-9"] = rd.Refusal("the game-day run record is no object")
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "UNVERIFIED")
        self.assertTrue(receipt["evidence"]["gamedays"]["GD-9"]["identity"]["refused"].startswith("refused"))

    def test_a_grade_read_from_a_run_record_carries_the_run_record_mark(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-2"] = run_record("GD-2", verdict="DISPROVEN")
        results["gd-GD-11"] = rd.Refusal("the game-day run record is no object")
        inputs["gamedays"] = [g for g in inputs["gamedays"] if g["id"] != "GD-12"]
        items = judged(record, ctx, {**inputs, "date": "2027-06-01"}, results)["items"]
        read = {i["id"] for i in record["items"] if (i["source"] or "").startswith("gameday:")
                and i["source"] not in ("gameday:GD-11", "gameday:GD-12")}
        self.assertEqual({name for name, i in items.items() if "run_record_graded" in i}, read)
        # A failed run and an aged one keep the mark; a record its judge refused and an absent one were never read.
        self.assertEqual([(items[name]["grade"], items[name].get("run_record_graded")) for name in (
            "host-loss-multi-shard-staging", "census-full-staging", "unknown-write-tabletop", "wave-halt")],
            [("FAILED", True), ("STALE", True), ("UNVERIFIED", None), ("MISSING", None)])
        # A record of another package is parsed, and its id and mode are read, before it is refused.
        record, ctx, inputs, results = passing()
        results["gd-GD-9"] = run_record("GD-11")
        offered = judged(record, ctx, inputs, results)["items"]["census-full-staging"]
        self.assertEqual((offered["grade"], offered.get("run_record_graded")), ("MISSING", True))

    def test_a_tabletop_record_offered_under_a_causal_package_is_refused(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-9"] = run_record("GD-11")
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["census-full-staging"]["grade"], "MISSING")

    def test_a_reviewer_cannot_grade_not_applicable(self):
        record, ctx, inputs, results = passing()
        next(r for r in inputs["reviews"] if r["item"] == "support-model")["grade"] = "NOT APPLICABLE"
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, inputs, results)

    def test_a_reviewer_entry_of_another_revision_grades_stale(self):
        record, ctx, inputs, results = passing()
        other, named = "d" * 40, ("support-model", "safety-alarm-routing-production", "vendor-escalation")
        for review in inputs["reviews"]:
            if review["item"] in named:
                review["revision"] = other
            if review["item"] == "vendor-escalation":
                review["grade"] = "FAILED"
        receipt = judged(record, ctx, inputs, results)
        # The binding decides before the reviewer's grade, whatever invalidators the item lists.
        for name in named:
            item = receipt["items"][name]
            self.assertEqual((item["grade"], item["reason"], item["reviewer_graded"]),
                             ("STALE", f"the evidence names revision {other}, not {REV}", True), name)
            self.assertEqual(item["identity"], {"reviewer": "reviewer-a", "date": "2026-11-20",
                                                "artifact_sha256": "7" * 64, "revision": other}, name)
        self.assertEqual(receipt["items"]["security-review"]["grade"], "VERIFIED")
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertIn("floor items ['safety-alarm-routing-production'] are unresolved", receipt["reasons"][0])

    def test_dated_evidence_ages_at_its_limit_and_undated_or_future_evidence_is_unverified(self):
        record, ctx, inputs, results = passing()
        reasons = {"2026-12-21": "the evidence of 2026-11-20 is older than 30 days",
                   "2026-11-19": "the evidence is dated 2026-11-20, after the judging day 2026-11-19"}
        for today, grade in (("2026-12-20", "VERIFIED"), ("2026-12-21", "STALE"), ("2026-11-19", "UNVERIFIED")):
            receipt = judged(record, ctx, {**inputs, "date": today}, results)
            self.assertEqual(receipt["items"]["census-full-staging"]["grade"], grade, today)
            if today in reasons:
                self.assertEqual(receipt["items"]["census-full-staging"]["reason"], reasons[today])
                self.assertIsNone(receipt["valid_until"])
        results["gd-GD-9"]["identity"]["date"] = None
        undated = judged(record, ctx, inputs, results)["items"]["census-full-staging"]
        self.assertEqual((undated["grade"], undated["reason"]),
                         ("UNVERIFIED", "the inputs or the evidence name no date to age it by"))
        self.assertEqual(judged(record, ctx, {k: v for k, v in inputs.items() if k != "date"}, results)["items"][
            "support-model"]["grade"], "UNVERIFIED")
        self.assertEqual(judged(*passing())["valid_until"], "2026-12-20")

    def test_the_exception_register_rejects_each_flaw(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        for changes, state in (({"note": "x"}, "rejected: it holds keys ['note']"),
                               ({"item": "no-item"}, "rejected: it names no item"),
                               ({"item": "oncall-coverage"}, "rejected: the item is resolved"),
                               ({"approver": "service-owner"}, "rejected: its approver is not the risk authority"),
                               ({"approver": "someone"}, "rejected: its approver is not the risk authority"),
                               ({"approver": "Risk-Authority"}, "rejected: its approver is not the risk authority"),
                               ({"approver": " risk-authority "}, "rejected: its approver is not the risk authority"),
                               ({"expiry": "2026-11-21"}, "accepted")):
            inputs["exceptions"] = [{**self.exception("support-model"), **changes}]
            self.assertTrue(judged(record, ctx, inputs, results)["exceptions"][0]["state"].startswith(state), state)
        inputs["exceptions"] = [self.exception("support-model")]
        receipt = judged(record, ctx, {k: v for k, v in inputs.items() if k != "date"}, results)
        self.assertEqual(receipt["exceptions"][0]["state"], "rejected: the inputs name no date to check its expiry by")

    def test_objectives_off_their_shape_grade_unverified_and_list_no_refusal(self):
        record, ctx, inputs, results = passing()
        for objectives in (5, "abc", ["wave-halt"]):
            results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL", objectives=objectives)
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["items"]["wave-halt"]["grade"], "UNVERIFIED")
            self.assertEqual(receipt["evidence"]["gamedays"]["GD-12"]["refused"], [])

    def test_a_lifted_monitors_gate_with_unresolved_items_is_contradicted(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            for removed in ("alarm-basis", "safety-alarm-routing-production"):
                record, ctx, inputs, results = all_lifted(Path(temp))
                inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != removed]
                receipt = judged(record, ctx, inputs, results)
                self.assertEqual(receipt["contradicted"], {"monitors": f"gate monitors is lifted while its items "
                                                                       f"['{removed}'] are unresolved"})
                self.assertFalse(receipt["ready"])

    def test_a_lifted_acceptance_gate_needs_an_accepted_receipt(self):
        record, ctx, inputs, results = passing()
        self.assertNotIn("acceptance", judged(record, ctx, inputs, results)["contradicted"])
        results["acc"] = acceptance_receipt(accepted=False)
        receipt = judged(record, ctx, inputs, results)
        self.assertIn("acceptance", receipt["contradicted"])
        self.assertEqual(receipt["items"]["host-loss-safety"]["grade"], "VERIFIED")
        results["acc"] = acceptance_receipt(revision="d" * 40)
        receipt = judged(record, ctx, inputs, results)
        self.assertIn("acceptance", receipt["contradicted"])
        self.assertEqual(receipt["classes"]["host-loss"]["simulation"]["grade"], "STALE")
        receipt = judged(record, ctx, {k: v for k, v in inputs.items() if k != "acceptance"}, results)
        self.assertEqual(receipt["contradicted"], {
            "acceptance": "gate acceptance is lifted while no acceptance receipt bound to the revision is accepted"})

    def test_class_cells_read_their_own_items_and_the_acceptance_binding(self):
        record, ctx, inputs, results = passing()
        results["acc"] = acceptance_receipt(revision="d" * 40)
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL",
                                         objectives={"deploy-restart-staging": "MET", "wave-halt": "NOT_MET",
                                                     "deploy-restart-staging-safety": "MET"})
        cells = judged(record, ctx, inputs, results)["classes"]
        self.assertEqual(cells["host-loss"]["simulation"]["grade"], "STALE")
        self.assertEqual(cells["deploy-restart"]["staging"]["grade"], "VERIFIED")
        self.assertEqual(cells["power-loss"]["staging"], {
            "grade": "EXCLUDED", "reason": record["classes"]["power-loss"]["excluded"]["staging"]["reason"]})
        self.assertEqual(cells["host-loss"]["acceptance_verdict"], {
            "grade": "STALE", "reason": f"the evidence names revision {'d' * 40}, not {REV}"})
        self.assertNotIn("model", record["classes"]["host-loss-multi-shard"]["evidence"])
        self.assertEqual(cells["host-loss-multi-shard"]["model"], {"grade": "MISSING", "citations": []})
        self.assertNotIn("acceptance_verdict", cells["host-loss-multi-shard"])
        absent = judged(record, ctx, {k: v for k, v in inputs.items() if k != "acceptance"}, results)["classes"]
        self.assertEqual(absent["host-loss"]["acceptance_verdict"], {"grade": "MISSING",
                                                                    "reason": "no acceptance inputs"})

    def test_a_class_cell_reads_a_not_applicable_item_as_worse_than_a_verified_one(self):
        record, ctx, inputs, results = passing()
        waived = item(record, "rollback-refusal-staging")
        self.assertEqual((waived["source"], waived["floor"]), ("gameday:GD-13", None))
        waived["applicability"] = {"not_applicable": "no refusal path in this wave", "approver": "risk-authority"}
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["rollback-refusal-staging"]["grade"], "NOT APPLICABLE")
        self.assertEqual(receipt["items"]["rollback-refusal-staging-safety"]["grade"], "VERIFIED")
        self.assertEqual(receipt["classes"]["rollback-refusal"]["staging"]["grade"], "NOT APPLICABLE")

    def test_a_contradicted_lift_or_an_accepted_exception_alone_keeps_ready_false(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
            inputs["exceptions"] = [self.exception("support-model")]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["gates"], receipt["contradicted"],
                              receipt["ready"]), ("READY WITH EXPLICIT EXCEPTIONS", {}, {}, False))
            self.assertEqual(receipt["valid_until"], "2026-12-20")
            inputs["exceptions"] = [self.exception("support-model", expiry="2026-12-01")]
            self.assertEqual(judged(record, ctx, inputs, results)["valid_until"], "2026-12-01")
            record, ctx, inputs, results = all_lifted(Path(temp))
            results["acc"] = acceptance_receipt(accepted=False)
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["gates"], list(receipt["contradicted"]),
                              receipt["ready"]), ("READY", {}, ["acceptance"], False))

    def test_a_failure_class_no_row_names_keeps_the_verdict_not_ready(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            dropped = {i["id"] for i in record["items"] if i["class"] == "successor-death"}
            record["classes"].pop("successor-death")
            record["items"] = [i for i in record["items"] if i["id"] not in dropped]
            record["unmapped"]["FC10"] = "the owner defers the successor-death scenario"
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] not in dropped]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["ready"]), ("NOT READY", False))
            self.assertIn("failure class FC10 has no class row: the owner defers the successor-death scenario",
                          receipt["reasons"])

    def test_a_lifted_real_path_gate_and_its_hit_gate_must_agree(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            results["hit"]["receipt"]["verdict"] = "fail"
            inputs["exceptions"] = [self.exception("hit-latency")]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["items"]["real-path"]["grade"], "FAILED")
            self.assertEqual(receipt["exceptions"][0]["state"], "accepted")
            self.assertIn("real-path", receipt["contradicted"])
            self.assertEqual((receipt["recommended_verdict"], receipt["ready"]), ("NOT READY", False))

    def test_a_non_finite_exception_field_is_listed_empty_and_the_receipt_renders(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        for bad in (float("inf"), [float("nan")], {"x": float("-inf")}):
            inputs["exceptions"] = [{**self.exception("support-model"), "reason": bad}]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["exceptions"][0]["state"], "rejected: incomplete, it lacks ['reason']")
            self.assertIsNone(receipt["exceptions"][0]["reason"])
            self.assertEqual(receipt["exception_register_sha256"], mf.canonical(receipt["exceptions"]))
            try:
                json.dumps(receipt, allow_nan=False)
            except ValueError as error:
                self.fail(f"the receipt holds a non-finite number: {error}")

    def test_a_refused_lane_keeps_the_digest_of_the_bytes_its_items_read(self):
        record, ctx, inputs, results = passing()
        results["lane"] = {"missing": "refused: Refusal: the lane receipt is not JSON", "read": {"lane": "3" * 64}}
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["route-monotonic"]["grade"], "UNVERIFIED")
        self.assertEqual(receipt["items"]["route-monotonic"]["identity"], {"read": {"lane": "3" * 64}})
        self.assertEqual(receipt["evidence"]["lanes"]['["workspace", null]']["read"], {"lane": "3" * 64})

    def test_a_null_lane_passes_the_inputs_check_only_for_a_failed_injection(self):
        record, ctx, inputs, results = passing()
        inputs["fis"] = {"fis-pause": {"episode": "fis", "lane": None}}
        results["fis"] = {"episode": {**episode()["episode"], "status": "FAILED_TO_INJECT"}, "lane": False,
                          "identity": {"episode_sha256": "6" * 64}}
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["fis-pause"]["grade"], "MISSING")

    def test_owning_judges_that_change_during_a_run_refuse_the_receipt(self):
        changed = {**rd.OWNING_SHA256, "hardware-lane.py": "0" * 64}
        with mock.patch.object(rd, "owning_digests", return_value=changed), self.assertRaises(rd.Refusal) as caught:
            judged(*passing())
        self.assertIn("owning judges ['hardware-lane.py'] changed while the judge ran", str(caught.exception))

    def test_a_budget_change_stales_its_runs_and_a_blocked_package_earns_nothing(self):
        record, ctx, inputs, results = passing()
        ctx["gamedays"]["budgets"]["planned-handoff-dark-time"]["value"] = 30
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["planned-handoff-staging"]["grade"], "STALE")
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "VERIFIED")
        record, ctx, inputs, results = passing()
        package(ctx["gamedays"], "GD-9")["prerequisites"] = list(package(CTX["gamedays"], "GD-9")["prerequisites"])
        inputs["gamedays"][8]["catalog_sha256"] = digest_of(ctx, "GD-9")
        results["gd-GD-9"]["record"]["catalog_sha256"] = digest_of(ctx, "GD-9")
        item = judged(record, ctx, inputs, results)["items"]["census-full-staging"]
        self.assertEqual(item["grade"], "UNVERIFIED")
        self.assertIn("the committed package is blocked", item["reason"])
        results["gd-GD-9"]["record"]["verdict"] = "DISPROVEN"
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["census-full-staging"]["grade"], "FAILED")

    def test_an_exception_approver_is_the_risk_authority_apart_from_the_owner_and_the_launch_authority(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        for changes, state in (({"risk_owner": "risk-authority"}, "rejected: its approver approves its own risk"),
                               ({"risk_owner": " Risk-Authority "}, "rejected: its approver approves its own risk"),
                               ({"expiry": "never"}, "rejected: its expiry is no YYYY-MM-DD"),
                               ({"expiry": "2026-13-45"}, "rejected: its expiry is no YYYY-MM-DD"),
                               ({"reason": "  "}, "rejected: incomplete, it lacks ['reason']"),
                               ({"risk_owner": "", "compensating_control": " "},
                                "rejected: incomplete, it lacks ['compensating_control', 'risk_owner']")):
            inputs["exceptions"] = [{**self.exception("support-model"), **changes}]
            self.assertEqual(judged(record, ctx, inputs, results)["exceptions"][0]["state"], state, changes)
        record["authority"]["launch"] = "Risk-Authority"
        record["gates"]["authority"]["lifted"] = False
        inputs["exceptions"] = [self.exception("support-model")]
        receipt = judged(record, ctx, inputs, results)
        self.assertTrue(receipt["exceptions"][0]["state"].startswith("rejected: its approver is the launch authority"))
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        record["authority"]["launch"] = None
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["exceptions"][0]["state"], "accepted")
        self.assertEqual((receipt["recommended_verdict"], receipt["reasons"]),
                         ("NOT READY", ["the authority gate is open: role launch is null"]))

    def test_a_rejected_exception_keeps_only_its_declared_fields(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        inputs["exceptions"] = [{**self.exception("support-model"), "note": float("nan")}]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(set(receipt["exceptions"][0]), rd.EXCEPTION_KEYS | {"state"})
        self.assertTrue(receipt["exceptions"][0]["state"].startswith("rejected: it holds keys ['note']"))
        try:
            json.dumps(receipt, allow_nan=False)
        except ValueError as error:
            self.fail(f"the receipt holds a non-finite number: {error}")

    def test_an_age_past_the_calendar_bounds_valid_until_at_the_last_date(self):
        record, ctx, inputs, results = passing()
        next(i for i in record["items"] if i["id"] == "census-full-staging")["max_age_days"] = 10 ** 12
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "VERIFIED")
        self.assertEqual(receipt["valid_until"], "2026-12-20")
        for i in record["items"]:
            i["max_age_days"] = 10 ** 12
        self.assertEqual(judged(record, ctx, inputs, results)["valid_until"], "9999-12-31")

    def test_a_run_record_judged_without_a_catalog_lists_its_objectives_refused(self):
        record = copy.deepcopy(BASE)
        without_catalog(record)
        ctx = copy.deepcopy(CTX)
        ctx["gamedays"], ctx["files"]["gamedays_sha256"] = None, None
        inputs = {"revision": REV, "gamedays": [{"id": "GD-12", "package_sha256": "9" * 64,
                                                 "catalog_sha256": "1" * 64, "record": "gd"}]}
        receipt = judged(record, ctx, inputs, {"gd": run_record("GD-12", objectives={"wave-halt": "MET"})})
        self.assertEqual(len(receipt["evidence"]["gamedays"]["GD-12"]["refused"]), 1)
        self.assertEqual(receipt["items"]["wave-halt"]["grade"], "MISSING")

    def test_an_inputs_file_off_its_shape_is_refused(self):
        record, ctx, inputs, results = passing()
        review = inputs["reviews"][0]
        bad = [{"date": "2026-02-30"}, {"acceptance": ""}, {"lanes": [{"job": "workspace", "module": None}]},
               {"lanes": inputs["lanes"] * 2}, {"fis": {"fis-unknown": {"episode": "e", "lane": "l"}}},
               {"fis": {"fis-pause": {"episode": "", "lane": "l"}}}, {"gamedays": [{**inputs["gamedays"][0],
                                                                                  "id": "GD-15"}]},
               {"gamedays": [{**inputs["gamedays"][0], "package_sha256": "x"}]},
               {"gamedays": inputs["gamedays"][:1] * 2}, {"runbooks": {"RB-missing": "d" * 64}},
               {"runbooks": []}, {"reviews": [{**review, "reviewer": "  "}]}, {"reviews": [{**review, "reason": ""}]},
               {"reviews": [review, review]}, {"exceptions": [{"reason": "x"}]}, {"exceptions": {}},
               {"hit_gate": ""}, {"lanes": [{**inputs["lanes"][0], "job": ""}]},
               {"lanes": [{**inputs["lanes"][0], "evidence": ""}]}, {"lanes": [{**inputs["lanes"][0], "module": ""}]},
               {"fis": {"fis-pause": {"episode": "fis", "lane": ""}}},
               {"fis": {"fis-pause": {"episode": "fis", "lane": "fis-lane", "extra": 1}}},
               {"gamedays": [{**inputs["gamedays"][0], "extra": 1}]},
               {"gamedays": [{**inputs["gamedays"][0], "record": ""}]},
               {"gamedays": [{**inputs["gamedays"][0], "catalog_sha256": "x"}]},
               {"reviews": [{**review, "artifact_sha256": "7" * 63}]}, {"reviews": [{**review, "date": "2026-02-30"}]},
               {"reviews": [{**review, "extra": 1}]}, {"lanes": {}}, {"gamedays": {}}, {"reviews": {}},
               {"reviews": [{k: v for k, v in review.items() if k != "revision"}]},
               {"reviews": [{**review, "revision": "d" * 39}]}, {"reviews": [{**review, "revision": None}]}]
        for change in bad:
            with self.assertRaises(rd.Refusal, msg=change):
                judged(record, ctx, {**inputs, **change}, results)
        typed = [list(inputs), {**inputs, "revision": 5}, {**inputs, "lanes": [["job", "module", "evidence"]]},
                 {**inputs, "fis": ["fis-pause"]}, {**inputs, "fis": {"fis-pause": ["episode", "lane"]}},
                 {**inputs, "gamedays": [list(inputs["gamedays"][0])]}, {**inputs, "reviews": [list(review)]},
                 {**inputs, "exceptions": ["item"]}, {k: v for k, v in inputs.items() if k != "revision"}]
        for value in typed:
            with self.assertRaises(rd.Refusal, msg=value) as caught:
                judged(record, ctx, value, results)
            self.assertIn("malformed inputs file", str(caught.exception))

    def test_an_inputs_file_may_name_every_input_every_profile_and_lanes_that_differ_in_job_or_module(self):
        record, ctx, inputs, results = passing()
        results["lane-m"] = results["lane-k"] = results["lane"]
        inputs.update(runbooks={}, exceptions=[], fis=dict.fromkeys(ctx["fis"]["profiles"], inputs["fis"]["fis-pause"]))
        inputs["lanes"] += [{"job": "workspace", "module": "kestrike", "evidence": "lane-m"},
                            {"job": "kani", "module": None, "evidence": "lane-k"}]
        self.assertEqual(set(inputs), rd.INPUT_KEYS)
        self.assertGreater(len(inputs["fis"]), 1)
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual({i["grade"] for i in receipt["items"].values()}, {"VERIFIED", "NOT APPLICABLE"})
        self.assertEqual(set(receipt["evidence"]["lanes"]), {'["workspace", null]', '["workspace", "kestrike"]',
                                                             '["kani", null]'})

    def test_a_record_of_a_lane_with_a_module_reads_that_lane(self):
        record, ctx, inputs, results = passing()
        ctx["catalog"]["lane-loom"] = {"job": "loom", "module": "kestrike"}
        item(record, "route-monotonic").update(kind="model", source="record:lane-loom")
        inputs["lanes"].append({"job": "loom", "module": "kestrike", "evidence": "lane-m"})
        results["lane-m"] = {**results["lane"], "obligations": ["lane-loom"]}
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["route-monotonic"]["grade"], "VERIFIED")
        results["lane-m"] = {"obligations": [], "refusals": [], "revision": "d" * 40, "receipt_sha256": "3" * 64,
                             "judge_sha256": None}
        stale = judged(record, ctx, inputs, results)["items"]["route-monotonic"]
        self.assertEqual((stale["grade"], stale["identity"]["module"]), ("STALE", "kestrike"))

    def test_a_refused_receipt_grades_unverified_and_a_malformed_inputs_file_is_refused(self):
        record, ctx, inputs, results = passing()
        results["hit"] = rd.Refusal("the campaign is not an object")
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["hit-latency"]["grade"], "UNVERIFIED")
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, {**inputs, "packages": {}}, results)
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, {**inputs, "reviews": [{**inputs["reviews"][0], "item": "route-monotonic"}]}, results)

    def test_class_cells_take_the_worst_citation_and_name_what_grades_nothing(self):
        record, ctx, inputs, results = passing()
        results["acc"]["receipt"]["classes"]["host-loss"]["columns"]["containment"]["structural"]["kinds"][
            "simulation"]["verdict"] = "fail"
        results["acc"]["receipt"]["classes"]["host-loss"]["verdict"] = "fail"
        results["acc"]["receipt"]["classes"]["host-loss"]["columns"]["conservation"]["structural"]["kinds"][
            "simulation"]["verdict"] = "fail"
        record["sources"]["drill"] = {"kind": "simulation", "owner": "#290", "evidence": "a drill receipt"}
        record["classes"]["host-loss-multi-shard"]["excluded"].pop("simulation", None)
        record["classes"]["host-loss-multi-shard"]["evidence"]["simulation"] = ["drill:host-loss-drill"]
        cells = judged(record, ctx, inputs, results)["classes"]
        self.assertEqual(cells["host-loss"]["simulation"]["grade"], "FAILED")
        self.assertEqual(cells["host-loss"]["model"]["grade"], "VERIFIED")
        self.assertEqual(cells["host-loss"]["acceptance_verdict"]["grade"], "FAILED")
        self.assertEqual(cells["process-kill"]["acceptance_verdict"], {"grade": "VERIFIED",
                                                                       "reason": "the acceptance class reads pass"})
        results["acc"]["receipt"]["classes"]["process-kill"]["verdict"] = "credited"
        self.assertEqual(judged(record, ctx, inputs, results)["classes"]["process-kill"]["acceptance_verdict"], {
            "grade": "UNVERIFIED", "reason": "the acceptance class reads credited"})
        self.assertEqual(cells["host-loss-multi-shard"]["simulation"], {
            "grade": "MISSING", "citations": ["drill:host-loss-drill"], "ungraded": ["drill:host-loss-drill"]})
        record["sources"]["fleet"] = {"kind": "staging", "owner": "#290", "evidence": "a fleet drill receipt"}
        record["classes"]["census-full"]["evidence"]["staging"].append("fleet:census-drill")
        cell = judged(record, ctx, inputs, results)["classes"]["census-full"]["staging"]
        self.assertEqual((cell["grade"], cell["ungraded"]), ("MISSING", ["fleet:census-drill"]))


class Admission(unittest.TestCase):
    """GD-2's admission through `judge`: the run record against the seal its inputs entry pins and the game-day judge's
    own rerun over the evidence directory that entry names, over copies of the judge's held fixture. Every other
    input is `passing()`'s; the GD-2 entry binds the fixture's package and revision, under a catalog whose GD-2
    budgets let the judge read the fixture HELD (`holding`) or under `passing()`'s budgets, under which it reads
    DISPROVEN."""

    def setUp(self):
        deferred = mock.patch.dict(rd.DEFERRED, clear=True)
        deferred.start()
        self.addCleanup(deferred.stop)
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-admission-")
        self.root = Path(self.temp.name)
        self.addCleanup(self.temp.cleanup)

    @staticmethod
    def holding(ctx):
        for budget, value in HOLDING.items():
            ctx["gamedays"]["budgets"][budget]["value"] = value
        return ctx

    def admitted(self, evidence, stated=None, pinned=None, holding=True, around=None):
        """(GD-2's two item grades, the receipt's GD-2 evidence entry) when `judge` admits the run record `stated`
        (the held fixture's record by default, or a function of it) with the seal `pinned` (the fixture's by default)
        for the directory `evidence`, which the real game-day judge reruns inside the context `around`."""
        record, ctx, inputs, results = passing()
        if holding:
            self.holding(ctx)
        fixture = rd.rerun(str(HELD_EVIDENCE), ctx["gamedays"], ctx["fis"])["record"]
        with around or nullcontext():
            again = rd.rerun(None if evidence is None else str(evidence), ctx["gamedays"], ctx["fis"])
        run = fixture if stated is None else stated(copy.deepcopy(fixture)) if callable(stated) else stated
        entry = next(g for g in inputs["gamedays"] if g["id"] == "GD-2")
        entry.update(package_sha256=sha((HELD_EVIDENCE / "package.json").read_bytes()),
                     catalog_sha256=digest_of(ctx, "GD-2"), evidence=None if evidence is None else str(evidence),
                     seal_sha256=pinned or fixture["seal"]["sha256"])
        results["gd-GD-2"] = {"record": run, "identity": {"record_sha256": "8" * 64, "date": run["date"]}}
        results[None if evidence is None else str(evidence)] = again
        receipt = judged(record, ctx, {**inputs, "revision": fixture["revision"], "date": fixture["date"]}, results)
        return {i: receipt["items"][i] for i in GD2_ITEMS}, receipt["evidence"]["gamedays"]["GD-2"]

    def grades(self, items):
        return {i["grade"] for i in items.values()}

    def test_the_judges_held_fixture_is_admitted_on_its_pinned_seal_and_its_rerun(self):
        items, shown = self.admitted(HELD_EVIDENCE)
        self.assertEqual(self.grades(items), {"VERIFIED"}, items)
        self.assertEqual({i["reason"] for i in items.values()}, {"GD-2 reads HELD"})
        self.assertEqual(shown["rerun"], {"seal_sha256": sha((HELD_EVIDENCE / "injection/collected.json").read_bytes()),
                                          "run_status": "COMPLETED", "verdict": "HELD"})
        # Under `passing()`'s budgets the judge reads the fixture DISPROVEN, and a record stating so is admitted.
        items, _ = self.admitted(HELD_EVIDENCE, holding=False)
        self.assertEqual(self.grades(items), {"FAILED"}, items)

    def test_a_directory_sealed_again_after_its_collection_changed_is_refused_against_the_pinned_seal(self):
        pinned = sha((HELD_EVIDENCE / "injection/collected.json").read_bytes())
        resealed = evidence_copy(self.root, origin_row_dropped)
        again = rd.rerun(str(resealed), self.holding(passing()[1])["gamedays"], LIVE["fis"])
        # The game-day judge alone reads the resealed directory as it reads an honest one.
        self.assertEqual((again["record"]["run_status"], again["record"]["verdict"]), ("COMPLETED", "HELD"))
        resealed_sha = again["record"]["seal"]["sha256"]
        self.assertNotEqual(resealed_sha, pinned)
        # The record the judge writes for the resealed directory carries its new seal.
        items, _ = self.admitted(resealed, stated=again["record"], pinned=pinned)
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the record's seal {resealed_sha} differs from the seal_sha256 {pinned} "
                             "its inputs entry pins: the record is refused")
        # The record of the first seal, kept, beside the resealed directory.
        items, _ = self.admitted(resealed, pinned=pinned)
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the evidence's seal {resealed_sha} differs from the seal_sha256 "
                             f"{pinned} its inputs entry pins: the collection was sealed again after the pinned seal, "
                             "and the record is refused")

    def test_a_seal_refusal_reads_missing_over_a_rerun_that_reads_disproven(self):
        other = "5" * 64

        def of_another_seal(run):
            return {**run, "seal": {**run["seal"], "sha256": other}}

        # Under `passing()`'s budgets the judge reads the fixture DISPROVEN. A record of another seal beside the
        # pinned evidence is refused on its seal, and the receipt's rerun holds the DISPROVEN.
        fixture_sha = sha((HELD_EVIDENCE / "injection/collected.json").read_bytes())
        items, shown = self.admitted(HELD_EVIDENCE, stated=of_another_seal, holding=False)
        self.assertEqual(shown["rerun"]["verdict"], "DISPROVEN")
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the record's seal {other} differs from the seal_sha256 {fixture_sha} "
                             "its inputs entry pins: the record is refused")
        # The same record under a pin of its own seal: the evidence's seal is the one that differs.
        items, shown = self.admitted(HELD_EVIDENCE, stated=of_another_seal, pinned=other, holding=False)
        self.assertEqual(shown["rerun"]["verdict"], "DISPROVEN")
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the evidence's seal {fixture_sha} differs from the seal_sha256 {other} "
                             "its inputs entry pins: the collection was sealed again after the pinned seal, and the "
                             "record is refused")

    def test_a_record_stating_its_objectives_met_over_the_held_fixture_is_refused_by_name(self):
        def met(run):
            run.update(run_status="COMPLETED", verdict="HELD", result="held on 11 rules")
            for rule in run["rules"].values():
                rule.update(result="held", guardrail=None, past_stop_condition=False)
            return run

        # Under `passing()`'s budgets the judge reads the fixture DISPROVEN, and the record states it HELD.
        items, shown = self.admitted(HELD_EVIDENCE, stated=met, holding=False)
        self.assertEqual(shown["rerun"]["verdict"], "DISPROVEN")
        self.assertEqual(self.grades(items), {"FAILED"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], "the record states COMPLETED HELD and the game-day judge's rerun over the "
                             "evidence reads COMPLETED DISPROVEN: the record differs from the rerun's in ['result', "
                             "'rules', 'verdict'] and is refused")
        # A record that adds per-item objectives the judge does not write, all MET, over a rerun that reads HELD.
        items, _ = self.admitted(HELD_EVIDENCE, stated=lambda run: {**run, "objectives": dict.fromkeys(GD2_ITEMS,
                                                                                                      "MET")})
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        self.assertTrue(all(i["reason"].endswith("differs from the rerun's in ['objectives'] and is refused")
                            for i in items.values()), items)
        # A record that states less than the rerun is refused too: the rerun's record is the only one admitted.
        items, _ = self.admitted(HELD_EVIDENCE, stated=lambda run: {**run, "verdict": "INCONCLUSIVE"})
        self.assertEqual(self.grades(items), {"MISSING"}, items)

    def test_absent_evidence_leaves_a_held_record_unverified_with_its_reason(self):
        absent = self.root / "never-written"
        for evidence, reason in ((absent, f"the evidence directory {str(absent)!r} is absent"),
                                 (None, "the inputs entry names no evidence directory")):
            with self.subTest(evidence=evidence):
                items, shown = self.admitted(evidence)
                self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
                for item in items.values():
                    self.assertEqual(item["reason"], f"GD-2 reads HELD, but {reason}, so no rerun of the game-day "
                                     "judge confirms the record")
                self.assertEqual(shown["rerun"]["refused"], f"{reason}, so no rerun of the game-day judge confirms "
                                 "the record")
        # A stated failure stays a failure without its evidence.
        items, _ = self.admitted(absent, stated=lambda run: {**run, "verdict": "DISPROVEN"})
        self.assertEqual(self.grades(items), {"FAILED"}, items)

    def test_a_wrong_shaped_or_oversized_directory_is_the_judges_refusal_passed_on(self):
        def stray(directory):
            (directory / "notes.txt").write_text("an operator's note\n")

        wrong = evidence_copy(self.root, stray)
        items, _ = self.admitted(wrong)
        self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
        refusal = (f"the game-day judge refuses the evidence directory {str(wrong)!r}: notes.txt is no file of the "
                   "layout")
        self.assertTrue(all(i["reason"] == f"GD-2 reads HELD, but {refusal}" for i in items.values()), items)
        items, shown = self.admitted(HELD_EVIDENCE, around=mock.patch.object(rd.gj, "FILE_LIMIT", 1 << 10))
        self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
        self.assertIn("holds more than 1024 bytes", shown["rerun"]["refused"])
        failing = mock.patch.object(rd.gj, "judge", side_effect=KeyError("time"))
        items, shown = self.admitted(HELD_EVIDENCE, around=failing)
        self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
        self.assertEqual(shown["rerun"]["refused"], f"the game-day judge fails on the evidence directory "
                         f"{str(HELD_EVIDENCE)!r}: KeyError: 'time'")

    def test_the_gd2_entry_names_its_seal_and_evidence_and_no_other_entry_does(self):
        record, ctx, inputs, results = passing()
        gd2 = next(g for g in inputs["gamedays"] if g["id"] == "GD-2")
        shapes = {"no seal": {k: v for k, v in gd2.items() if k != "seal_sha256"},
                  "no evidence key": {k: v for k, v in gd2.items() if k != "evidence"},
                  "a seal off its shape": {**gd2, "seal_sha256": "D" * 64},
                  "an empty evidence path": {**gd2, "evidence": ""}}
        for label, entry in shapes.items():
            with self.subTest(label=label), self.assertRaises(rd.Refusal) as caught:
                judged(record, ctx, {**inputs, "gamedays": [entry]}, results)
            self.assertIn("a GD-2 entry with its seal_sha256 and its evidence directory or null", str(caught.exception))
        gd9 = next(g for g in inputs["gamedays"] if g["id"] == "GD-9")
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, {**inputs, "gamedays": [{**gd9, "seal_sha256": SEAL_PIN, "evidence": None}]}, results)
        judged(record, ctx, {**inputs, "gamedays": [{**gd2, "evidence": None}]}, results)


class Adapters(unittest.TestCase):
    """The real owning-judge adapters over files in a temp directory, with a stub hardware lane where a case needs
    the lane to refuse."""

    def setUp(self):
        deferred = mock.patch.dict(rd.DEFERRED, clear=True)
        deferred.start()
        self.addCleanup(deferred.stop)
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-adapters-")
        self.root = Path(self.temp.name)
        self.judges = rd.Judges(LIVE, gate.lane_module())

    def tearDown(self):
        self.temp.cleanup()

    def write(self, name, value):
        path = self.root / name
        path.write_text(json.dumps(value))
        return str(path)

    def test_the_rerun_adapter_judges_the_named_directory_and_keeps_the_output_out_of_it(self):
        evidence = evidence_copy(self.root)
        result = self.judges.rerun(str(evidence))
        # The committed catalog leaves GD-2's budgets null, so the fixture's working values bound its rules.
        self.assertEqual((result["record"]["verdict"], result["identity"]["seal_sha256"]),
                         ("HELD", sha((evidence / "injection/collected.json").read_bytes())))
        with self.assertRaises(rd.Refusal) as caught:
            rd.guard_output(str(evidence / "receipt.json"), self.judges)
        self.assertIn("names evidence this run read", str(caught.exception))
        rd.guard_output(str(self.root / "receipt.json"), self.judges)
        self.assertEqual(self.judges.rerun(None), rd.rerun(None, LIVE["gamedays"], LIVE["fis"]))
        self.assertIn("is absent", self.judges.rerun(str(self.root / "absent"))["missing"])

    def test_a_run_record_is_parsed_with_its_digest_and_date(self):
        path = self.write("gd.json", {"id": "GD-9", "date": "2026-11-20"})
        result = self.judges.gameday(path)
        self.assertEqual(result["record"], {"id": "GD-9", "date": "2026-11-20"})
        self.assertEqual(result["identity"]["date"], "2026-11-20")
        self.assertEqual(result["identity"]["record_sha256"], hashlib.sha256(Path(path).read_bytes()).hexdigest())
        with self.assertRaises(rd.Refusal):
            self.judges.gameday(self.write("list.json", []))

    def test_a_rehearsal_record_is_hashed_from_its_bytes_whatever_they_hold(self):
        record = self.root / "rehearsal.txt"
        record.write_bytes(b"Walked RB-hold-device on 2026-11-21.\n\xff")
        self.assertEqual(self.judges.rehearsal(str(record)),
                         {"record_sha256": hashlib.sha256(record.read_bytes()).hexdigest()})
        with self.assertRaises(rd.Refusal) as caught:
            rd.guard_output(str(record), self.judges)
        self.assertIn("names evidence this run read", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.rehearsal("d" * 64)
        self.assertIn("is unreadable", str(caught.exception))

    def test_a_fault_injection_episode_binds_to_its_lane_receipt(self):
        def receipt(**fields):
            return {"envelope": EPISODE_ENVELOPE, "fis": {"profile": "fis-pause", "episode": "ep-1",
                                                         "status": "COMPLETED", "verdict": "HELD", **fields}}
        episode = self.write("e.json", receipt())
        other = self.write("l.json", {"hardware": {"episode": "ep-2", "revision": REV}})
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-pause", {"episode": episode, "lane": other}, REV)
        self.assertIn("not the fault-injection episode 'ep-1'", str(caught.exception))
        hardware = {"episode": "ep-1", "revision": REV, "profile": "fis-read", "role": "owner"}
        lane = self.write("m.json", {"envelope": LANE_ENVELOPE, "hardware": hardware})
        for other in ({"hardware": hardware}, {"envelope": LANE_ENVELOPE, "hardware": {**hardware, "role": "client"}},
                      {"envelope": LANE_ENVELOPE, "hardware": {**hardware, "profile": "fis-stop"}}):
            with self.assertRaises(rd.Refusal) as caught:
                self.judges.fis("fis-pause", {"episode": episode, "lane": self.write("o.json", other)}, REV)
            self.assertIn("no hardware lane receipt of profile fis-read role owner", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-read-latency", {"episode": episode, "lane": lane}, REV)
        self.assertIn("the episode receipt is profile 'fis-pause', not fis-read-latency", str(caught.exception))
        unnamed = self.write("u.json", receipt(episode=""))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-pause", {"episode": unnamed, "lane": self.write("n.json", {
                "envelope": LANE_ENVELOPE, "hardware": {**hardware, "episode": ""}})}, REV)
        self.assertIn("the lane receipt is episode '', not the fault-injection episode ''", str(caught.exception))
        for field in ("profile", "episode", "status", "verdict"):
            unstated = receipt()
            unstated["fis"].pop(field)
            with self.assertRaises(rd.Refusal, msg=field) as caught:
                self.judges.fis("fis-pause", {"episode": self.write("s.json", unstated), "lane": lane}, REV)
            self.assertIn("with a text profile, episode, status and verdict", str(caught.exception))
        result = self.judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV)
        self.assertTrue(result["reasons"])
        self.assertEqual(result["drift"][0], "the episode ran None, not the pinned profile's 'aws:ebs:pause-volume-io'")
        self.assertEqual(result["identity"], {"episode_sha256": hashlib.sha256(Path(episode).read_bytes()).hexdigest(),
                                              "lane_sha256": hashlib.sha256(Path(lane).read_bytes()).hexdigest()})
        pinned = LIVE["fis"]["profiles"]["fis-pause"]
        bound = {"action": pinned["action"], "timeouts": {"test_timeout_io_us": pinned["timeout_io_us"]},
                 "profile_sha256": PAUSE}
        self.assertEqual(self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**bound)),
                                                       "lane": lane}, REV)["drift"], [])
        for changes, why in (({"timeouts": {"test_timeout_io_us": 1}}, "test timeout is 1 us"),
                             ({"profile_sha256": "0" * 64}, "ran profile definition " + "0" * 64),
                             ({"fis_profiles_sha256": "0" * 64},
                              f"ran under fault-injection manifest {'0' * 64}, not the pinned {FIS_MANIFEST}")):
            drift = self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**{**bound, **changes})),
                                                  "lane": lane}, REV)["drift"]
            self.assertEqual(len(drift), 1)
            self.assertIn(why, drift[0])
        moved = self.write("mm.json", {"envelope": LANE_ENVELOPE,
                                       "hardware": {**hardware, "manifest_sha256": "0" * 64}})
        drift = self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**bound)), "lane": moved},
                                REV)["drift"]
        self.assertEqual(drift, [f"the lane receipt ran under manifest {'0' * 64}, not the pinned "
                                 f"{hashlib.sha256(LIVE['files']['hardware_profiles_sha256']).hexdigest()}"])
        pinned_lane = self.write("pm.json", {"envelope": LANE_ENVELOPE, "hardware": {
            **hardware, "manifest_sha256": sha(LIVE["files"]["hardware_profiles_sha256"])}})
        self.assertEqual(self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**bound)),
                                                       "lane": pinned_lane}, REV)["drift"], [])
        duplicated = self.root / "dup.json"
        duplicated.write_bytes(b'{"envelope": {"version": 1, "section": "fis"}, "fis": {"verdict": "DISPROVEN", '
                               b'"verdict": "HELD"}}')
        with self.assertRaises(rd.FAULTS):
            self.judges.fis("fis-pause", {"episode": str(duplicated), "lane": lane}, REV)
        for bad in ({"fis": receipt()["fis"]}, {**receipt(), "envelope": {"version": 2, "section": "fis"}},
                    receipt(verdict=["HELD"]), ["envelope", "fis"]):
            with self.assertRaises(rd.Refusal):
                self.judges.fis("fis-pause", {"episode": self.write("b.json", bad), "lane": lane}, REV)
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-pause", {"episode": episode, "lane": self.write("t.json", {
                "envelope": LANE_ENVELOPE, "hardware": ["episode", "revision"]})}, REV)
        self.assertIn("the lane receipt is episode None, not the fault-injection episode 'ep-1'",
                      str(caught.exception))
        invalid = self.write("i.json", receipt(status="NOT_STARTED", verdict="INVALID"))
        result = self.judges.fis("fis-pause", {"episode": invalid, "lane": None}, REV)
        self.assertEqual(rd.fis_grade(result, REV)["grade"], "MISSING")
        with self.assertRaises(rd.Refusal):
            self.judges.fis("fis-pause", {"episode": episode, "lane": None}, REV)

    def test_a_held_episode_bound_to_its_lane_receipt_verifies_through_the_adapter(self):
        real = gate.lane_module()
        manifest = sha(LIVE["files"]["hardware_profiles_sha256"])
        pinned = LIVE["fis"]["profiles"]["fis-pause"]
        calls = []

        class Lane:
            """The hardware lane with a profile judge that credits every receipt and records what it was asked."""
            Stop, ENVELOPE = real.Stop, real.ENVELOPE
            check_manifest, registry_rows = staticmethod(real.check_manifest), staticmethod(real.registry_rows)

            @staticmethod
            def judge_profile(platforms, name, profile, receipts, manifest_sha256, revision):
                calls.append((name, profile, receipts, manifest_sha256, revision))
                return True, []

        judges = rd.Judges(LIVE, Lane)

        def lane_receipt(cases):
            return {"envelope": LANE_ENVELOPE, "hardware": {"episode": "ep-1", "revision": REV, "profile": "fis-read",
                                                            "role": "owner", "manifest_sha256": manifest,
                                                            "cases": cases}}

        receipt = lane_receipt([{"observed": WITNESSED}])
        held = {"profile": "fis-pause", "episode": "ep-1", "status": "COMPLETED", "verdict": "HELD",
                "release_proof": True, "action": pinned["action"],
                "timeouts": {"test_timeout_io_us": pinned["timeout_io_us"]}, "profile_sha256": PAUSE,
                "fis_profiles_sha256": FIS_MANIFEST, "hardware_manifest": {"sha256": manifest},
                "effect_window": WINDOW}

        def judged_episode(changes=None, revision=REV, cases=None):
            lane = self.write("l.json", receipt if cases is None else lane_receipt(cases))
            episode = self.write("e.json", {"envelope": EPISODE_ENVELOPE, "fis": {
                **held, "lane_receipt_sha256": sha(Path(lane).read_bytes()), **(changes or {})}})
            return rd.fis_grade(judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV), revision)

        self.assertEqual(judged_episode()["grade"], "VERIFIED")
        profiles = real.check_manifest(rd.parse(LIVE["files"]["hardware_profiles_sha256"], "hardware manifest"))[1]
        self.assertEqual(calls[0], ("fis-read", profiles["fis-read"], [receipt], manifest, REV))
        self.assertEqual(judged_episode(revision="d" * 40)["grade"], "STALE")
        for changes in ({"lane_receipt_sha256": "0" * 64}, {"hardware_manifest": {"sha256": "0" * 64}},
                        {"profile_sha256": None}, {"fis_profiles_sha256": None}, {"release_proof": False}):
            self.assertEqual(judged_episode(changes)["grade"], "UNVERIFIED", changes)
        # An episode run under another manifest file than the pinned one reads STALE though its profile row is the
        # pinned row: the controller admits targets by the file's top-level fields.
        relaxed = judged_episode({"fis_profiles_sha256": "0" * 64})
        self.assertEqual((relaxed["grade"], relaxed["reason"]), (
            "STALE", f"the episode ran under fault-injection manifest {'0' * 64}, not the pinned {FIS_MANIFEST}"))
        other = judged_episode({"action": "aws:ebs:volume-io-latency"})
        self.assertEqual((other["grade"], other["reason"]), (
            "STALE", "the episode ran 'aws:ebs:volume-io-latency', not the pinned profile's 'aws:ebs:pause-volume-io'"))

    def test_a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses(self):
        real = gate.lane_module()
        manifest = sha(LIVE["files"]["hardware_profiles_sha256"])
        pinned = LIVE["fis"]["profiles"]["fis-pause"]

        class Lane:
            """The hardware lane with a profile judge that credits every receipt."""
            Stop, ENVELOPE = real.Stop, real.ENVELOPE
            check_manifest, registry_rows = staticmethod(real.check_manifest), staticmethod(real.registry_rows)
            judge_profile = staticmethod(lambda *args: (True, []))

        judges = rd.Judges(LIVE, Lane)
        held = {"profile": "fis-pause", "episode": "ep-1", "status": "COMPLETED", "verdict": "HELD",
                "release_proof": True, "action": pinned["action"],
                "timeouts": {"test_timeout_io_us": pinned["timeout_io_us"]}, "profile_sha256": PAUSE,
                "fis_profiles_sha256": FIS_MANIFEST, "hardware_manifest": {"sha256": manifest},
                "effect_window": WINDOW}
        stopped = {"status": "HALTED", "abort": "stopped", "stop_under_fault": 5, "effect_window": {**WINDOW,
                                                                                                   "end_ordinal": 6}}
        stop = [observed("timeout", 3, 2), observed("stop", 5, 2)]

        def grade(changes=None, cases=({"observed": WITNESSED},)):
            lane = self.write("l.json", {"envelope": LANE_ENVELOPE, "hardware": {
                "episode": "ep-1", "revision": REV, "profile": "fis-read", "role": "owner",
                "manifest_sha256": manifest, "cases": cases}})
            episode = self.write("e.json", {"envelope": EPISODE_ENVELOPE, "fis": {
                **held, "lane_receipt_sha256": sha(Path(lane).read_bytes()), **(changes or {})}})
            return rd.fis_grade(judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV), REV)["grade"]

        def events(*each):
            return ({"observed": list(each)},)

        self.assertEqual(grade(), "VERIFIED")
        self.assertEqual(grade(stopped, events(*stop)), "VERIFIED")
        # The window an episode names is checked against the controller marks the lane recorded with each event, so
        # a rewritten ordinal, an event before its mark and an event the receipt lacks each withhold the grade.
        refused = {
            "both ordinals rewritten to 0": ({"effect_window": {"start_ordinal": 0, "end_ordinal": 0}}, None),
            "a start one below its mark": ({"effect_window": {**WINDOW, "start_ordinal": 1}}, None),
            "an end one past its mark": ({"effect_window": {**WINDOW, "end_ordinal": 5}}, None),
            "an end at the start mark": ({"effect_window": {"start_ordinal": 2, "end_ordinal": 2}},
                                         events(observed("timeout", 3, 2), observed("restored", 5, 2))),
            "restored before the fault ended": (None, events(observed("timeout", 3, 2), observed("restored", 5, 2))),
            "no restored bytes": (None, events(observed("timeout", 3, 2))),
            "no timeout": (None, events(observed("restored", 5, 4))),
            "a timeout before the fault started": (None, events(observed("timeout", 1, None),
                                                                observed("restored", 5, 4))),
            "events naming no controller mark": (None, events(observed("timeout", 3, None),
                                                              observed("restored", 5, None))),
            "no mark and no window": ({"effect_window": None}, events(observed("timeout", 3, None),
                                                                      observed("restored", 5, None))),
            "no window": ({"effect_window": None}, None),
            "a window of another type": ({"effect_window": [2, 4]}, None),
            "ordinals of another type": ({"effect_window": {"start_ordinal": "2", "end_ordinal": True}}, None),
            "events of another kind": (None, events(*({**e, "kind": "ready"} for e in WITNESSED))),
            "no observed events": (None, ({},)),
            "no cases": (None, []),
            "cases of another type": (None, 5),
            "an event of another type": (None, events("timeout", "restored")),
            "a frontier of another type": (None, events(*({**e, "after": 2} for e in WITNESSED))),
            "an event ordinal of another type": (None, events(observed("timeout", "3", 2),
                                                              observed("restored", 5, 4))),
            "a stop at another ordinal": ({**stopped, "stop_under_fault": 4}, events(*stop)),
            "a stop after the fault ended": (stopped, events(observed("timeout", 3, 2), observed("stop", 5, 6))),
            "a stop before the timeout": ({**stopped, "stop_under_fault": 3},
                                          events(observed("stop", 3, 2), observed("timeout", 5, 2))),
            "a stop the receipt lacks": (stopped, events(observed("timeout", 3, 2))),
        }
        for name, (changes, cases) in refused.items():
            self.assertEqual(grade(changes, *([] if cases is None else [cases])), "UNVERIFIED", name)

    def test_a_lane_receipt_of_another_revision_is_hashed_and_not_credited(self):
        (self.root / "lane").mkdir()
        (self.root / "lane" / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        before = sorted(p.name for p in (self.root / "lane").iterdir())
        result = self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        self.assertEqual((result["revision"], result["obligations"]), ("d" * 40, []))
        self.assertEqual(len(result["receipt_sha256"]), 64)
        self.assertEqual(sorted(p.name for p in (self.root / "lane").iterdir()), before)
        route = item(RECORD, "route-monotonic")
        self.assertEqual(route["source"], "record:client-route-high-water")
        grade = rd.source_grade(route, RECORD, LIVE, {"lanes": {("workspace", None): result}}, REV)
        self.assertEqual((grade["grade"], grade["identity"]["receipt_sha256"]), ("STALE", result["receipt_sha256"]))

    def test_a_lane_receipt_of_the_revision_is_credited_by_the_acceptance_lane_runner_and_keeps_its_revision(self):
        (self.root / "lane").mkdir()
        (self.root / "lane" / "receipt.json").write_text(json.dumps({"revision": REV}))
        credit = {"obligations": ["client-route-high-water"], "refusals": [], "receipt_sha256": "3" * 64,
                  "judge_sha256": "4" * 64}
        with mock.patch.object(self.judges.acc, "lane", return_value=dict(credit)) as runner:
            result = self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        self.assertEqual(runner.call_args.args, ("workspace", None, str(self.root / "lane"), REV))
        self.assertEqual(result, {**credit, "revision": REV})
        grade = rd.source_grade(item(RECORD, "route-monotonic"), RECORD, LIVE,
                                {"lanes": {("workspace", None): result}}, REV)
        self.assertEqual(grade["grade"], "VERIFIED")

    def test_a_lane_tree_with_a_link_or_a_receipt_naming_no_revision_is_refused(self):
        (self.root / "lane").mkdir()
        (self.root / "outside.json").write_text(json.dumps({"revision": "d" * 40}))
        (self.root / "lane" / "receipt.json").symlink_to(self.root / "outside.json")
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        self.assertIn("a symbolic link or special file", str(caught.exception))
        self.assertEqual(self.judges.seen, {})
        (self.root / "lane" / "receipt.json").unlink()
        for receipt in ([], {"revision": None}):
            (self.root / "lane" / "receipt.json").write_text(json.dumps(receipt))
            with self.assertRaises(rd.Refusal):
                self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        (self.root / "lane" / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        (self.root / "elsewhere").mkdir()
        for name, plant in (("linked", lambda path: path.symlink_to(self.root / "elsewhere")), ("pipe", os.mkfifo)):
            plant(self.root / "lane" / name)
            with self.assertRaises(rd.Refusal) as caught:
                self.judges.lane("workspace", None, str(self.root / "lane"), REV)
            self.assertIn(f"holds {name!r}, a symbolic link or special file", str(caught.exception))
            (self.root / "lane" / name).unlink()
        self.assertEqual(self.judges.lane("workspace", None, str(self.root / "lane"), REV)["revision"], "d" * 40)
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.lane("workspace", None, str(self.root / "outside.json"), REV)
        self.assertIn("is no directory", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.lane("workspace", None, "lane\x00evidence", REV)
        self.assertIn("does not resolve", str(caught.exception))

    def test_a_lane_path_that_loops_or_a_tree_that_cannot_be_listed_is_refused(self):
        (self.root / "loop").symlink_to(self.root / "loop")
        with self.assertRaises(rd.Refusal):
            self.judges.lane("workspace", None, str(self.root / "loop"), REV)
        tree = self.root / "lane"
        (tree / "sealed").mkdir(parents=True)
        (tree / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        if os.geteuid() == 0:
            self.skipTest("root lists a directory of mode 000")
        (tree / "sealed").chmod(0)
        try:
            with self.assertRaises(rd.Refusal) as caught:
                self.judges.lane("workspace", None, str(tree), REV)
        finally:
            (tree / "sealed").chmod(0o700)
        self.assertIn("cannot be listed", str(caught.exception))
        self.assertEqual(self.judges.seen, {})

    def test_a_lane_path_of_the_acceptance_inputs_that_loops_is_refused_evidence_and_the_receipt_is_built(self):
        loop = self.root / "loop"
        loop.symlink_to(loop)
        try:
            loop.resolve()
        except RuntimeError:
            looping = [{"job": "workspace", "module": None, "evidence": str(loop)}]
        else:
            looping = None
        for lanes in (5, looping):
            if lanes is None:
                self.skipTest("this Python resolves a symbolic link loop to itself, which the lane runner judges")
            acceptance = self.write("acc.json", {"revision": REV, "lanes": lanes})
            receipt = rd.judge(RECORD, {"revision": REV, "acceptance": acceptance}, LIVE, self.judges, "a" * 64,
                               "b" * 64)
            refused = receipt["evidence"]["acceptance"]
            self.assertTrue(refused["refused"].startswith("refused: Refusal: "), refused)
            self.assertEqual(refused["read"], {acceptance: sha(Path(acceptance).read_bytes())})
            self.assertEqual(receipt["items"]["host-loss-safety"]["grade"], "UNVERIFIED")
            self.assertEqual(receipt["recommended_verdict"], "NOT READY")

    def test_the_episode_is_judged_under_the_pinned_manifest_bytes_the_hardware_lane_checks(self):
        real = gate.lane_module()

        class Lane:
            Stop, ENVELOPE = real.Stop, real.ENVELOPE

            def __init__(self, refuse=None):
                self.refuse, self.checked = refuse, 0

            def read_judged_manifest(self, path):
                raise AssertionError("the manifest was read again")

            def check_manifest(self, document):
                self.checked += 1
                if self.refuse == "manifest":
                    raise real.Stop(real.REJECTED, "malformed hardware manifest: x")
                return real.check_manifest(document)

            def registry_rows(self, profiles):
                if self.refuse == "registry":
                    raise real.Stop(real.REJECTED, "the registry differs")
                return real.registry_rows(profiles)

            def judge_profile(self, *args):
                return real.judge_profile(*args)

        episode = self.write("e.json", {"envelope": EPISODE_ENVELOPE, "fis": {
            "profile": "fis-pause", "episode": "ep-1", "status": "COMPLETED", "verdict": "HELD"}})
        lane = self.write("l.json", {"envelope": LANE_ENVELOPE, "hardware": {
            "episode": "ep-1", "revision": REV, "profile": "fis-read", "role": "owner"}})
        for refuse in ("manifest", "registry"):
            judges = rd.Judges(LIVE, Lane(refuse))
            for _ in range(2):
                with self.assertRaises(rd.Refusal) as caught:
                    judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV)
                self.assertIn("the hardware lane refuses its manifest", str(caught.exception))
                self.assertEqual(set(judges.seen), {episode, lane})
        stub = Lane()
        judges = rd.Judges(LIVE, stub)
        for _ in range(2):
            judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV)
        self.assertEqual(stub.checked, 1)

    def test_a_run_record_with_a_repeated_key_or_a_field_off_its_type_is_refused(self):
        path = self.root / "dup.json"
        path.write_bytes(b'{"id": "GD-9", "verdict": "DISPROVEN", "verdict": "HELD"}')
        with self.assertRaises(rd.FAULTS) as caught:
            self.judges.gameday(str(path))
        self.assertIn("repeats an object key", str(caught.exception))
        for field in ("id", "mode", "revision", "run_status", "verdict", "package_sha256", "catalog_sha256",
                      "executor", "author"):
            with self.assertRaises(rd.Refusal, msg=field) as caught:
                self.judges.gameday(self.write("typed.json", {"id": "GD-9", field: ["HELD"]}))
            self.assertIn(f"the game-day run record's ['{field}'] are not text", str(caught.exception))

    def test_the_real_acceptance_and_hit_gate_judges_grade_a_bare_input(self):
        path = self.write("acc.json", {"revision": REV})
        accepted = self.judges.acceptance(path)
        self.assertEqual((accepted["revision"], accepted["identity"]["accepted"]), (REV, False))
        self.assertEqual(accepted["identity"], {"inputs_sha256": sha(Path(path).read_bytes()), "accepted": False,
                                                "receipt_sha256": mf.canonical(accepted["receipt"])})
        cell = rd.acceptance_cell(accepted, "host-loss", "safety", "simulation", REV)
        self.assertEqual(cell["grade"], "MISSING")
        path = self.write("hit.json", {"campaign": "hit-gate-x", "main": "a" * 40, "candidate": REV, "runs": []})
        campaign = self.judges.hit_gate(path)
        self.assertEqual(campaign["identity"], {"campaign_sha256": sha(Path(path).read_bytes()),
                                                "receipt_sha256": mf.canonical(campaign["receipt"])})
        self.assertEqual(campaign["receipt"]["verdict"], "handoff")
        self.assertEqual(rd.hit_grade(campaign, REV, "publish")["grade"], "UNVERIFIED")
        self.assertIn("handoff", campaign["receipt"])

    def test_an_output_naming_a_file_or_a_lane_tree_a_judge_read_is_refused(self):
        record = self.write("gd.json", {"id": "GD-9"})
        for name in ("lane", "nested"):
            (self.root / name).mkdir()
            (self.root / name / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        acceptance = self.write("acc.json", {"revision": REV, "lanes": [
            5, {"job": "workspace", "module": None}, {"job": "workspace", "module": None, "evidence": None},
            {"job": "workspace", "module": None, "evidence": str(self.root / "nested")}]})
        free = str(self.root / "receipt.json")
        rd.guard_output(free, self.judges)
        self.judges.gameday(record)
        self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        with mock.patch.object(rd.acc, "judge", return_value={"revision": REV, "accepted": False}):
            self.judges.acceptance(acceptance)
        rd.guard_output(free, self.judges)
        for output in (record, acceptance, str(self.root / "lane" / "out.json"),
                       str(self.root / "lane" / "deep" / "out.json"), str(self.root / "nested" / "out.json"),
                       str(self.root / "lane" / "receipt.json")):
            with self.assertRaises(rd.Refusal, msg=output) as caught:
                rd.guard_output(output, self.judges)
            self.assertIn("names evidence this run read", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            rd.guard_output("receipt\x00.json", self.judges)
        self.assertIn("does not resolve", str(caught.exception))
        # A file no adapter recorded, as one a campaign names in turn is, a directory and a dangling link each
        # exist at their path, so none can be the output; the path beside them holds no entry and is admitted.
        samples, dangling = self.root / "samples.jsonl", self.root / "dangling.json"
        samples.write_text("{}\n")
        dangling.symlink_to(self.root / "absent.json")
        (self.root / "evidence").mkdir()
        for output in (samples, dangling, self.root / "evidence"):
            with self.assertRaises(rd.Refusal, msg=output) as caught:
                rd.guard_output(str(output), self.judges)
            self.assertIn("names an existing entry", str(caught.exception))
        self.assertEqual(samples.read_text(), "{}\n")
        rd.guard_output(free, self.judges)

    def test_an_output_naming_a_committed_input_or_a_file_the_acceptance_inputs_name_is_refused(self):
        named = {key: str(self.root / f"{key}.json") for key in ("package", "comparison", "sizing")}
        acceptance = self.write("acc.json", {"revision": REV, "packages": {"host-loss": named["package"]},
                                             "comparisons": {"host-loss": named["comparison"]},
                                             "sizing": named["sizing"]})
        # Pin INPUT_KEYS so each new key prompts a check for evidence paths that `guard_output` must protect.
        self.assertEqual(rd.acc.INPUT_KEYS, {"revision", "lanes", "packages", "comparisons", "sizing"})
        with mock.patch.object(rd.acc, "judge", return_value={"revision": REV, "accepted": False}):
            self.judges.acceptance(acceptance)
        committed = [*(ROOT / path for path, _ in rd.PINS.values()), ROOT / "scripts/readiness.py",
                     *(ROOT / "scripts" / name for name in rd.OWNING)]
        for output in (*named.values(), *map(str, committed)):
            with self.assertRaises(rd.Refusal, msg=output) as caught:
                rd.guard_output(output, self.judges)
            self.assertIn("names evidence this run read", str(caught.exception))
        rd.guard_output(str(self.root / "receipt.json"), self.judges)

    def test_acceptance_inputs_naming_files_off_their_type_reach_the_acceptance_judge(self):
        for named in ({"packages": 5, "comparisons": ["c.json"], "sizing": 5},
                      {"packages": {"host-loss": 5}, "comparisons": {"host-loss": None}, "sizing": None}):
            acceptance = self.write("acc.json", {"revision": REV, **named})
            with mock.patch.object(rd.acc, "judge", return_value={"revision": REV, "accepted": False}) as judge:
                self.judges.acceptance(acceptance)
            self.assertEqual(judge.call_args.args[1], {"revision": REV, **named})
            self.assertEqual(self.judges.opened, {Path(acceptance).resolve()})
        for named in ({"sizing": "sizing\x00.json"}, {"packages": {"host-loss": "package\x00.json"}}):
            with mock.patch.object(rd.acc, "judge", side_effect=AssertionError("acceptance judge ran")), \
                    self.assertRaises(rd.Refusal) as caught:
                self.judges.acceptance(self.write("acc.json", {"revision": REV, **named}))
            self.assertIn("does not resolve", str(caught.exception))
