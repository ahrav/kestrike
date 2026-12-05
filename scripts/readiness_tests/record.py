"""The record under readiness.py check, its context, its item table, the command line and readiness.py pin.

The class cases cover evidence-kind separation, one home per receipt, the delegated rows and the
failure-class map over the live acceptance record's classes, sources, catalog records, packages and unrun
kinds. The context cases cover the evidence a context carries of the bytes it pins. The item cases cover
the item table, floors, waves and authority. The command cases run the script's `main` and, once, the
script as a process. The pin cases run readiness.py pin over copies of the committed record, against the
committed pinned files and against copies of them under a temp root, and once as a process whose search
path holds no program."""

from readiness_tests.support import *


class Check(RecordCase):
    def admitted(self, name, ctx):
        report = rd.check(lift(name), ctx)
        self.assertNotIn(name, report["gates"], name)
        self.assertNotIn(name, report["open"], name)
        self.assertEqual(report["verdict"], "NOT READY")

    def test_the_base_record_lists_every_gate_open_and_reads_not_ready(self):
        report = rd.check(BASE, CTX)
        self.assertEqual(report["gates"], list(GATES))
        self.assertEqual(report["verdict"], "NOT READY")
        reasons = {"end-contract": ["1 cases of obligation preserve-p4-retention-proposed stay blocked in "
                                    "verification/quint/expected.json"],
                   "store-qualification": [f"acceptance.py check lists the store gate {STORE!r}"],
                   "real-path": [*(f"{HIT}{item}" for item in HIT_OPEN), PLATFORM],
                   "suffix-damage": [f"preservation {OBLIGATION} is unqualified"],
                   "platform-row": [PLATFORM],
                   "acceptance": ["acceptance.py check lists 2 open gates, so no receipt is accepted"],
                   "trace-replay": ["the acceptance record lists trace-replay as an unrun domain"],
                   "monitors": [f"pin alarms_sha256 is null, so the record pins no {ALARMS}",
                                "the alarm catalog is absent, so the alarm cross-check is skipped"],
                   "runbooks": ["the runbook index holds no entry",
                                "the alarm catalog is absent, so no runbook slug is checked", STANDING],
                   "hardware-multi-shard": [PLATFORM, "#255 defers the multi-shard hardware cells"],
                   "fis-multi-attach": [PLATFORM, "#255 defers the two-role fault-injection episode"],
                   "authority": ["authority role launch is null", "authority role risk is null",
                                 *(f"item {name} reads not applicable with no approver: " for name in WAIVED)],
                   "evidence-age": [f"POLICY UNDEFINED: item {i['id']} has a null max_age_days"
                                    for i in RECORD["items"]]}
        self.assertEqual(list(report["open"]), CONTRADICTED)
        for name, prefixes in reasons.items():
            self.assertEqual(len(report["open"][name]), len(prefixes), (name, report["open"][name]))
            for index, prefix in enumerate(prefixes):
                why = report["open"][name][index]
                self.assertTrue(why.startswith(prefix), (name, why))
        self.assertTrue(report["open"]["gamedays"][0].startswith("GD-1 is blocked: a staging environment"))
        self.assertEqual(report["open"]["budgets"][0], "budget planned-handoff-dark-time is null")
        self.assertEqual(report["alarm_cross_check"], "skipped: the alarm catalog is absent")
        self.assertEqual({fc: sorted(rows) for fc, rows in report["failure_classes"].items()},
                         {fc: sorted(rows) for fc, rows in FAILURE_CLASS_MAP.items()})
        self.assertEqual(report["unmapped"], {})
        classes = report["classes"]
        self.assertEqual({name: row["requirement"] for name, row in classes.items() if row["failure_class"] is None},
                         REQUIREMENT_ROWS)
        own = {"failure_class": "FC2", "requirement": None, "delegated": None, "excluded": [],
               "open": [k for k in rd.KINDS if k != "staging"]}
        self.assertEqual(classes["host-loss-multi-shard"], own)
        self.assertEqual(classes["correlated-volume-loss"], {**own, "failure_class": "FC8", "excluded": ["staging"]})
        self.assertEqual(classes["isolated-volume-loss"], {**own, "failure_class": "FC8", "excluded": ["staging"]})
        self.assertEqual(classes["isolated-live-owner-fleet"]["open"], ["simulation", "rehearsal", "review"])
        self.assertEqual(classes["isolated-live-owner"]["open"], [])
        self.assertEqual(classes["power-loss"]["excluded"], list(rd.KINDS))
        self.assertEqual((classes["planned-handoff"]["failure_class"], classes["planned-handoff"]["requirement"]),
                         (None, "R5"))
        self.assertEqual(classes["store-restore-reopen"]["requirement"], "#120 R12")
        self.assertEqual(classes["controller-reset"], {"failure_class": "FC1", "requirement": None,
                                                       "delegated": "acceptance", "open": [],
                                                       "excluded": ["staging", "rehearsal", "review"],
                                                       "unrun": ["model", "store"]})
        self.assertEqual(classes["host-loss"]["unrun"], ["store"])

    def test_the_live_repository_checks_and_reads_not_ready(self):
        self.assertEqual(list(RECORD["gates"]), list(GATES))
        self.assertLessEqual({ROW, X86}, set(LIVE["document"]["platforms"]))
        report = rd.check(RECORD, LIVE)
        self.assertEqual(report["gates"], [name for name in GATES if not RECORD["gates"][name]["lifted"]])
        self.assertEqual(report["verdict"], "NOT READY")
        self.assertTrue(RECORD["pins"]["gamedays_sha256"] and RECORD["pins"]["runbooks_sha256"])
        quint = rd.parse(gate.read_file(ROOT / "verification/quint/expected.json", "Quint manifest"), "Quint manifest")
        catalog = rd.parse(gate.read_file(ROOT / "verification/obligations.json", "catalog"), "catalog")
        row = next(r for r in catalog["records"] if r["id"] == "preserve-p4-retention-proposed")
        cases = [*row["tests"], *(control["test"] for control in row["controls"])]
        self.assertGreater(len(cases), len(row["tests"]))
        self.assertEqual(LIVE["end_cases"], cases)
        self.assertEqual("end-contract" in report["open"], any(case in quint.get("blocked", {}) for case in cases))
        document = LIVE["document"]
        q = document["qualification"]
        real_path = report["open"]["real-path"]
        for row, disposition in document["profiles"][q["profile"]]["platforms"].items():
            self.assertEqual(f"{HIT}platform row {row} is unsupported" in real_path,
                             disposition == "runs" and not document["platforms"][row]["supported"], row)
        self.assertEqual(any(why.startswith(f"{HIT}preservation {OBLIGATION} is unqualified") for why in real_path),
                         not q["preservation"]["qualified"])
        self.assertTrue(any(why.startswith(f"{HIT}recovery is blocked: ") for why in real_path), real_path)

    def test_a_gate_dropped_added_or_reshaped_is_refused(self):
        self.refused(edited(lambda r: r["gates"].pop("runbooks")), "gates are not")
        self.refused(edited(lambda r: r["gates"].update(extra={"owner": "x", "lifts_when": "y", "lifted": False})),
                     "gates are not")
        self.refused(edited(lambda r: r["gates"].update(runbooks=r["gates"].pop("runbooks"))), "in order")
        for edit in (lambda g: g.pop("owner"), lambda g: g.update(lifted="no"), lambda g: g.update(owner=""),
                     lambda g: g.update(lifts_when=""), lambda g: g.update(owner="   "),
                     lambda g: g.update(lifts_when="\n"), lambda g: g.update(extra=1)):
            self.refused(edited(lambda r, edit=edit: edit(r["gates"]["runbooks"])), "gate runbooks is not")

    def test_a_lift_the_repository_evidence_contradicts_is_refused(self):
        for name in CONTRADICTED:
            self.refused(lift(name), f"gate {name} is lifted while")
        self.refused(lift("store-qualification"),
                     f"gate store-qualification is lifted while acceptance.py check lists the store gate {STORE!r}")
        self.refused(lift("acceptance"), "gate acceptance is lifted while acceptance.py check lists 1 open gates",
                     state(acceptance_gates=["another acceptance gate"]))

    def test_a_lift_is_admitted_once_the_evidence_that_contradicted_it_is_gone(self):
        supported = {ROW}
        cases = {"end-contract": state(end_blocked=False), "store-qualification": state(acceptance_gates=["a gate"]),
                 "acceptance": state(acceptance_gates=[]), "trace-replay": state(replayed=True),
                 "suffix-damage": state(preserved=True), "platform-row": state(supported=supported),
                 "real-path": state(**CLEAR)}
        for name, ctx in cases.items():
            self.admitted(name, ctx)

    def test_each_hardware_gate_keeps_its_own_contradiction_on_a_supported_row(self):
        ctx = state(**CLEAR)
        self.refused(lift("hardware-multi-shard"), "#255 defers the multi-shard hardware cells", ctx)
        self.refused(lift("fis-multi-attach"), "#255 defers the two-role fault-injection episode", ctx)
        self.refused(lift("real-path"), f"gate real-path is lifted while {PLATFORM}", state(hit_open=(), runs={ROW}))
        for item in HIT_OPEN:
            ctx = state(**{**CLEAR, "hit_open": (item,)})
            self.assertEqual(rd.check(BASE, ctx)["open"]["real-path"], [f"{HIT}{item}"], item)
            self.refused(lift("real-path"), f"gate real-path is lifted while {HIT}{item}", ctx)
        pending = state(**{**CLEAR, "runs": ()})
        self.assertEqual(rd.check(BASE, pending)["open"]["real-path"],
                         ["profile hit-gate reads runs on no supported aarch64-r8gb-* row"])
        self.refused(lift("real-path"), "gate real-path is lifted while profile hit-gate reads runs on no", pending)
        undeclared = state(**{**CLEAR, "hit_open": ("the recovery manifest declares no n_max",)})
        why = f"{HIT}the recovery manifest declares no n_max"
        self.assertEqual(rd.check(BASE, undeclared)["open"]["real-path"], [why])
        self.refused(lift("real-path"), f"gate real-path is lifted while {why}", undeclared)
        self.assertLessEqual({ROW, ROW_8X}, set(LIVE["document"]["platforms"]))
        self.admitted("real-path", state(hit_open=(), runs={ROW}, supported={ROW, ROW_8X}))

    def test_a_row_counts_only_with_its_prefix_its_machine_and_supported(self):
        for ctx in (state(supported={X86}), state(supported={ROW}, machines={ROW: "x86_64"}),
                    state(supported={X86}, machines={X86: "aarch64"})):
            report = rd.check(BASE, ctx)
            for name in HARDWARE:
                self.assertIn(PLATFORM, report["open"][name], name)
                self.refused(lift(name), f"gate {name} is lifted while", ctx)

    def test_a_lift_the_repository_holds_no_evidence_for_leaves_the_gate_off_the_open_list(self):
        for name in UNJUDGED:
            self.admitted(name, CTX)

    def test_a_pin_other_than_the_committed_bytes_is_refused(self):
        for key, path in (("acceptance_sha256", "verification/measurement/acceptance.json"),
                          ("hardware_profiles_sha256", "scripts/hardware-profiles.json"),
                          ("fis_profiles_sha256", "scripts/fis-profiles.json")):
            def off(r, key=key):
                value = r["pins"][key]
                r["pins"][key] = value[:-1] + ("0" if value[-1] != "0" else "1")
            self.refused(edited(off), f"pin {key} is not the SHA-256 of {path}")
            self.refused(edited(lambda r, key=key: r["pins"].update({key: None})), f"pin {key} is null")
        self.refused(edited(lambda r: r["pins"].pop("alarms_sha256")), "pins are not")
        self.refused(edited(lambda r: r["pins"].update(extra_sha256=None)), "pins are not")

    def test_a_null_pin_is_an_open_item_and_never_a_match(self):
        catalog = b'{"rows": []}'
        present = state(files={"alarms_sha256": catalog})
        self.assertEqual(rd.check(BASE, present)["open"]["monitors"][0],
                         f"pin alarms_sha256 is null, so the record pins no {ALARMS} although the file exists")
        record = edited(lambda r: r["pins"].update(alarms_sha256=hashlib.sha256(catalog).hexdigest()))
        self.assertEqual(rd.check(record, present)["open"]["monitors"], ["the alarm catalog holds no row",
                                                                          rd.STANDING["monitors"]])
        lifted = copy.deepcopy(record)
        lifted["gates"]["monitors"]["lifted"] = True
        self.refused(lifted, "gate monitors is lifted while the alarm catalog holds no row", present)
        one = alarm_catalog(("a1", "ticket", SLUG))
        lifted["pins"]["alarms_sha256"] = hashlib.sha256(one).hexdigest()
        report = rd.check(lifted, state(files={"alarms_sha256": one}))
        self.assertNotIn("monitors", report["gates"])
        self.assertNotIn("monitors", report["open"])
        for basis in (None, {}):
            row = json.dumps({"rows": [{"id": "a1", "severity": "ticket", "runbook": SLUG,
                                        "basis": basis}]}).encode()
            lifted["pins"]["alarms_sha256"] = hashlib.sha256(row).hexdigest()
            self.refused(lifted, "gate monitors is lifted while alarm rows ['a1'] state no basis",
                         state(files={"alarms_sha256": row}))
        self.refused(record, f"pin alarms_sha256 names {ALARMS}, which is absent")
        self.refused(record, f"pin alarms_sha256 is not the SHA-256 of {ALARMS}", state(files={"alarms_sha256": b"[]"}))

    def test_a_lane_source_beside_the_delegated_acceptance_citation_has_two_homes(self):
        record = edited(cite("host-loss", "simulation", f"cycles:{CYCLES}"))
        self.refused(record, f"class host-loss cites cycles:{CYCLES}, whose receipt has two homes: the acceptance "
                     "record cites cycles")
        record = edited(source("fleet", "simulation"),
                        cite("host-loss-multi-shard", "simulation", "fleet:run-1", f"fleet:{CYCLES}"))
        self.refused(record, f"class host-loss-multi-shard cites fleet:{CYCLES}, whose receipt has two homes: the "
                     f"acceptance record cites {CYCLES}")
        self.refused(edited(source("cycles", "simulation")),
                     "are named like the acceptance record or one of its sources")
        self.refused(edited(source("acceptance", "model")), "are named like the acceptance record")

    def test_a_citation_under_another_kind_than_its_source_is_refused(self):
        record = edited(source("tabletop", "rehearsal"), cite("unknown-write", "staging", "tabletop:run-11"))
        self.refused(record, "class unknown-write cites rehearsal source tabletop under staging")
        record = edited(source("drill", "staging"), cite("host-loss-multi-shard", "hardware", "drill:run-2"))
        self.refused(record, "class host-loss-multi-shard cites staging source drill under hardware")
        record = edited(source("drill", "staging"), cite("successor-death", "staging", "drill:run-10"))
        row = rd.check(record, CTX)["classes"]["successor-death"]
        self.assertEqual((row["excluded"], row["open"]), ([], [k for k in rd.KINDS if k != "staging"]))
        record = edited(source("tabletop", "rehearsal"),
                        cite("az-loss-return", "rehearsal", "tabletop:run-5"),
                        cite("host-loss-multi-shard", "staging", "tabletop:run-11"))
        self.refused(record, "class host-loss-multi-shard cites rehearsal source tabletop under staging")

    def test_a_row_may_cite_every_kind(self):
        others = [k for k in rd.KINDS if k != "staging"]
        record = edited(*(source(f"{k}-drill", k) for k in others),
                        *(cite("census-full", k, f"{k}-drill:run-9") for k in others))
        row = rd.check(record, CTX)["classes"]["census-full"]
        self.assertEqual((row["open"], row["excluded"]), ([], []))

    def test_a_citation_list_is_distinct_and_non_empty_under_a_known_kind(self):
        self.refused(edited(lambda r: r["classes"]["census-full"]["evidence"].update(staging=[])),
                     "class census-full evidence is no distinct non-empty")
        twice = cite("census-full", "staging", "drill:run-9", "drill:run-9")
        self.refused(edited(source("drill", "staging"), twice), "class census-full evidence is no distinct non-empty")
        self.refused(edited(source("drill", "staging"), cite("census-full", "canary", "drill:run-9")),
                     "class census-full evidence is no distinct non-empty")

    def test_a_package_the_acceptance_record_judges_has_one_home(self):
        record = edited(source("recovery", "hardware"), cite("deploy-restart", "hardware", "recovery:run-1",
                                                             "recovery:CR-1"))
        self.refused(record, "class deploy-restart cites recovery:CR-1, whose receipt has two homes: the acceptance "
                     "record cites CR-1")
        for padded in ("recovery:CR-1 ", "recovery: CR-1", "recovery:CR-1\t"):
            record = edited(source("recovery", "hardware"), cite("deploy-restart", "hardware", padded))
            self.refused(record, f"class deploy-restart cites {padded!r}, which holds whitespace")
        record = edited(source("drill", "staging"), cite("census-full", "staging", "drill:run-9", "drill:run-9 "))
        self.refused(record, "class census-full cites 'drill:run-9 ', which holds whitespace")

    def test_a_row_of_its_own_that_names_a_failure_class_keeps_a_kind(self):
        def exclude_all(r):
            r["classes"]["deploy-restart"]["evidence"] = {}
            r["classes"]["deploy-restart"]["excluded"] = {k: {"reason": "not measured yet", "owner": "#255"}
                                                          for k in rd.KINDS}
        self.refused(edited(exclude_all), "class deploy-restart names FC1 and excludes every kind")

    def test_sources_are_cited_known_and_of_a_kind(self):
        self.refused(edited(source("drill", "staging")), "sources ['drill'] are cited by no class")
        self.refused(edited(source("drill", "canary"), cite("census-full", "staging", "drill:run-9")),
                     "source drill is not {kind, owner, evidence} with a kind of")
        self.refused(edited(cite("census-full", "staging", "drill:run-9")),
                     "class census-full cites drill:run-9, whose source drill is not in the source table")
        self.refused(edited(cite("census-full", "staging", "drill")), "which names no source and item")
        self.refused(edited(source("drill", "staging"), lambda r: r["sources"]["drill"].pop("owner"),
                            cite("census-full", "staging", "drill:run-9")),
                     "source drill is not {kind, owner, evidence}")
        for delegate in ("", " "):
            self.refused(edited(lambda r, d=delegate: r["classes"]["census-full"].update(delegated=d)),
                         "class census-full delegate is neither null nor a text")
        for field in ("owner", "evidence"):
            def blank(r, field=field):
                r["sources"]["drill"][field] = " "
            self.refused(edited(source("drill", "staging"), blank, cite("census-full", "staging", "drill:run-9")),
                         "source drill is not")
        self.refused(edited(source("drill", "staging"), lambda r: r["sources"]["drill"].update(extra=1),
                            cite("census-full", "staging", "drill:run-9")), "source drill is not")
        self.refused(edited(lambda r: r.update(sources=[])), "sources is no map of sources")
        self.refused(edited(cite("census-full", "staging", "drill: ")), "which names no source and item")

    def test_the_acceptance_record_is_cited_only_by_its_own_delegated_class(self):
        self.refused(edited(cite("census-full", "simulation", "acceptance:host-loss")),
                     "only a row delegated to the acceptance record cites it")
        self.refused(edited(lambda r: r["classes"]["host-loss"]["evidence"].update(model=["acceptance:process-kill"])),
                     "class host-loss is delegated to the acceptance record and cites anything but")
        self.refused(edited(lambda r: r["classes"]["host-loss"]["evidence"].pop("store")),
                     "cites anything but acceptance:host-loss under each of")
        self.refused(edited(cite("host-loss", "staging", "acceptance:host-loss")), "cites anything but "
                     "acceptance:host-loss under each of")
        self.refused(edited(lambda r: r["classes"]["host-loss"].update(delegated=None)),
                     "only a row delegated to the acceptance record cites it")

        def undelegate(r):
            r["classes"]["process-kill"].update(delegated=None, evidence={})
        self.refused(edited(undelegate), "the rows delegated to the acceptance record are not its classes")

        def rename(r):
            r["classes"]["host-loss-v2"] = r["classes"].pop("host-loss")
            r["classes"]["host-loss-v2"]["evidence"] = {k: ["acceptance:host-loss-v2"] for k in mf.EVIDENCE}
        self.refused(edited(rename), "class host-loss-v2 is delegated to the acceptance record, which holds no such "
                     "class")

    def test_a_delegated_row_names_the_failure_class_its_acceptance_class_evidences(self):
        def swap(r):
            r["classes"]["host-loss"]["failure_class"] = "FC8"
            r["classes"]["actual-volume-loss"]["failure_class"] = "FC2"
        self.refused(edited(swap), "class host-loss is delegated to the acceptance record, whose host-loss class "
                     "evidences FC2, and names FC8")
        self.refused(edited(lambda r: r["classes"]["process-kill"].update(failure_class="FC2")),
                     "whose process-kill class evidences FC1, and names FC2")
        self.refused(edited(lambda r: r["classes"]["process-kill"].update(failure_class=None, requirement="R2")),
                     "whose process-kill class evidences FC1, and names None")

    def test_the_failure_class_bindings_name_exactly_the_acceptance_classes(self):
        added = copy.deepcopy(CTX)
        added["acceptance"]["classes"]["torn-write"] = copy.deepcopy(added["acceptance"]["classes"]["process-kill"])

        def add(r):
            r["classes"]["torn-write"] = copy.deepcopy(r["classes"]["process-kill"])
            r["classes"]["torn-write"].update(failure_class=None, requirement="R7",
                                              evidence={k: ["acceptance:torn-write"] for k in mf.EVIDENCE})
        self.refused(edited(add), "readiness.py binds failure classes to the acceptance classes", added)
        removed = copy.deepcopy(CTX)
        removed["acceptance"]["classes"].pop("process-kill")
        self.refused(edited(lambda r: r["classes"].pop("process-kill")),
                     "readiness.py binds failure classes to the acceptance classes", removed)

    def test_a_row_delegated_to_named_owners_cites_nothing_and_excludes_every_kind(self):
        self.refused(edited(lambda r: r["classes"]["isolated-live-owner"]["excluded"].pop("model")),
                     "class isolated-live-owner is delegated to #148 and #137 and cites evidence or leaves a kind "
                     "unexcluded")
        self.refused(edited(source("drill", "staging"), cite("isolated-live-owner", "staging", "drill:run-2")),
                     "class isolated-live-owner is delegated to #148 and #137 and cites evidence")

        def kept(r):
            r["classes"]["isolated-live-owner"]["evidence"]["staging"] = ["gameday:GD-2"]
        self.refused(edited(kept), "class isolated-live-owner both cites and excludes ['staging']")

    def test_a_failure_class_keeps_a_row_that_can_hold_its_evidence(self):
        every = {k: {"reason": "graded elsewhere", "owner": "#255"} for k in rd.KINDS}
        self.refused(edited(lambda r: r["classes"]["observed-deposition"].update(delegated="blotter pull request 1999", excluded=every)),
                     "failure classes ['FC3'] are named only by rows that exclude every kind")

        def two(r):
            r["classes"]["observed-deposition"].update(delegated="blotter pull request 1999", excluded=copy.deepcopy(every))
            r["classes"]["observed-deposition-fleet"] = copy.deepcopy(r["classes"]["observed-deposition"])
        self.refused(edited(two), "failure classes ['FC3'] are named only by rows that exclude every kind")
        report = rd.check(edited(lambda r: r["classes"]["power-loss"].update(excluded=every, evidence={}),
                                 lambda r: r.update(items=[i for i in r["items"] if i["class"] != "power-loss"])), CTX)
        self.assertEqual(report["classes"]["power-loss"]["open"], [])

    def test_a_kind_is_cited_or_excluded_never_both(self):
        self.refused(edited(source("drill", "staging"),
                            lambda r: r["classes"]["actual-volume-loss"]["evidence"].update(staging=["drill:run-8"])),
                     "class actual-volume-loss both cites and excludes ['staging']")
        self.refused(edited(lambda r: r["classes"]["power-loss"]["excluded"]["staging"].pop("owner")),
                     "class power-loss exclusions are not a {reason, owner} of text per kind")
        for field in ("reason", "owner"):
            blank = edited(lambda r, f=field: r["classes"]["host-loss"]["excluded"]["staging"].update({f: "\t "}))
            self.refused(blank, "class host-loss exclusions are not a {reason, owner} of text per kind")
        self.refused(edited(lambda r: r["classes"]["power-loss"]["excluded"]["staging"].update(extra="x")),
                     "class power-loss exclusions are not")

        def typo(r):
            r["classes"]["deploy-restart"]["excluded"] = {k: {"reason": "graded elsewhere", "owner": "#255"}
                                                          for k in (*rd.KINDS, "canary")}
        self.refused(edited(typo), "class deploy-restart exclusions are not")

    def test_every_failure_class_is_named_or_explained(self):
        self.refused(edited(drop_class("successor-death")),
                     "failure classes ['FC10'] are named by no class row and explained by no unmapped entry")
        record = edited(drop_class("successor-death"),
                        lambda r: r["unmapped"].update(FC10="a successor death is judged under owner-standby-loss"))
        report = rd.check(record, CTX)
        self.assertEqual((report["failure_classes"]["FC10"], report["unmapped"]),
                         ([], {"FC10": "a successor death is judged under owner-standby-loss"}))
        self.refused(edited(drop_class("successor-death"), drop_class("partition-loss"),
                            lambda r: r["unmapped"].update(FC10="judged under owner-standby-loss")),
                     "failure classes ['FC12'] are named by no class row and explained by no unmapped entry")
        self.refused(edited(lambda r: r["unmapped"].update(FC10="judged elsewhere")),
                     "failure classes ['FC10'] are named by a class row and listed unmapped")
        self.refused(edited(lambda r: r["classes"]["successor-death"].update(failure_class="FC13")),
                     "class successor-death holds neither a failure class")
        self.refused(edited(lambda r: r["classes"]["census-full"].update(requirement=None)),
                     "class census-full holds neither a failure class")
        self.refused(edited(lambda r: r["classes"]["successor-death"].update(requirement="R5")),
                     "class successor-death holds neither a failure class")
        self.refused(edited(lambda r: r["classes"]["census-full"].update(requirement="R13")),
                     "class census-full holds neither a failure class")
        for reason in ("", " ", "\t"):
            self.refused(edited(drop_class("successor-death"), lambda r, why=reason: r["unmapped"].update(FC10=why)),
                         "unmapped is no reason per failure class")
        self.refused(edited(lambda r: r["unmapped"].update(FC13="x")), "unmapped is no reason per failure class")

    def test_the_parent_is_the_contract_the_acceptance_record_pins_and_the_plan(self):
        self.refused(edited(lambda r: r["parent"]["specification"].update(body_sha256="0" * 64)),
                     "parent specification is not #120")
        self.refused(edited(lambda r: r["parent"].update(digest="another digest")), "parent specification is not")
        self.refused(edited(lambda r: r["parent"]["plan"].update(issue="#120")), "parent plan is not #255")
        self.refused(edited(lambda r: r["parent"]["plan"].update(body_sha256="0" * 63)), "parent plan is not #255")
        self.refused(edited(lambda r: r["parent"]["plan"].update(extra=1)), "parent plan keys are not")
        self.refused(edited(lambda r: r["parent"]["plan"].pop("issue")), "parent plan keys are not")
        self.refused(edited(lambda r: r["parent"].pop("plan")), "parent keys are not")
        self.refused(edited(lambda r: r["parent"].update(extra=1)), "parent keys are not")

    def test_the_record_shape_kinds_and_version_are_fixed(self):
        self.refused(edited(lambda r: r.update(extra=1)), "keys are not")
        self.refused(edited(lambda r: r.update(version=0)), "record kind and version")
        self.refused(edited(lambda r: r.update(version=True)), "record kind and version")
        self.refused(edited(lambda r: r.update(record="acceptance")), "record kind and version")
        self.refused(edited(lambda r: r.update(version=1 << 64)), "record kind and version")
        self.assertEqual(rd.check(edited(lambda r: r.update(version=(1 << 64) - 1)), CTX)["verdict"], "NOT READY")
        self.refused(edited(lambda r: r["kinds"].reverse()), "kinds are not")
        self.refused(edited(lambda r: r["classes"]["census-full"].pop("meaning")), "class census-full keys")
        for meaning in ("", "  "):
            self.refused(edited(lambda r, m=meaning: r["classes"]["census-full"].update(meaning=m)),
                         "class census-full meaning is no text")
        self.refused(edited(lambda r: r.update(classes={})), "classes is no non-empty map of class rows")
        self.refused(edited(lambda r: r.update(classes=["census-full"])), "classes is no non-empty map of class rows")
        self.refused(edited(lambda r: r.update(unmapped=[])), "unmapped is no reason per failure class")
        self.refused(edited(lambda r: r["classes"]["census-full"].update(extra=1)), "class census-full keys")

    def test_a_container_of_another_json_type_is_refused_by_its_own_rule(self):
        def names(path):
            """An edit that replaces the object at `path` with the list of its keys."""
            def edit(r):
                for part in path[:-1]:
                    r = r[part]
                r[path[-1]] = list(r[path[-1]])
            return edit
        for edit, message in (
                (names(("pins",)), "pins are not"), (names(("gates",)), "gates are not"),
                (names(("gates", "runbooks")), "gate runbooks is not"),
                (names(("classes", "census-full")), "class census-full keys are not"),
                (names(("classes", "census-full", "evidence")), "class census-full evidence is no distinct"),
                (lambda r: r["classes"]["census-full"].update(excluded=["model"]),
                 "class census-full exclusions are not"),
                (names(("classes", "power-loss", "excluded", "staging")), "class power-loss exclusions are not"),
                (lambda r: r["sources"].update(drill=["kind", "owner", "evidence"]), "source drill is not"),
                (lambda r: item(r, "support-model").update(applicability=["not_applicable", "approver"]),
                 "item support-model applicability"),
                (lambda r: item(r, "support-model").update(requirement=5), "item support-model names no requirement"),
                (lambda r: r.update(items=5), "items are no list"), (names(("items", 0)), "items are no list"),
                (names(("floors",)), "floors are not"), (names(("waves",)), "waves are not"),
                (names(("authority",)), "authority is not the roles"), (names(("parent",)), "parent keys are not"),
                (names(("parent", "plan")), "parent plan keys are not")):
            self.refused(edited(edit), message)
        self.refused(list(BASE), "keys are not")

    def test_a_rule_names_what_it_refuses_before_a_later_rule_can(self):
        self.refused(edited(cite("census-full", "staging", ":run-9")), "which names no source and item")
        self.refused(edited(cite("census-full", "simulation", "cycles:run-9")),
                     "class census-full cites cycles:run-9, whose receipt has two homes: the acceptance record cites "
                     "cycles")
        self.refused(edited(lambda r: r.update(items=[])), "items are no list")
        self.refused(edited(lambda r: r.update(unmapped=dict.fromkeys(rd.FAILURE_CLASSES, "judged elsewhere"))),
                     "are named by a class row and listed unmapped")

        def swap(r):
            item(r, "end-contract")["source"], item(r, "suffix-damage")["source"] = (
                "gate:suffix-damage", "gate:end-contract")
        self.assertEqual(rd.ACTIVATION["end-contract"], rd.ACTIVATION["suffix-damage"])
        self.refused(edited(swap), "a gate source belongs to the activation floor item named for that gate")

    def test_class_and_source_names_are_lowercase_words_joined_by_hyphens(self):
        for key in ("", " successor-death", "successor-death ", "Successor-death", "successor_death",
                    "successor--death", "-successor-death", "successor-death-"):
            record = edited(lambda r, k=key: r["classes"].update({k: r["classes"].pop("successor-death")}))
            self.refused(record, f"names [{key!r}] are not lowercase words joined by hyphens")
        self.refused(edited(source("Game Day", "staging"), cite("census-full", "staging", "Game Day:run-9")),
                     "names ['Game Day'] are not lowercase words joined by hyphens")
        record = edited(source("Cycles", "simulation"), cite("host-loss-multi-shard", "simulation", "Cycles:run-1"))
        self.refused(record, "names ['Cycles'] are not lowercase words joined by hyphens")


class Context(unittest.TestCase):
    """The context judges the acceptance record, the hardware manifest and the Quint manifest from the bytes their
    digests name, and reads the always-pinned files before the acceptance context."""

    def judged(self, **changes):
        quint = (ROOT / "verification/quint/expected.json").read_bytes()
        return {"manifest_sha256": hashlib.sha256(LIVE["files"]["hardware_profiles_sha256"]).hexdigest(),
                "quint_sha256": hashlib.sha256(quint).hexdigest(), "document": {"judged": True},
                "catalog": {rd.END: {"tests": ["case-a", "case-b"],
                                     "controls": [{"test": "control-a"}, {"test": "control-b"}]}}, **changes}

    def context(self, files, judged, checked=(["gate-a", "gate-b"], ["unrun-a"])):
        with mock.patch.object(rd, "pinned_files", return_value=files), \
                mock.patch.object(rd.acc, "context", return_value=(judged, None)), \
                mock.patch.object(rd.acc, "check", return_value=checked) as check, \
                mock.patch.object(rd.gate, "check", return_value=["item-a", "item-b"]) as hit:
            return rd.context(None), check, hit

    def reading(self, quint):
        """Patch the Quint manifest's bytes to `quint`; every other file reads from disk."""
        read = rd.gate.read_file
        return mock.patch.object(rd.gate, "read_file",
                                 lambda path, name: quint if path == rd.acc.QUINT else read(path, name))

    def test_the_context_carries_the_evidence_of_the_bytes_it_pins(self):
        acceptance = copy.deepcopy(LIVE["acceptance"])
        acceptance["unrun"].pop("trace-replay", None)
        acceptance["unrun"]["only-in-these-bytes"] = "a domain the committed record lacks"
        files = {**LIVE["files"], "acceptance_sha256": json.dumps(acceptance).encode()}
        ctx, check, hit = self.context(files, self.judged())
        quint = rd.parse(gate.read_file(ROOT / "verification/quint/expected.json", "Quint manifest"), "Quint manifest")
        self.assertEqual(check.call_args.args[0], acceptance)
        self.assertEqual(hit.call_args.args, ({"judged": True}, {rd.END}))
        self.assertEqual(ctx["hit_gate_open"], ["item-a", "item-b"])
        self.assertEqual(ctx["acceptance"], acceptance)
        self.assertEqual(ctx["acceptance_gates"], ["gate-a", "gate-b"])
        self.assertEqual(ctx["quint_blocked"], quint["blocked"])
        self.assertEqual(ctx["end_cases"], ["case-a", "case-b", "control-a", "control-b"])
        self.assertEqual(ctx["document"], {"judged": True})
        self.assertIs(ctx["files"], files)
        self.assertEqual(ctx["root"], ROOT)

    def test_a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift(self):
        quint = json.dumps({"blocked": {"control-b": "a provider premise no case establishes"}}).encode()
        with self.reading(quint):
            judged, *_ = self.context(dict(LIVE["files"]), self.judged(quint_sha256=hashlib.sha256(quint).hexdigest()))
        ctx = {**state(), "end_cases": judged["end_cases"], "quint_blocked": judged["quint_blocked"]}
        why = "1 cases of obligation preserve-p4-retention-proposed stay blocked in verification/quint/expected.json"
        self.assertEqual(rd.check(BASE, ctx)["open"]["end-contract"], [why])
        with self.assertRaises(rd.Refusal) as caught:
            rd.check(lift("end-contract"), ctx)
        self.assertIn(f"gate end-contract is lifted while {why}", str(caught.exception))

    def test_evidence_other_than_the_judged_bytes_is_refused(self):
        for changes, message in (({"manifest_sha256": "0" * 64}, "scripts/hardware-profiles.json changed"),
                                 ({"quint_sha256": "0" * 64}, "verification/quint/expected.json changed")):
            with self.assertRaises(rd.Refusal) as caught:
                self.context(dict(LIVE["files"]), self.judged(**changes))
            self.assertIn(message, str(caught.exception))
        def repeat(data, member):
            changed = data.decode().replace(member, f"{member} {member}", 1).encode()
            self.assertNotEqual(changed, data, member)
            return changed

        def refused(what, files, judged, quint=None):
            with self.reading(quint or (ROOT / "verification/quint/expected.json").read_bytes()), \
                    self.assertRaises(rd.FAULTS) as caught:
                self.context(files, judged)
            self.assertIn(f"{what} repeats an object key", str(caught.exception))

        acceptance = repeat(LIVE["files"]["acceptance_sha256"], '"record": "acceptance",')
        refused("acceptance record", {**LIVE["files"], "acceptance_sha256": acceptance}, self.judged())
        manifest = repeat(LIVE["files"]["hardware_profiles_sha256"], '"version": 1,')
        refused("hardware manifest", {**LIVE["files"], "hardware_profiles_sha256": manifest},
                self.judged(manifest_sha256=hashlib.sha256(manifest).hexdigest()))
        quint = (ROOT / "verification/quint/expected.json").read_bytes().replace(b"{", b'{"java": {},', 1)
        refused("Quint manifest", dict(LIVE["files"]), self.judged(quint_sha256=hashlib.sha256(quint).hexdigest()),
                quint)
        gamedays = repeat(LIVE["files"]["gamedays_sha256"], '"version": 1,')
        refused("game-day catalog", {**LIVE["files"], "gamedays_sha256": gamedays}, self.judged())

    def test_an_absent_always_pinned_file_is_refused_before_the_acceptance_context(self):
        absent = {**rd.PINS, "fis_profiles_sha256": ("scripts/absent-fis-profiles.json", None)}
        with mock.patch.object(rd, "PINS", absent), \
                mock.patch.object(rd.acc, "context", side_effect=AssertionError("acceptance context built")), \
                self.assertRaises(rd.Refusal) as caught:
            rd.context(None)
        self.assertIn("scripts/absent-fis-profiles.json", str(caught.exception))

    def test_a_fault_injection_table_without_a_profiles_map_is_refused_before_the_acceptance_context(self):
        for table, message in ((b'{"profiles": "fis-pause"}',
                                "scripts/fis-profiles.json holds no profiles map of profile objects"),
                               (b'{"profiles": ["fis-pause"]}', "holds no profiles map of profile objects"),
                               (b'{"profiles": {"fis-pause": 1}}', "holds no profiles map of profile objects"),
                               (b'{"profiles": {"fis-pause": {}, "fis-stop": 1}}',
                                "holds no profiles map of profile objects"),
                               (b'[]', "holds no profiles map of profile objects"),
                               (b'{"profiles": {}, "profiles": {}}', "fault-injection profiles repeats an object key")):
            files = {**LIVE["files"], "fis_profiles_sha256": table}
            with mock.patch.object(rd, "pinned_files", return_value=files), \
                    mock.patch.object(rd.acc, "context", side_effect=AssertionError("acceptance context built")), \
                    self.assertRaises(rd.Refusal) as caught:
                rd.context(None)
            self.assertIn(message, str(caught.exception))


class Items(RecordCase):
    def test_an_item_with_no_criterion_is_refused(self):
        for criterion in ("", "  "):
            self.refused(edited(lambda r, c=criterion: item(r, "support-model").update(criterion=c)),
                         "item support-model has no criterion")
        self.refused(edited(lambda r: item(r, "support-model").pop("criterion")), "items are no list")

    def test_a_null_max_age_prints_policy_undefined_under_evidence_age(self):
        def aged(r):
            for i in r["items"]:
                i["max_age_days"] = 30
        report = rd.check(edited(aged), CTX)
        self.assertNotIn("evidence-age", report["open"])
        report = rd.check(edited(aged, lambda r: item(r, "alarm-basis").update(max_age_days=None)), CTX)
        self.assertEqual(report["open"]["evidence-age"], ["POLICY UNDEFINED: item alarm-basis has a null max_age_days"])
        self.refused(edited(lambda r: r["gates"]["evidence-age"].update(lifted=True)), "gate evidence-age is lifted "
                     "while POLICY UNDEFINED")
        self.refused(edited(lambda r: item(r, "alarm-basis").update(max_age_days=0)), "item alarm-basis "
                     "max_age_days")

    def approve(self, r):
        for i in r["items"]:
            if i["applicability"] != "applicable":
                i["applicability"]["approver"] = "the owner"

    def test_every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open(self):
        self.assertEqual(RECORD["authority"], {"launch": None, "risk": None})
        report = rd.check(edited(self.approve, lambda r: r["authority"].update(launch="launch-authority")), CTX)
        self.assertEqual(report["open"]["authority"], ["authority role risk is null"])
        roles = edited(self.approve, lambda r: r["authority"].update(launch="launch-authority", risk="risk-authority"),
                       lambda r: r["gates"]["authority"].update(lifted=True))
        self.assertNotIn("authority", rd.check(roles, CTX)["gates"])
        self.refused(edited(lambda r: r["authority"].update(extra=None)), "authority is not the roles")
        self.refused(edited(lambda r: r["authority"].update(launch=" ")), "authority is not the roles")
        one = edited(self.approve, lambda r: r["authority"].update(launch="release-board", risk=" Release-Board"))
        self.assertEqual(rd.check(one, CTX)["open"]["authority"], [
            "authority roles launch and risk name one role, and the launch authority is never the only accepter of "
            "the residual risk"])

    def test_a_not_applicable_item_is_reported_and_stays_open_until_approved(self):
        report = rd.check(BASE, CTX)
        self.assertEqual(list(report["not_applicable"]), WAIVED)
        self.assertEqual(report["not_applicable"]["rollback-refusal-retention"]["approver"], None)
        for name in ("census-full-retention", "attach-slots-exhausted-retention"):
            self.assertNotIn(name, report["not_applicable"])
        def roles(r):
            r["authority"].update(launch="launch-authority", risk="risk-board")
        approved = rd.check(edited(self.approve, roles), CTX)
        self.assertNotIn("authority", approved["open"])
        self.assertEqual(approved["not_applicable"]["rollback-refusal-retention"]["approver"], "the owner")
        pending = edited(self.approve, roles,
                         lambda r: item(r, "rollback-refusal-retention")["applicability"].update(approver=None))
        self.assertEqual(rd.check(pending, CTX)["open"]["authority"], [
            "item rollback-refusal-retention reads not applicable with no approver: no shard recovers in this "
            "scenario, so it has no retained set to keep"])
        pending["gates"]["authority"]["lifted"] = True
        self.refused(pending, "gate authority is lifted while item rollback-refusal-retention reads not applicable")

    def test_an_item_source_names_evidence_of_the_item_kind(self):
        self.refused(edited(lambda r: item(r, "route-monotonic").update(kind="model")),
                     "item route-monotonic cites record client-route-high-water of job workspace, which is no model")
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source="record:no-such-record")),
                     "which the catalog lacks")
        cited = "takeover-history-preserves-the-retained-set"
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source=f"record:{cited}")),
                     f"item route-monotonic cites {cited}, whose receipt has two homes")
        self.refused(edited(lambda r: item(r, "hit-latency").update(kind="staging")), "a hit-gate or fault")
        self.refused(edited(lambda r: item(r, "fis-pause").update(source="fis:fis-unknown")),
                     "a hit-gate or fault")
        self.refused(edited(lambda r: item(r, "support-model").update(kind="staging")),
                     "item support-model cites a reviewer but is of kind staging")
        self.refused(edited(lambda r: item(r, "alarm-controls").update(kind="review", source="hit-gate")),
                     "is a review item whose source 'hit-gate' is a machine receipt")
        self.refused(edited(lambda r: item(r, "host-loss-containment").update(
            source="acceptance:process-kill/containment")),
                     "an acceptance item reads one acceptance kind cell of its own delegated class")
        self.refused(edited(lambda r: item(r, "host-loss-safety").update(source="acceptance:process-kill/safety")),
                     "item host-loss-safety is a safety floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/safety or is an open gap")
        self.refused(edited(lambda r: item(r, "host-loss-safety").update(source="record:client-route-high-water")),
                     "item host-loss-safety is a safety floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/safety or is an open gap, and cites record:client-route-high-water")
        self.assertIn("host-loss-safety", rd.check(edited(lambda r: item(r, "host-loss-safety").update(source=None)),
                                                    CTX)["gaps"])
        opened = edited(lambda r: r["classes"]["host-loss"]["excluded"].pop("rehearsal"),
                        lambda r: item(r, "host-loss-containment").update(kind="rehearsal"))
        self.refused(opened, "item host-loss-containment cites acceptance:host-loss/containment: an acceptance item "
                     "reads one acceptance kind cell of its own delegated class")
        self.refused(edited(lambda r: item(r, "census-full-safety").update(source="acceptance:census-full/safety")),
                     "item census-full-safety cites acceptance:census-full/safety: an acceptance item reads one "
                     "acceptance kind cell of its own delegated class")
        self.refused(edited(lambda r: item(r, "host-loss-containment").update(source="acceptance:x/containment")),
                     "an acceptance item reads one acceptance kind cell")
        self.refused(edited(lambda r: item(r, "host-loss-containment").update(source="acceptance:host-loss/health")),
                     "an acceptance item reads one acceptance kind cell")
        self.refused(edited(lambda r: item(r, "actual-volume-loss-safety").update(
            source="acceptance:actual-volume-loss/safety")), "a cell the acceptance record cites nothing in")
        self.refused(edited(lambda r: item(r, "runbook-coverage").update(source="runbook:RB-missing")),
                     "a runbook item is a rehearsal of an index entry")
        self.refused(edited(lambda r: item(r, "end-contract").update(source="gate:no-gate")), "which is no gate")
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source="lane:x")), "names no source")

    def test_a_record_source_reads_its_job_kind(self):
        sweep = "sweep-seqlock-accepts-only-coherent-copies"
        self.assertIn("route-monotonic", rd.check(edited(lambda r: item(r, "route-monotonic").update(
            kind="model", source=f"record:{sweep}")), CTX)["domains"]["overload-and-client-behavior"])
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source=f"record:{sweep}")),
                     f"item route-monotonic cites record {sweep} of job sweep, which is no simulation evidence")
        miri = "miri-arena-rollback-releases-once"
        self.refused(edited(lambda r: item(r, "route-monotonic").update(kind="model", source=f"record:{miri}")),
                     f"item route-monotonic cites record {miri} of job miri, which is no model evidence")

    def test_each_lane_job_reads_as_model_or_simulation_evidence(self):
        kinds = {**dict.fromkeys(("quint", "tlc", "kani", "verus", "loom", "genmc", "rc11", "sweep"), "model"),
                 **dict.fromkeys(("workspace", "long-run", "campaigns", "search", "search-nightly"), "simulation")}
        ctx = {**CTX, "catalog": {**CTX["catalog"], **{f"lane-{job}": {"job": job} for job in kinds}}}
        for job, kind in kinds.items():
            other = "simulation" if kind == "model" else "model"
            with self.subTest(job):
                cited = edited(lambda r, kind=kind, job=job: item(r, "route-monotonic").update(
                    kind=kind, source=f"record:lane-{job}"))
                self.assertIn("route-monotonic", rd.check(cited, ctx)["domains"]["overload-and-client-behavior"])
                item(cited, "route-monotonic")["kind"] = other
                self.refused(cited, f"item route-monotonic cites record lane-{job} of job {job}, which is no {other} "
                             "evidence", ctx)

    def test_a_gate_source_belongs_to_the_activation_item_of_that_gate_and_kind(self):
        def swap(r):
            item(r, "real-path")["source"], item(r, "store-qualification")["source"] = (
                "gate:store-qualification", "gate:real-path")
        self.refused(edited(swap), "a gate source belongs to the activation floor item named for that gate")
        for name, kind in (("end-contract", "store"), ("store-qualification", "review"), ("real-path", "rehearsal"),
                           ("suffix-damage", "hardware")):
            self.refused(edited(lambda r, n=name, k=kind: item(r, n).update(kind=k)), f"item {name} ")
        self.refused(edited(lambda r: item(r, "wave-authorization").update(source="gate:deploy-gate")),
                     "item wave-authorization cites gate:deploy-gate: a gate source belongs to the activation floor")
        self.refused(edited(lambda r: item(r, "suffix-damage").update(source=None)),
                     "the activation floor is not the items of gates")
        self.refused(edited(lambda r: item(r, "suffix-damage").update(floor=None)),
                     "item suffix-damage cites gate:suffix-damage: a gate source belongs to the activation floor")

    def test_the_floors_cover_activation_safety_retention_the_wave_halt_and_the_safety_alarms(self):
        report = rd.check(BASE, CTX)
        self.assertEqual(sorted(report["floors"]["activation"]),
                         ["end-contract", "real-path", "store-qualification", "suffix-damage"])
        self.assertEqual(report["floors"]["wave-halt"], ["wave-halt"])
        self.assertEqual(sorted(report["floors"]["safety-alarms"]),
                         ["safety-alarm-routing-production", "safety-alarm-routing-staging"])
        self.assertIn("host-loss-safety", report["floors"]["safety"])
        self.assertNotIn("actual-volume-loss-retention", report["floors"]["retention"])
        self.refused(edited(lambda r: item(r, "census-full-safety").update(floor=None)),
                     "class census-full holds 0 safety floor items, not at least one and at most one per kind")
        self.refused(edited(lambda r: item(r, "census-full-retention").update(floor=None)),
                     "class census-full holds 0 retention floor items")
        self.refused(edited(lambda r: item(r, "host-loss-safety").update(source="acceptance:host-loss/retention")),
                     "item host-loss-safety is a safety floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/safety")
        cold = {"id": "actual-volume-loss-retention", "class": "actual-volume-loss", "floor": None,
                "source": "acceptance:actual-volume-loss/retention"}
        self.refused(edited(lambda r: r["items"].append({**item(r, "host-loss-retention"), **cold})),
                     "starts cold and claims no retention")
        doubled = {"floor": "retention", "class": "host-loss", "kind": "simulation", "source": None}
        self.refused(edited(lambda r: item(r, "support-model").update(doubled)),
                     "class host-loss holds 2 retention floor items, not at least one and at most one per kind")
        self.refused(edited(lambda r: item(r, "wave-halt").update(floor=None)),
                     "floors ['wave-halt'] hold no item")
        self.refused(edited(lambda r: item(r, "wave-halt").update(floor="halt")), "item wave-halt floor")
        self.refused(edited(lambda r: r["floors"].pop("wave-halt")), "floors are not")

    def test_the_halt_and_alarm_floors_hold_an_item_of_each_named_kind(self):
        self.refused(edited(lambda r: item(r, "safety-alarm-routing-production").update(floor=None)),
                     "the safety-alarms floor lacks ['safety-alarm-routing-production (review)']")
        self.refused(edited(lambda r: item(r, "safety-alarm-routing-production").update(floor=None),
                            lambda r: item(r, "operator-training").update(floor="safety-alarms")),
                     "the safety-alarms floor lacks ['safety-alarm-routing-production (review)']")
        self.refused(edited(lambda r: item(r, "wave-halt").update(floor=None),
                            lambda r: item(r, "safety-alarm-routing-staging").update(floor="wave-halt")),
                     "the wave-halt floor lacks ['wave-halt (staging)']")
        extra = edited(lambda r: item(r, "deploy-gate-table").update(floor="wave-halt"))
        self.assertIn("deploy-gate-table", rd.check(extra, CTX)["floors"]["wave-halt"])
        self.refused(edited(lambda r: item(r, "safety-alarm-routing-staging").update(floor=None)),
                     "the safety-alarms floor lacks ['safety-alarm-routing-staging (staging)']")

    def test_two_kinds_share_one_class_floor(self):
        staged = {**item(RECORD, "census-full-safety"), "id": "census-full-safety-staging", "kind": "staging"}
        report = rd.check(edited(lambda r: r["items"].append(dict(staged))), CTX)
        self.assertIn("census-full-safety", report["floors"]["safety"])
        self.assertIn("census-full-safety-staging", report["floors"]["safety"])

    def test_a_cold_class_holds_no_retention_item_and_a_warm_acceptance_class_keeps_its_own(self):
        cold = {**item(RECORD, "host-loss-multi-shard-retention"), "id": "actual-volume-loss-retention",
                "class": "actual-volume-loss", "source": None}
        self.refused(edited(lambda r: r["items"].append(dict(cold))), "class actual-volume-loss starts cold and "
                     "claims no retention, but holds retention floor items ['actual-volume-loss-retention']")
        waived = {"not_applicable": "asserted", "approver": None}
        for name in ("host-loss", "same-host-restart"):
            self.refused(edited(lambda r, n=name: item(r, f"{n}-retention").update(applicability=dict(waived))),
                         f"class {name} is a warm acceptance class, so its retention floor items")
        for name in ("census-full", "attach-slots-exhausted"):
            self.assertNotIn(f"{name}-retention", rd.check(BASE, CTX)["not_applicable"])
        self.refused(edited(lambda r: item(r, "host-loss-retention").update(source="record:client-route-high-water")),
                     "item host-loss-retention is a retention floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/retention or is an open gap, and cites record:client-route-high-water")

    def test_a_row_that_excludes_simulation_keeps_its_staging_safety_item_alone(self):
        def staged_only(r):
            r["classes"]["planned-handoff"]["excluded"]["simulation"] = {"reason": "judged in staging only",
                                                                         "owner": "#290"}
            r["items"] = [i for i in r["items"] if i["id"] != "planned-handoff-safety"]
            item(r, "planned-handoff-retention").update(kind="staging")
        report = rd.check(edited(staged_only), CTX)
        self.assertEqual(report["classes"]["planned-handoff"]["excluded"], ["simulation"])
        self.assertIn("planned-handoff-staging-safety", report["floors"]["safety"])

    def test_each_delegated_class_and_each_fleet_volume_loss_row_holds_a_containment_item(self):
        report = rd.check(BASE, CTX)
        self.assertEqual([i for i in report["domains"]["resilience-tests"] if i.endswith("-containment")], CONTAINMENT)
        for name in CONTAINMENT:
            self.assertNotIn(name, [i for held in report["floors"].values() for i in held])
        for cls in ("isolated-volume-loss", "correlated-volume-loss", "host-loss"):
            self.assertEqual(item(RECORD, f"{cls}-safety")["criterion"],
                             "the scenario keeps one owner per shard per tenure and loses no acknowledged invalidation")

    def test_an_applicable_item_holds_no_kind_its_class_excludes(self):
        self.refused(edited(lambda r: item(r, "security-review").update(**{"class": "host-loss"})),
                     "item security-review is an applicable review item of class host-loss, which excludes review")
        self.refused(edited(lambda r: item(r, "fis-pause").update(**{"class": "isolated-live-owner"})),
                     "item fis-pause is an applicable hardware item of class isolated-live-owner")
        waived = {"not_applicable": "the class excludes review", "approver": None}
        report = rd.check(edited(lambda r: item(r, "security-review").update(
            **{"class": "host-loss"}, applicability=waived)), CTX)
        self.assertIn("security-review", report["not_applicable"])

    def test_every_domain_holds_an_item_and_the_item_shape_is_fixed(self):
        self.refused(edited(lambda r: r.update(items=[i for i in r["items"] if i["domain"] != "security"])),
                     "domains ['security'] hold no item")
        self.refused(edited(lambda r: item(r, "support-model").update(domain="support")), "item support-model "
                     "domain")
        self.refused(edited(lambda r: r["items"].append(dict(r["items"][0]))), "item ids are no distinct texts")
        self.refused(edited(lambda r: item(r, "support-model").update(id=" ")), "item ids are no distinct texts")
        self.refused(edited(lambda r: r["floors"].update(safety=" ")), "floors are not")
        self.refused(edited(lambda r: item(r, "alarm-controls").update(kind="canary")),
                     "item alarm-controls kind 'canary' is none of")
        self.refused(edited(lambda r: item(r, "support-model").update(applicability="not applicable: no reason")),
                     "item support-model applicability")
        for invalidators in (["moon"], [" "], ["policy", "policy"], []):
            self.refused(edited(lambda r, v=invalidators: item(r, "support-model").update(invalidators=v)),
                         "item support-model invalidators")
        for owner in ("", " "):
            self.refused(edited(lambda r, o=owner: item(r, "support-model").update(gap_owner=o)),
                         "names no gap owner")
        self.refused(edited(lambda r: item(r, "support-model").update(requirement="R99")), "names no requirement")
        self.refused(edited(lambda r: item(r, "support-model").update(**{"class": "no-class"})),
                     "item support-model names no class row")
        report = rd.check(edited(lambda r: item(r, "vendor-escalation").update(
            applicability={"not_applicable": "the store service has no vendor", "approver": None})), CTX)
        self.assertIn("vendor-escalation", report["domains"]["dependencies"])

    def test_an_item_carries_every_invalidator_label_and_an_age_of_one_day(self):
        labels = ["revision", "manifest", "catalog", "runbook", "format", "incident", "guardrail", "policy"]
        report = rd.check(edited(lambda r: item(r, "support-model").update(invalidators=labels, max_age_days=1)), CTX)
        self.assertEqual(len(report["open"]["evidence-age"]), len(RECORD["items"]) - 1)
        self.assertFalse(any("item support-model " in why for why in report["open"]["evidence-age"]))

    def test_the_report_lists_each_applicable_item_with_no_source_as_a_gap_with_its_owner(self):
        gaps = rd.check(BASE, CTX)["gaps"]
        self.assertEqual(gaps["alarm-controls"], item(RECORD, "alarm-controls")["gap_owner"])
        self.assertEqual(set(gaps), {i["id"] for i in RECORD["items"]
                                     if i["source"] is None and i["applicability"] == "applicable"})
        for name in ("support-model", "wave-halt", "rollback-refusal-retention"):
            self.assertNotIn(name, gaps)
        self.assertIsNone(item(RECORD, "rollback-refusal-retention")["source"])

    def test_only_a_retention_floor_item_may_read_not_applicable(self):
        waived = {"not_applicable": "asserted", "approver": "someone"}
        for name in ("host-loss-safety", "suffix-damage", "wave-halt", "safety-alarm-routing-staging"):
            self.refused(edited(lambda r, name=name: item(r, name).update(applicability=waived)),
                         f"item {name} is a ")
        self.assertIn("census-full-retention", rd.check(BASE, CTX)["floors"]["retention"])

    def test_an_item_names_its_class_requirement_and_typed_fields(self):
        self.refused(edited(lambda r: item(r, "census-full-safety").update(requirement="R7")),
                     "item census-full-safety names R7, but its class census-full evidences R8")
        self.refused(edited(lambda r: item(r, "support-model").update(**{"class": ["x"]})),
                     "item support-model names no class row")
        self.refused(edited(lambda r: item(r, "support-model").update(source=5)),
                     "item support-model source is neither null nor a text")
        self.refused(edited(lambda r: item(r, "vendor-escalation").update(
            applicability={"not_applicable": "no vendor"})), "item vendor-escalation applicability")
        for waiver in ({"not_applicable": " ", "approver": None}, {"not_applicable": "no vendor", "approver": " "}):
            self.refused(edited(lambda r, w=waiver: item(r, "vendor-escalation").update(applicability=w)),
                         "item vendor-escalation applicability")

    def test_the_wave_plan_is_one_az_color_at_a_time_with_a_fixed_authorization(self):
        self.refused(edited(lambda r: r["waves"].update(unit="az")), "waves are not one az-color unit")
        self.refused(edited(lambda r: r["waves"]["authorization"].pop()), "waves are not one az-color unit")
        self.refused(edited(lambda r: r["waves"].update(order=[" "])), "waves are not one az-color unit")
        for order in ([], "ab", ["staging", " "], ["staging", "staging"]):
            self.refused(edited(lambda r, o=order: r["waves"].update(order=o)), "waves are not one az-color unit")
        self.refused(edited(lambda r: r["waves"].update(extra=1)), "waves are not one az-color unit")


class Command(unittest.TestCase):
    def main(self, *argv, checkout=REV, modified=()):
        """The command's status, output and error text, run as from a checkout at commit `checkout` whose tracked
        files `modified` differ from it."""
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err), \
                mock.patch.object(rd, "checkout_commit", return_value=checkout), \
                mock.patch.object(rd, "modified_files", return_value=list(modified)):
            status = rd.main(list(argv))
        return status, out.getvalue(), err.getvalue()

    def test_judge_refuses_a_checkout_with_a_tracked_file_that_differs_from_its_commit(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            inputs, output = Path(temp) / "inputs.json", Path(temp) / "receipt.json"
            inputs.write_text(json.dumps({"revision": REV}))
            # A checker the lane's child process loads, modified at the right commit, is named by no digest.
            with mock.patch.object(rd, "judge") as judge:
                status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(output),
                                             modified=["scripts/judge-kani.py"])
            self.assertEqual((status, out, judge.call_count, output.exists()), (2, "", 0, False))
            self.assertIn("readiness: refused: ", err)
            self.assertIn("scripts/judge-kani.py", err)
            # `check` judges no revision and reads no tree state.
            with mock.patch.object(rd, "modified_files", side_effect=AssertionError("check read the tree")), \
                    redirect_stdout(io.StringIO()):
                self.assertEqual(rd.main(["check"]), 0)

            def git(*args):
                subprocess.run(["git", "-C", temp, "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                                *args], capture_output=True, check=True)

            # The tree state is git's: an untracked file is admitted, and a tracked file edited in the working tree
            # or in the index is listed.
            tracked = Path(temp) / "tracked.txt"
            tracked.write_text("committed\n")
            git("init", "--quiet")
            git("add", "tracked.txt")
            git("commit", "--quiet", "-m", "one")
            self.assertEqual(rd.modified_files(Path(temp)), [])
            tracked.write_text("edited\n")
            self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"])
            git("add", "tracked.txt")
            self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"])
            # A file git is told to leave out of its comparison is listed whatever its bytes: the two index flags
            # hide an edit from `git status`.
            git("commit", "--quiet", "-m", "two")
            self.assertEqual(rd.modified_files(Path(temp)), [])
            for flag, clear in (("--assume-unchanged", "--no-assume-unchanged"),
                                ("--skip-worktree", "--no-skip-worktree")):
                git("update-index", flag, "tracked.txt")
                self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"], flag)
                tracked.write_text(f"edited under {flag}\n")
                self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"], flag)
                git("update-index", clear, "tracked.txt")
                git("commit", "--quiet", "-am", flag)
                self.assertEqual(rd.modified_files(Path(temp)), [], flag)
            with self.assertRaises(rd.Refusal) as caught:
                rd.modified_files(Path(temp) / "absent")
            self.assertIn("cannot be read", str(caught.exception))

    def test_judge_refuses_a_checkout_at_another_commit_than_the_inputs_revision(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            inputs, output = Path(temp) / "inputs.json", Path(temp) / "receipt.json"
            inputs.write_text(json.dumps({"revision": REV}))
            other = "d" * 40
            with mock.patch.object(rd, "judge") as judge:
                status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(output), checkout=other)
            self.assertEqual((status, out, judge.call_count, output.exists()), (2, "", 0, False))
            self.assertIn("readiness: refused: ", err)
            self.assertIn(REV, err)
            self.assertIn(other, err)
            # The commit is read from the checkout this script runs in, and a checkout git cannot read is refused.
            head = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True,
                                  check=True).stdout.strip()
            lane = gate.lane_module()
            self.assertEqual(rd.checkout_commit(lane), head)
            with mock.patch.object(lane, "git_revision", side_effect=lane.Stop(2, "git rev-parse HEAD exited 128")), \
                    self.assertRaises(rd.Refusal) as caught:
                rd.checkout_commit(lane)
            self.assertIn("exited 128", str(caught.exception))
            # `check` judges no revision and reads no commit.
            with mock.patch.object(rd, "checkout_commit", side_effect=AssertionError("check read the commit")), \
                    redirect_stdout(io.StringIO()):
                self.assertEqual(rd.main(["check"]), 0)

    def test_check_prints_the_open_gates_and_the_line_not_ready(self):
        status, out, err = self.main("check")
        self.assertEqual((status, err), (0, ""))
        body, _, verdict = out.rstrip("\n").rpartition("\n")
        self.assertEqual(verdict, "NOT READY")
        try:
            report = json.loads(body)
        except ValueError as error:
            self.fail(f"check printed no JSON report before its verdict line: {error}")
        self.assertEqual(report["gates"], [name for name in GATES if not RECORD["gates"][name]["lifted"]])
        self.assertEqual(report["verdict"], "NOT READY")
        self.assertEqual(body, json.dumps(report, indent=1))

    def test_a_command_line_without_its_command_or_inputs_is_a_usage_error(self):
        for argv in ([], ["judge"], ["verdict"]):
            with self.assertRaises(SystemExit) as caught, redirect_stderr(io.StringIO()) as err:
                rd.main(argv)
            self.assertEqual(caught.exception.code, 2, argv)
            self.assertIn("usage:", err.getvalue())

    def write(self, temp, text):
        path = Path(temp) / "failover.json"
        path.write_text(text)
        return str(path)

    def test_judge_exits_1_with_no_evidence_and_writes_its_receipt(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            inputs, output = Path(temp) / "inputs.json", Path(temp) / "receipt.json"
            inputs.write_text(json.dumps({"revision": REV}))
            status, out, _ = self.main("judge", "--inputs", str(inputs), "--output", str(output))
            try:
                receipt = json.loads(output.read_text())
            except (OSError, ValueError) as error:
                self.fail(f"judge wrote no JSON receipt: {error}")
            self.assertEqual((status, out, receipt["ready"], receipt["recommended_verdict"]),
                             (1, "", False, "NOT READY"))
            self.assertEqual(output.read_text(), json.dumps(receipt, indent=1, sort_keys=True) + "\n")
            self.assertEqual((receipt["inputs_sha256"], receipt["record_sha256"]), (
                hashlib.sha256(inputs.read_bytes()).hexdigest(), hashlib.sha256(rd.RECORD.read_bytes()).hexdigest()))
            before = inputs.read_bytes()
            status, _, err = self.main("judge", "--inputs", str(inputs), "--output", str(inputs))
            self.assertEqual((status, inputs.read_bytes()), (2, before))
            self.assertIn("names evidence this run read", err)
            # A second run names the first run's receipt: the judge creates its receipt and replaces no file.
            written = output.read_bytes()
            with mock.patch.object(rd.gate, "write_receipt") as write:
                status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(output))
            self.assertEqual((status, out, write.call_count, output.read_bytes()), (2, "", 0, written))
            self.assertIn("names an existing entry", err)
            # The mock keeps the pinned file intact when the guard admits it, so the case checks `write.call_count`.
            with mock.patch.object(rd.gate, "write_receipt") as write:
                status, _, err = self.main("judge", "--inputs", str(inputs), "--output",
                                           str(ROOT / rd.PINS["fis_profiles_sha256"][0]))
            self.assertEqual((status, write.call_count), (2, 0))
            self.assertIn("names evidence this run read", err)
            loop = Path(temp) / "loop.json"
            loop.symlink_to(loop)
            status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(loop))
            self.assertEqual((status, out), (2, ""))
            self.assertIn("readiness: refused: ", err)
            for ready, verdict, code in ((True, "READY", 0), (False, "READY", 1)):
                with mock.patch.object(rd, "judge", return_value={"ready": ready, "recommended_verdict": verdict}):
                    status, out, _ = self.main("judge", "--inputs", str(inputs))
                try:
                    printed = json.loads(out)
                except ValueError as error:
                    self.fail(f"judge printed no JSON receipt: {error}")
                self.assertEqual((status, printed["ready"]), (code, ready))
            inputs.write_text(json.dumps({"revision": "x"}))
            status, _, err = self.main("judge", "--inputs", str(inputs))
        self.assertEqual(status, 2)
        self.assertIn("malformed inputs file", err)

    def test_check_exits_2_on_a_refused_record(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            record = copy.deepcopy(RECORD)
            record["gates"].pop("authority")
            status, out, err = self.main("check", "--record", self.write(temp, json.dumps(record)))
        self.assertEqual((status, out), (2, ""))
        self.assertIn("readiness: refused: malformed readiness record: gates are not", err)

    def test_the_script_run_as_a_command_exits_with_the_status_of_its_check(self):
        script = str(ROOT / "scripts/readiness.py")
        done = subprocess.run([sys.executable, script, "check"], capture_output=True, text=True, check=False)
        self.assertEqual((done.returncode, done.stderr), (0, ""))
        self.assertTrue(done.stdout.endswith("\nNOT READY\n"), done.stdout[-80:])
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            record = copy.deepcopy(RECORD)
            record["gates"].pop("authority")
            done = subprocess.run([sys.executable, script, "check", "--record", self.write(temp, json.dumps(record))],
                                  capture_output=True, text=True, check=False)
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        self.assertIn("readiness: refused: malformed readiness record: gates are not", done.stderr)

    def test_check_exits_2_on_a_repeated_key(self):
        text = json.dumps(RECORD)
        model = '"model": ["acceptance:host-loss"]'
        repeated = {"class": ('"successor-death": {', '"successor-death": {}, "successor-death": {'),
                    "kind": (model, '"model": [], ' + model)}
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            path = Path(temp) / "failover.json"
            path.write_text(text)
            self.assertEqual(self.main("check", "--record", str(path))[0], 0)
            for name, (old, new) in repeated.items():
                self.assertEqual(text.count(old), 1, name)
                path.write_text(text.replace(old, new))
                status, out, err = self.main("check", "--record", str(path))
                self.assertEqual((status, out), (2, ""), name)
                self.assertIn("readiness: refused: readiness record repeats an object key", err)

    def test_check_exits_2_on_a_record_over_its_byte_limit(self):
        data = rd.RECORD.read_bytes()
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            path = self.write(temp, data.decode())
            with mock.patch.object(rd, "RECORD_LIMIT", len(data)):
                self.assertEqual(self.main("check", "--record", path)[0], 0)
            with mock.patch.object(rd, "RECORD_LIMIT", len(data) - 1), \
                    mock.patch.object(gate.os, "fdopen", side_effect=AssertionError("a file was read")):
                status, out, err = self.main("check", "--record", path)
        self.assertEqual((status, out), (2, ""))
        self.assertIn(f"exceeds {len(data) - 1} bytes", err)

    def test_check_exits_2_when_the_report_cannot_be_rendered(self):
        """The serializer fails for `readiness.py` alone: the acceptance context serializes with the shared `json`
        module while it is built, so the failing call is the one that renders the finished report."""
        renderer = mock.Mock(wraps=json)
        renderer.dumps.side_effect = MemoryError
        with mock.patch.object(rd, "json", renderer):
            status, out, _ = self.main("check")
        self.assertEqual((status, out), (2, ""))
        renderer.dumps.assert_called_once()
        self.assertEqual(renderer.dumps.call_args.args[0]["verdict"], "NOT READY")

    def test_check_refuses_a_repeated_key_or_an_unreadable_record_before_it_builds_the_context(self):
        text = json.dumps(RECORD, indent=1)
        repeated = (text.replace('"lifted": false', '"lifted": true, "lifted": false', 1),
                    text.replace('"gates": {', '"gates": {\n  "models": {}, ', 1))
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp, \
                mock.patch.object(rd, "context", side_effect=AssertionError("context built")):
            for body in repeated:
                status, out, err = self.main("check", "--record", self.write(temp, body))
                self.assertEqual((status, out), (2, ""))
                self.assertIn("readiness record repeats an object key", err)
            status, out, err = self.main("check", "--record", str(Path(temp) / "absent.json"))
        self.assertEqual((status, out), (2, ""))
        self.assertIn("readiness record", err)
        self.assertIn("is unreadable", err)


class Pin(unittest.TestCase):
    """`readiness.py pin` over copies of the committed record under a temp directory, with the context `check` builds
    forbidden. The cases that change or remove a pinned file read copies of the six files under a temp root that
    stands in for the repository's; the others read the committed files. Each expected digest is this test's own
    SHA-256 of the file PIN_FILES names, and each expected record is the committed bytes with one value replaced."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-pin-")
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name) / "failover.json"
        self.committed = rd.RECORD.read_bytes()
        self.digests = {key: sha((ROOT / path).read_bytes()) for key, path in PIN_FILES.items()}
        self.assertEqual({key: path for key, (path, _) in rd.PINS.items()}, PIN_FILES)
        self.assertEqual(list(RECORD["pins"]), list(PIN_FILES))

    def pin(self, data, record=None):
        """Write `data` as the record and run `pin` on it, named as `record` when given; return the command's
        status, output and error text and the record's bytes after it."""
        self.path.write_bytes(data)
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err), \
                mock.patch.object(rd, "context", side_effect=AssertionError("pin built the context of check")):
            status = rd.main(["pin", "--record", str(record or self.path)])
        return status, out.getvalue(), err.getvalue(), self.path.read_bytes()

    def off(self, key, value='"' + "0" * 64 + '"', data=None):
        """The committed record's bytes, or `data`, with the JSON text `value` in place of the committed value of
        pin `key`, which stands once in them."""
        data = self.committed if data is None else data
        old = f'"{key}": {json.dumps(RECORD["pins"][key])}'.encode()
        self.assertEqual(data.count(old), 1, key)
        return data.replace(old, f'"{key}": {value}'.encode())

    def right(self, key, data=None):
        """The committed record's bytes, or `data`, with pin `key` at the digest of its committed file."""
        return self.off(key, f'"{self.digests[key]}"', data)

    def line(self, key, digest=None):
        return f"wrote pin {key}: {digest or self.digests[key]} of {PIN_FILES[key]}\n"

    def refused(self, data, *messages):
        """Assert that `pin` exits 2 on the record `data` with `messages` on standard error, prints nothing on
        standard output and leaves the record's bytes as they were."""
        status, out, err, after = self.pin(data)
        self.assertEqual((status, out, after), (2, "", data), err)
        self.assertTrue(err.startswith("readiness: refused: "), err)
        for message in messages:
            self.assertIn(message, err)

    def tree(self):
        """A root holding a copy of each file PIN_FILES names."""
        root = Path(self.temp.name) / "root"
        for path in PIN_FILES.values():
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, root / path)
        return root

    def test_a_wrong_pin_fails_check_and_the_pin_the_command_writes_passes(self):
        for key, path in PIN_FILES.items():
            with self.subTest(pin=key):
                wrong = self.off(key)
                with self.assertRaises(rd.Refusal) as caught:
                    rd.check(rd.parse(wrong, "readiness record"), LIVE)
                self.assertEqual(str(caught.exception),
                                 f"malformed readiness record: pin {key} is not the SHA-256 of {path}")
                status, out, err, written = self.pin(wrong)
                self.assertEqual((status, out, err), (0, self.line(key), ""))
                # The record is the committed one byte for byte, but for the value of a pin the committed record
                # leaves null.
                self.assertEqual(written, self.right(key))
                if RECORD["pins"][key] is not None:
                    self.assertEqual(written, self.committed)
                self.assertEqual(rd.check(rd.parse(written, "readiness record"), LIVE)["verdict"], "NOT READY")

    def test_pin_changes_no_byte_of_a_record_whose_pins_are_right(self):
        self.assertEqual(self.pin(self.committed), (0, "", "", self.committed))
        # A null pin of a file that exists stays null, since pinning an optional file is a line of the record and no
        # digest; so does the same pin at the file's digest.
        self.assertTrue((ROOT / ALARMS).is_file())
        for data in (self.off("alarms_sha256", "null"), self.right("alarms_sha256")):
            self.assertEqual(self.pin(data), (0, "", "", data))
        # A record whose pins agree is not written at all.
        with mock.patch.object(gate, "write_receipt", side_effect=AssertionError("the record was written")):
            self.assertEqual(self.pin(self.committed), (0, "", "", self.committed))

    def test_pin_writes_every_pin_check_reads(self):
        """Every pin wrong at once, each another JSON value of its own length, so a pin the command leaves out and
        a value written at another place than its pin's both show."""
        values = ('""', "7", "false", '[1, {"a": "}"}]', '{"sha256": null}', '"' + "f" * 64 + '"')
        wrong = self.committed
        for key, value in zip(PIN_FILES, values):
            wrong = self.off(key, value, wrong)
        with self.assertRaises(rd.Refusal):
            rd.check(rd.parse(wrong, "readiness record"), LIVE)
        status, out, err, written = self.pin(wrong)
        self.assertEqual((status, out, err), (0, "".join(self.line(key) for key in PIN_FILES), ""))
        self.assertEqual(written, self.right("alarms_sha256"))
        record = rd.parse(written, "readiness record")
        self.assertEqual(record["pins"], self.digests)
        self.assertEqual(rd.check(record, LIVE)["verdict"], "NOT READY")

    def test_each_pin_is_written_from_the_bytes_its_own_file_holds(self):
        """One file changed after every pin was right, as a merge leaves a file both sides changed: the command
        writes that file's pin alone, at the digest of the bytes the file holds."""
        root, every = self.tree(), self.right("alarms_sha256")
        with mock.patch.object(rd, "ROOT", root):
            self.assertEqual(self.pin(every), (0, "", "", every))
            for key, path in PIN_FILES.items():
                with self.subTest(pin=key):
                    merged = (ROOT / path).read_bytes() + b"\n"
                    (root / path).write_bytes(merged)
                    status, out, err, written = self.pin(every)
                    self.assertEqual((status, out, err), (0, self.line(key, sha(merged)), ""))
                    self.assertEqual(every.count(self.digests[key].encode()), 1)
                    self.assertEqual(written, every.replace(self.digests[key].encode(), sha(merged).encode()))
                    shutil.copyfile(ROOT / path, root / path)

    def test_an_absent_file_is_refused_unless_its_pin_reads_null_and_the_record_stays_as_it_was(self):
        root, wrong = self.tree(), self.off("gamedays_sha256")
        with mock.patch.object(rd, "ROOT", root):
            # An optional file whose pin is not null: the other wrong pin is not written either.
            index = root / PIN_FILES["runbooks_sha256"]
            index.unlink()
            self.refused(wrong, "malformed readiness record: pin runbooks_sha256 names "
                         "docs/runbooks/failover/index.json, which is absent\n")
            # The same absent file under a null pin is no refusal: the null stays and the wrong pin is written.
            unpinned = self.off("runbooks_sha256", "null", wrong)
            self.assertEqual(self.pin(unpinned), (0, self.line("gamedays_sha256"), "",
                                                  self.off("runbooks_sha256", "null")))
            shutil.copyfile(ROOT / PIN_FILES["runbooks_sha256"], index)
            # An always-pinned file.
            (root / PIN_FILES["acceptance_sha256"]).unlink()
            self.refused(wrong, "verification/measurement/acceptance.json", "is unreadable")
        # A null pin of an always-pinned file is refused as `check` refuses it, and no digest is written over it.
        self.refused(self.off("acceptance_sha256", "null", wrong), "malformed readiness record: pin "
                     "acceptance_sha256 is null: verification/measurement/acceptance.json is always pinned\n")

    def test_pin_refuses_a_malformed_or_unwritable_record_and_leaves_it_as_it_was(self):
        wrong = self.off("gamedays_sha256")
        self.refused(wrong.replace(b'"pins": {', b'"pins": {"extra_sha256": null,'),
                     "malformed readiness record: pins are not")
        self.refused(b"[]\n", "malformed readiness record: pins are not")
        self.refused(wrong.replace(b'"pins": {', b'"pins": {}, "pins": {'), "readiness record repeats an object key")
        self.refused(wrong[:-2], "readiness record is not JSON")
        # A byte outside ASCII is one the write would encode as the process's locale does.
        named = wrong.replace(b'"record": "failover-readiness"', '"record": "failover-readiness", "\u00e9": 1'.encode())
        self.assertEqual(rd.parse(named, "readiness record")["\u00e9"], 1)
        self.refused(named, "malformed readiness record: the record holds a byte outside ASCII")
        with mock.patch.object(rd, "RECORD_LIMIT", len(wrong) - 1):
            self.refused(wrong, f"exceeds {len(wrong) - 1} bytes")
        # A span that is not the pin's own value would change the record elsewhere: the result is compared with
        # the record before anything is written.
        spans = rd.pin_spans

        def swapped(text):
            found = spans(text)
            return {**found, "gamedays_sha256": found["fis_profiles_sha256"]}

        with mock.patch.object(rd, "pin_spans", swapped):
            self.refused(wrong, "malformed readiness record: `pin` would change the record outside its pins' values")
        # A write that fails prints no pin as written.
        with mock.patch.object(gate, "write_receipt", side_effect=OSError("no space left")):
            self.refused(wrong, "no space left")
        self.path.unlink()
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            self.assertEqual(rd.main(["pin", "--record", str(self.path)]), 2)
        self.assertEqual(out.getvalue(), "")
        self.assertIn("is unreadable", err.getvalue())
        self.assertEqual(os.listdir(self.temp.name), [])

    def test_pin_replaces_the_record_at_the_path_its_links_and_parent_steps_resolve_to(self):
        wrong, folder = self.off("runbooks_sha256"), Path(self.temp.name) / "folder"
        folder.mkdir()
        link = folder / "link.json"
        link.symlink_to(self.path)
        for record in (f"{folder}/../failover.json", link):
            self.assertEqual(self.pin(wrong, record), (0, self.line("runbooks_sha256"), "", self.committed), record)
        self.assertTrue(link.is_symlink() and not self.path.is_symlink())
        # The write leaves the record alone in its directory: no sibling file stays behind.
        self.assertEqual(sorted(os.listdir(self.temp.name)), ["failover.json", "folder"])

    def test_check_and_pin_take_each_digest_from_one_function(self):
        digests = rd.pin_digests

        def reversed_digests(pins, files):
            for key, digest in digests(pins, files):
                yield key, digest and digest[::-1]

        expected = {key: value and value[::-1] for key, value in RECORD["pins"].items()}
        with mock.patch.object(rd, "pin_digests", reversed_digests):
            with self.assertRaises(rd.Refusal) as caught:
                rd.check_pins(RECORD, {"files": LIVE["files"]})
            self.assertIn("pin acceptance_sha256 is not the SHA-256 of", str(caught.exception))
            status, _, _, written = self.pin(self.committed)
            record = rd.parse(written, "readiness record")
            self.assertEqual((status, record["pins"]), (0, expected))
            rd.check_pins(record, {"files": LIVE["files"]})

    def test_the_script_run_as_a_command_writes_the_pins_with_no_rust_toolchain_and_exits_0_or_2(self):
        """The command as a process whose search path holds no program, so neither `cargo` nor `git`: exit 0 with
        the pins written or already right, exit 2 with the refusal on standard error and the record as it was."""
        command = [sys.executable, str(ROOT / "scripts/readiness.py"), "pin", "--record", str(self.path)]
        empty = Path(self.temp.name) / "bin"
        empty.mkdir()

        def run(data):
            self.path.write_bytes(data)
            done = subprocess.run(command, capture_output=True, text=True, check=False,
                                  env={**os.environ, "PATH": str(empty)})
            return done.returncode, done.stdout, done.stderr, self.path.read_bytes()

        self.assertEqual(run(self.off("runbooks_sha256")), (0, self.line("runbooks_sha256"), "", self.committed))
        self.assertEqual(run(self.committed), (0, "", "", self.committed))
        unpinned = self.off("acceptance_sha256", "null")
        self.assertEqual(run(unpinned), (2, "", "readiness: refused: malformed readiness record: pin "
                                         "acceptance_sha256 is null: verification/measurement/acceptance.json is "
                                         "always pinned\n", unpinned))
