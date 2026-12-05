"""The game-day catalog under readiness.py check.

The cases cover the catalog's shape, its budgets, bindings and fault actions, each package's digest, the
links between packages, items and class rows, and the gates the catalog keeps open."""

from readiness_tests import support
from readiness_tests.support import *


class Gamedays(RecordCase):
    def test_the_committed_catalog_holds_gd_1_to_gd_14_each_with_mode_oracle_guardrail_and_restoration(self):
        catalog = CTX["gamedays"]
        self.assertEqual([e["id"] for e in catalog["entries"]], [f"GD-{n}" for n in range(1, 15)])
        self.assertEqual([e["mode"] for e in catalog["entries"]],
                         ["rehearsal", "causal", "causal", "causal", "rehearsal", "causal", "causal", "causal",
                          "causal", "causal", "tabletop", "rehearsal", "rehearsal", "rehearsal"])
        self.assertEqual(rd.HOST_STOPS, HOST_STOPPING)
        for e in catalog["entries"]:
            self.assertTrue(e["oracle"]["reach"] and e["oracle"]["expected"] and e["guardrail"], e["id"])
            self.assertIn(e["restoration"]["class"], rd.RESTORATIONS)
            if e["id"] in HOST_STOPPING:
                self.assertTrue(set(GUARDS) <= set(e["guardrail"]), e["id"])
                self.assertNotEqual(e["restoration"]["class"], "automatic", e["id"])
            self.assertEqual({i for h in e["hypothesis"] for i in h["items"]}, set(e["items"]), e["id"])
        self.assertEqual(package(catalog, "GD-8")["injection"]["profile"], "fis-pause")
        self.assertTrue(rd.filled(catalog.get("run_rule")))
        self.assertEqual({k: b["unit"] for k, b in catalog["budgets"].items()}, BUDGETS)
        self.assertEqual(list(catalog["budgets"]), list(BUDGETS))
        self.assertTrue(all(b["value"] is None for b in catalog["budgets"].values()))
        report = rd.check(BASE, CTX)
        self.assertEqual(report["gamedays"]["GD-11"]["kind"], "rehearsal")
        self.assertEqual(report["gamedays"]["GD-2"]["kind"], "staging")
        self.assertEqual({name: g["mode"] for name, g in report["gamedays"].items()},
                         {e["id"]: e["mode"] for e in catalog["entries"]})
        for e in catalog["entries"]:
            self.assertTrue(any(rd.TBD in p for p in e["prerequisites"]), e["id"])
            self.assertTrue(report["gamedays"][e["id"]]["blocked"], e["id"])
        staged = [i for i in RECORD["items"] if i["id"].endswith("-staging-safety")]
        self.assertEqual({i["floor"] for i in staged}, {"safety"})
        self.assertIn("GD-1 is blocked: budget planned-handoff-dark-time is null", report["open"]["gamedays"])
        self.assertEqual(report["open"]["budgets"], [f"budget {b} is null" for b in BUDGETS])

    def test_each_package_digest_covers_its_entry_its_budgets_and_its_profile_only(self):
        digests = {name: g["digest"] for name, g in rd.check(BASE, CTX)["gamedays"].items()}
        self.assertEqual(len(set(digests.values())), 14)
        catalog, fis = CTX["gamedays"], CTX["fis"]
        gd2 = {k: v for k, v in package(catalog, "GD-2").items() if k != "judge"}
        self.assertEqual(digests["GD-2"], mf.canonical({"entry": gd2, "run_rule": catalog["run_rule"], "budgets": {
            b: catalog["budgets"][b] for b in ("origin-load", "re-enrollment-drain")}, "profile": None}))
        pause = fis["profiles"]["fis-pause"]
        gd8 = {k: v for k, v in package(catalog, "GD-8").items() if k != "judge"}
        self.assertEqual(digests["GD-8"], mf.canonical({
            "entry": gd8, "run_rule": catalog["run_rule"], "budgets": {}, "profile": {
                "row": pause, "eligible_types": fis["eligible_types"][pause["action"]],
                "production_timeout_io_us": fis["production_timeout_io_us"], "bounds": fis["bounds"]}}))
        judged_drill = {**package(catalog, "GD-14"), "judge": "scripts/stand-in-judge.py"}
        self.assertEqual(rd.package_digest(judged_drill, catalog["run_rule"], catalog["budgets"], fis),
                         digests["GD-14"])

        def changed(ctx):
            return {n for n, g in rd.check(BASE, ctx)["gamedays"].items() if g["digest"] != digests[n]}
        self.assertEqual(changed(packages(lambda c: package(c, "GD-9")["guardrail"].append("a new abort"))), {"GD-9"})
        self.assertEqual(changed(packages(lambda c: c["budgets"]["origin-load"].update(value=50))), {"GD-2", "GD-5"})
        self.assertEqual(changed(packages(lambda c: c.update(run_rule="another rule"))), set(digests))
        for edit in (lambda f: f["profiles"]["fis-pause"].update(duration_seconds=90),
                     lambda f: f["eligible_types"]["aws:ebs:pause-volume-io"].remove("io2"),
                     lambda f: f.update(production_timeout_io_us=1)):
            edited_fis = copy.deepcopy(fis)
            edit(edited_fis)
            self.assertEqual(changed({**CTX, "fis": edited_fis}), {"GD-8"})
        unnamed = copy.deepcopy(fis)
        unnamed["profiles"]["fis-read-latency"]["duration_seconds"] = 90
        self.assertEqual(changed({**CTX, "fis": unnamed}), set())

    def test_every_class_row_names_its_staging_evidence_or_exclusion(self):
        def hardware_instead(r):
            r["classes"]["census-full"]["evidence"].pop("staging")
            r["classes"]["census-full"]["excluded"]["hardware"] = {"reason": "none", "owner": "#290"}
        for label, edit, name in (
                ("cited row uncited", lambda r: r["classes"]["census-full"]["evidence"].pop("staging"), "census-full"),
                ("excluded row unexcluded", lambda r: r["classes"]["successor-death"]["excluded"].pop("staging"),
                 "successor-death"),
                ("delegated row unexcluded", lambda r: r["classes"]["host-loss"]["excluded"].pop("staging"),
                 "host-loss"),
                ("another kind excluded", hardware_instead, "census-full"),
                ("a rehearsal citation alone", lambda r: r["classes"]["unknown-write"]["excluded"].pop("staging"),
                 "unknown-write")):
            with self.subTest(label):
                self.refused(edited(edit), f"class {name} {NO_STAGING}")

    def test_a_package_grades_exactly_the_items_citing_it(self):
        self.refused(BASE, "package GD-9 grades no item", packages(lambda c: package(c, "GD-9").update(items=[])))
        moved = edited(lambda r: item(r, "census-full-staging").update(source="gameday:GD-10"))
        self.refused(moved, "package GD-9 grades ['census-full-staging'], but the items citing it are []")
        self.refused(BASE, "GD-9 hypothesis is no clause list", packages(
            lambda c: package(c, "GD-9")["items"].append("support-model")))

        def extra(r):
            r["items"].append({**item(r, "census-full-staging"), "id": "census-full-staging-again"})
        self.refused(edited(extra), "package GD-9 grades ['census-full-staging'], but the items citing it are "
                     "['census-full-staging', 'census-full-staging-again']")
        self.refused(edited(lambda r: item(r, "census-full-staging").update(source="gameday:GD-99")),
                     "item census-full-staging cites gameday:GD-99, which names no package of the game-day catalog")

    def test_a_package_and_the_classes_it_grades_name_each_other(self):
        self.refused(edited(lambda r: r["classes"]["census-full"]["evidence"].update(staging=["gameday:GD-2"])),
                     "class census-full cites gameday:GD-2, which grades items of ['host-loss-multi-shard'] only")

        def drilled_instead(cls):
            return lambda r: r["classes"][cls]["evidence"].update(staging=["drill:run-1"])
        self.refused(edited(source("drill", "staging"), drilled_instead("census-full")), "class census-full holds "
                     "items GD-9 grades and cites it under no staging cell")
        self.refused(edited(source("drill", "staging"), drilled_instead("reconciler-stop")), "class reconciler-stop "
                     "holds items GD-7 grades and cites it under no staging cell")
        for cls, graded in (("store-outage", "['census-full']"), (None, "['census-full']")):
            self.refused(BASE, f"GD-9 names class {cls}, but its items grade the classes {graded}",
                         packages(lambda c, cls=cls: package(c, "GD-9").update({"class": cls})))
        self.refused(BASE, "GD-14 names class census-full, but its items grade the classes []",
                     packages(lambda c: package(c, "GD-14").update({"class": "census-full"})))

    def test_only_the_gameday_source_cites_a_package_id(self):
        for item_id in ("GD-11", "gd-11"):
            with self.subTest(item_id):
                self.refused(edited(source("drill", "staging"), cite("census-full", "staging", f"drill:{item_id}")),
                             f"class census-full cites drill:{item_id}: only gameday:<GD-n> cites a game-day package")
        self.refused(edited(source("gameday", "staging")), "source gameday names the game-day catalog")
        record = edited(source("drill", "staging"), cite("successor-death", "staging", "drill:run-10"))
        self.assertNotIn("staging", rd.check(record, CTX)["classes"]["successor-death"]["excluded"])

    def test_a_malformed_item_is_refused_before_a_package_reads_it(self):
        self.refused(edited(lambda r: item(r, "census-full-staging").pop("id")), "items are no list of")
        self.refused(edited(lambda r: item(r, "census-full-staging").update({"class": ["census-full"]})),
                     "item census-full-staging names no class row")

    def test_a_tabletop_result_never_grades_a_staging_or_floor_item(self):
        self.assertEqual(BASE["classes"]["unknown-write"]["evidence"], {"rehearsal": ["gameday:GD-11"]})
        tabletop = edited(lambda r: item(r, "census-full-staging").update(source="gameday:GD-11"))
        self.refused(tabletop, "item census-full-staging cites gameday:GD-11: a game-day item is of the evidence kind")
        cited = edited(lambda r: r["classes"]["unknown-write"]["excluded"].pop("staging"),
                       lambda r: r["classes"]["unknown-write"]["evidence"].update(staging=["gameday:GD-11"]))
        self.refused(cited, "class unknown-write cites rehearsal source gameday under staging")
        self.refused(edited(lambda r: r["classes"]["census-full"]["evidence"].update(staging=["gameday:GD-15"])),
                     "class census-full cites gameday:GD-15, which names no package of the game-day catalog")
        staged = edited(lambda r: item(r, "unknown-write-tabletop").update(source="gameday:GD-2"))
        self.refused(staged, "item unknown-write-tabletop cites gameday:GD-2: a game-day item is of the evidence kind")
        self.refused(edited(lambda r: item(r, "unknown-write-tabletop").update(floor="safety")),
                     "GD-11 is a tabletop and grades a floor item")
        second = {**item(RECORD, "unknown-write-tabletop"), "id": "unknown-write-tabletop-safety", "floor": "safety"}

        def graded(c):
            package(c, "GD-11")["items"].append(second["id"])
            package(c, "GD-11")["hypothesis"][0]["items"].append(second["id"])
        self.refused(edited(lambda r: r["items"].append(dict(second))), "GD-11 is a tabletop and grades a floor item",
                     packages(graded))

    def test_a_tabletop_injects_no_fault_and_changes_no_state(self):
        self.refused(BASE, "GD-11 injection is no action with a null profile", packages(
            lambda c: package(c, "GD-11")["injection"].update(profile="fis-pause")))
        for restoration in ("destructive", "persistent-manual"):
            with self.subTest(restoration):
                self.refused(BASE, "GD-11 is a tabletop, which injects no fault", packages(
                    lambda c, r=restoration: package(c, "GD-11")["restoration"].update({"class": r})))
        self.refused(BASE, "GD-11 mode is not tabletop", packages(lambda c: package(c, "GD-11").update(
            mode="rehearsal")))
        self.refused(BASE, "GD-11 binds the budgets [('alarm-delivery-time', 'unknown-write-tabletop')]", packages(
            lambda c: package(c, "GD-11")["hypothesis"][0].update(bound="alarm-delivery-time")))

    def test_a_committed_wave_abort_sends_its_abandon_only_after_the_authorization_lapsed_and_actuation_started(self):
        """A restart is delivered and retried only under a current authorization of its release, so a wave's abort
        starts actuation again once the authorization has lapsed and abandons after; a handoff's abort has no such
        guard and takes the order of the next test. Two cases leave that order. A transfer has no release, so one the
        gate admitted beside the wave is abandoned as GD-1's are, by an `Abandon` queued before actuation starts. A
        new gate holds no action until its rebuild and refuses an `Abandon` of one, so every `Abandon` waits for the
        rebuild. The clauses stand in the order the abort runs, and ahead of the lapse the text names no abandon but
        the transfer's. The transfers' abandons are queued with no tick between them, so they fit the loop's queue
        only under a handoff cap of at most its length, the number both texts state from `COMMANDS_MAX`. That cap
        bounds what a gate admitted and not what a rebuild restores, and every gate starts with a rebuild, so on
        every gate the operator counts the transfers and starts no actuation over more than the queue takes. A
        command still queued is dropped by a restart of the process alone, since `open_deploy` hands a reopened
        phase the queue, and that restart leaves actuation stopped, so the start stays behind the transfers'
        abandons."""
        aborts = {e["id"]: e["restoration"]["steps"].partition("On an abort")[2] for e in CTX["gamedays"]["entries"]}
        commanded = sorted(name for name, abort in aborts.items() if "`Abandon`" in abort)
        self.assertEqual(commanded, ["GD-1", "GD-12", "GD-13"])
        failover = ROOT / "crates/kestrike/src/failover"
        for code in ("pub const COMMANDS_MAX: usize = 64;",
                     "let commands = (self.deploy.take()).map_or_else(Vec::new, |deploy| deploy.commands);"):
            self.assertIn(code, (failover / "zone_loop/deploy.rs").read_text(encoding="utf-8"))
        staged = (failover / "rollout/gate.rs").read_text(encoding="utf-8").partition("    fn staged(")[2]
        staged = staged.partition("\n    }\n")[0]
        self.assertIn("if unverified >= MAX_HOSTS {", staged)
        self.assertNotIn("handoffs", staged)
        for name in commanded:
            if name != "GD-1":
                self.assertEqual(wave_abort_faults(package(CTX["gamedays"], name)), [], name)
            self.assertIn("is accounted for by its verification, read on the gate's record, before dispatch starts "
                          "again", aborts[name], name)
            self.assertTrue(aborts[name].endswith(
                "Deploy dispatch in the zone stays stopped until each abandoned action is accounted for "
                "(RB-emergency-stop step 4)."), name)

    def test_a_wave_abort_that_lacks_or_misplaces_one_clause_is_named_by_that_clause(self):
        """Each clause of the wave's abort is read by itself: the committed text without it lacks that clause alone,
        and the text with two neighbouring clauses exchanged holds the second ahead of the first. A plan that sends a
        handoff contradicts the abort's first sentence on handoffs. A sentence that abandons the wave's actions ahead
        of the lapse is named where it stands ahead of the stops and where it stands ahead of the start, with the
        command's name and without it: every clause is still there and in order."""
        for name in ("GD-12", "GD-13"):
            def faults(change, name=name):
                def edit(c):
                    steps = package(c, name)["restoration"]["steps"]
                    package(c, name)["restoration"]["steps"] = change(steps)
                return wave_abort_faults(package(packages(edit)["gamedays"], name))
            for mark in WAVE_ABORT:
                self.assertEqual(faults(lambda steps, mark=mark: steps.replace(mark, "")), [mark], name)
            for first, second in zip(WAVE_ABORT, WAVE_ABORT[1:]):
                def exchanged(steps, first=first, second=second):
                    return steps.replace(first, "\0").replace(second, first).replace("\0", second)
                self.assertEqual(faults(exchanged), [second], name)
            sending = packages(lambda c, name=name: package(c, name)["injection"].update(
                action=package(c, name)["injection"]["action"] + ", then a planned-handoff request for one shard"))
            self.assertEqual(wave_abort_faults(package(sending["gamedays"], name)), [HANDOFF_SENT], name)
            for ahead, early in (
                    ("On an abort, an operator first stops",
                     "On an abort, an operator abandons the wave's unreleased actions (`Abandon`) and then stops"),
                    ("The reconciler's actuation starts again only after those reads",
                     "An operator abandons the wave's unreleased actions. The reconciler's actuation starts again "
                     "only after those reads")):
                self.assertEqual(faults(lambda steps, ahead=ahead, early=early: steps.replace(ahead, early)),
                                 [ABANDON_EARLY], (name, ahead))

    def test_a_committed_handoff_abort_queues_every_abandon_in_one_batch_before_actuation_starts_again(self):
        """A handoff needs no authorization, so no authorization's end stops a handoff in GD-1's abort: the gate sends
        or retries an unreleased handoff on any tick that finds it deliverable. The marks stand in the order the abort
        runs, and the catalog holds no sentence that starts actuation before the batch is queued. The plan bounds
        what the gate admitted and not what its rebuild restored, so the operator counts the handoffs before the
        batch is queued. A command still queued is dropped by a restart of the process alone, and that restart
        leaves actuation stopped: the one start stays behind the batch."""
        abort = package(CTX["gamedays"], "GD-1")["restoration"]["steps"].partition("On an abort")[2]
        marks = ("stops the reconciler's actuation",
                 "Where one counts as queued, the operator restarts the reconciler's process with its actuation "
                 "still stopped",
                 "a reopened deploy phase takes the queued commands over (`ZoneLoop::open_deploy`)",
                 "an operator queues `Abandon` for every handoff the gate holds unreleased, by the ids its readback "
                 "lists (`Gate::unreleased`), in one batch",
                 "`ZoneLoop::command` queues the batch while the gate does not tick",
                 "The batch names no handoff that already verified",
                 "the loop's queue takes 64 commands (`COMMANDS_MAX`)",
                 "leaves at most two unreleased, so the batch fits the queue",
                 "Every gate's rebuild, at its opening as after a restart, restores each row of the controller's "
                 "action log, whatever the plan sent (`Gate::rebuild`)",
                 "before the batch is queued the operator counts the handoffs the readback lists",
                 "where they are more than 64, the batch does not fit the queue",
                 "the tick that takes a part of it can send a handoff of the rest (`ZoneLoop::deploy`)",
                 "actuation and dispatch stay stopped and the operator escalates to RB-emergency-stop's escalation "
                 "owner",
                 "Where the gate is new, as after a restart of the reconciler's process or a reopened deploy phase",
                 "the batch is queued only after that gate's rebuild from the controller's action log",
                 "a tick that decides an `Abandon` before the rebuild finds no action and refuses it",
                 "The reconciler's actuation starts again only once the batch is queued",
                 "a handoff needs no authorization",
                 "an unreleased transfer keeps its deliveries and its one retry until it verifies or is abandoned",
                 "That tick grades before it takes commands and sends only after them",
                 "an `Abandon` leaves it as it is",
                 "each other handoff of the batch is abandoned on that tick, before the phase can send or retry it")
        self.assertEqual(lacking(abort, marks), [])
        self.assertEqual(abort.count("actuation starts again"), 1)
        self.assertNotIn("then abandons", abort)
        self.assertNotIn("for every admitted handoff", abort)

    def test_a_committed_handoff_abort_waits_for_an_installed_waves_authorization_before_actuation_starts(self):
        """A handoff needs no authorization, but a wave the gate holds beside it does. `Gate::tick` takes the batch
        and then calls `Gate::advance`, which admits a wave candidate while the installed authorization is current,
        and `ZoneLoop::deploy` sends an admitted action from the tick after its admission. So where a wave is
        installed, GD-1's abort lets its authorization lapse, with dispatch stopped, before the one start of
        actuation."""
        abort = package(CTX["gamedays"], "GD-1")["restoration"]["steps"].partition("On an abort")[2]
        marks = ("the rebuild then restores the handoff unreleased.",
                 "Where the gate holds an installed wave, the operator also waits, with dispatch still stopped so "
                 "that the controller renews none, until that wave's authorization has lapsed",
                 "RB-emergency-stop step 1 reads the wave in flight and its `until_us`",
                 "while the authorization is current `Gate::advance` admits a wave candidate after the tick's "
                 "commands, so a first tick under it could admit a restart, which the tick after delivers",
                 "past the authorization's end the gate admits no wave action and delivers no restart of that "
                 "release (`Gate::deliverable`)",
                 "The reconciler's actuation starts again only once the batch is queued and any such authorization "
                 "has lapsed: a handoff needs no authorization",
                 "That tick grades before it takes commands and sends only after them")
        self.assertEqual(lacking(abort, marks), [])
        self.assertEqual(abort.count("actuation starts again"), 1)

    def test_a_committed_abort_stops_the_controllers_dispatch_first_and_accounts_for_each_command_sent(self):
        aborts = {e["id"]: e["restoration"]["steps"].partition("On an abort")[2] for e in CTX["gamedays"]["entries"]}
        for name in ("GD-1", "GD-12", "GD-13"):
            dispatch = aborts[name].find("dispatch at the deployment controller")
            actuation = aborts[name].find("stops the reconciler's actuation")
            self.assertTrue(0 <= dispatch < actuation, name)
            for mark in ("with the decision read for it", "counts as queued", "left queued",
                         "a restart of the reconciler's process keeps no queue"):
                self.assertIn(mark, aborts[name], name)
            self.assertNotIn("takes no command", aborts[name], name)
            self.assertIn("decides no command", aborts[name], name)
        admitted = aborts["GD-1"]
        for mark in ("reads each admitted handoff's outcome on its owner's report",
                     "is outside the gate's reach and can still transfer ownership after that read",
                     "The admitted handoffs stay unreleased meanwhile"):
            self.assertIn(mark, admitted)

    def test_a_committed_abort_that_keeps_a_hold_starts_actuation_again_before_the_hold_is_cleared(self):
        abort = package(CTX["gamedays"], "GD-5")["restoration"]["steps"].partition("On an abort")[2]
        self.assertEqual(lacking(abort, (
            "reads the store's replacement receipts and shard records before any restart",
            "starts the reconciler's actuation again with the operator zone hold in place",
            "the hold the drill set while it still stands",
            "an abort before the drill set it or after it cleared it",
            "the hold the operator sets by RB-zone-hold's directory edit before that start",
            "The first status after the start reads `holds.operator` true",
            "RB-control-plane's checks after a restart",
            "RB-zone-hold's two-person step clears it", "`holds.operator` false in the next status")), [])

    def test_a_committed_package_whose_restoration_stops_actuation_names_the_restarts_approvals(self):
        restart = ("the effect class and the approvals of RB-control-plane step 3 for a reconciler that actuates: "
                   + rd.TBD)
        entries = CTX["gamedays"]["entries"]
        stopping = [e["id"] for e in entries if "stops the reconciler's actuation" in e["restoration"]["steps"]]
        self.assertEqual(stopping, ["GD-1", "GD-2", "GD-3", "GD-4", "GD-5", "GD-7", "GD-8", "GD-10", "GD-12",
                                    "GD-13"])
        self.assertEqual([e["id"] for e in entries if restart in e["prerequisites"]], stopping)
        for e in entries:
            if e["id"] in stopping and e["id"] != "GD-7":
                self.assertEqual(e["prerequisites"][-1], restart, e["id"])

        def alone(c):
            e = package(c, "GD-8")
            e["prerequisites"] = [q if q == restart else q.replace(rd.TBD, "named in the filled package")
                                  for q in e["prerequisites"]]
            for budget in c["budgets"].values():
                budget["value"] = 50
        self.assertEqual(rd.check(BASE, packages(alone))["gamedays"]["GD-8"]["blocked"], [restart])

    def test_a_committed_package_whose_abort_sends_abandon_names_each_blocked_capability_the_abort_uses(self):
        """An abort that sends `Abandon` runs a deploy phase opened under the wave values, sends a gate command, names
        its actions by the gate's unreleased ids and reads each command's decision. It starts with the stop of the
        controller's dispatch, whose command RB-emergency-stop marks blocked. The runbooks mark each of the five
        blocked, so the package lists each among its blocked prerequisites, each in one text. Where a sent command is
        still queued the abort restarts the reconciler's process with its actuation still stopped; RB-control-plane
        step 3 knows a service that actuates only as one that continues at its start, so that start is a sixth
        blocked prerequisite. GD-1's request command is the handoff's, so its prerequisite names the `Abandon` path
        apart; the gate's command path that GD-12 and GD-13 list for their plans' commands is the one `Abandon`
        takes."""
        wave = ("the wave values (O-3) that open the deploy phase's gate (`rollout::Bounds::new`: `{wave_hosts}`, "
                "`{wave_handoffs}`, `{wave_window_us}`, `{wave_progress_us}`, `{wave_hold_alarm_us}`, "
                "`{wave_retry_us}` and `{wave_spacing_us}`), named in the filled package: " + rd.TBD)
        abandoning = []
        for e in CTX["gamedays"]["entries"]:
            if "`Abandon`" not in e["restoration"]["steps"].partition("On an abort")[2]:
                continue
            abandoning.append(e["id"])
            blocked = [p for p in e["prerequisites"] if p.endswith(": " + rd.TBD)]
            self.assertIn(wave, blocked, e["id"])
            for capability in ("the deploy gate's command path", "the gate's unreleased action ids",
                               "command's decision", "the controller's dispatch stop, which the abort uses (O-12)",
                               "a start of the reconciler's process with its actuation still stopped, which the "
                               "abort uses where a sent command counts as queued"):
                self.assertEqual(len([p for p in blocked if capability in p]), 1, (e["id"], capability))
        self.assertEqual(abandoning, ["GD-1", "GD-12", "GD-13"])
        handoff = package(CTX["gamedays"], "GD-1")["prerequisites"]
        self.assertIn("the deploy gate's command path for `Abandon` with its authentication, and the controller's "
                      "dispatch stop, which the abort uses (O-12): " + rd.TBD, handoff)

    def test_a_committed_reach_observes_the_operator_hold_and_the_batches_its_injection_sets(self):
        held = []
        for e in CTX["gamedays"]["entries"]:
            action, reach = e["injection"]["action"], e["oracle"]["reach"]
            if "operator zone hold" in action:
                held.append(e["id"])
                self.assertIn("`holds.operator` true", reach, e["id"])
                self.assertIn("`holds.operator` false", reach, e["id"])
            if "in batches" in action:
                self.assertIn("batch", reach, e["id"])
                self.assertIn("failed to inject", reach.rpartition("batch")[2], e["id"])
        self.assertEqual(held, ["GD-5"])
        reach = package(CTX["gamedays"], "GD-5")["oracle"]["reach"]
        for mark in ("and so does the status read before the first start request of every later batch",
                     "no batch of a partition after a batch of a later one",
                     "after the last batch is verified shows `holds.operator` false",
                     "before the first start request of any batch", "those batches and that order"):
            self.assertIn(mark, reach)

    def test_a_committed_reach_reads_its_state_before_each_submission_and_binds_the_injections_order(self):
        handoffs = package(CTX["gamedays"], "GD-1")["oracle"]["reach"]
        for mark in ("read before each submission name its target as its shard's standby",
                     "the first phase's request before every request of the second"):
            self.assertIn(mark, handoffs)
        rollback = package(CTX["gamedays"], "GD-13")["oracle"]["reach"]
        self.assertTrue(rollback.startswith("before each submission the drill reads"), rollback[:60])
        self.assertIn("the incompatible wave before the compatible one", rollback)

    def test_the_committed_store_outage_drill_reads_a_refused_bump_outside_the_report_and_names_a_held_restarts_ends(
            self):
        """A restart whose attempt bump the store refuses ends `Exit::Held` and hands over no final status: the host
        code builds one for a bump whose reply is unknown alone. So GD-6's reach asks the report for the drop phase's
        hold and the store principal's denied calls for the deny phase's, and the package claims no entry and no page
        for the refused hold. A held restart ends in its rerun's bump or in the takeover of the standby its shard
        record names, and the hypothesis and the expected outcome name both ends."""
        drill = package(CTX["gamedays"], "GD-6")
        reach, expected = drill["oracle"]["reach"], drill["oracle"]["expected"]
        for mark in ("in the deny phase the read of the store principal's denied calls shows the attempt bump of "
                     "that restart refused",
                     "in the drop phase the owner's report shows the restart refused at `bump` with `next` `hold` "
                     "and store class `unknown`"):
            with self.subTest("the reach", mark=mark):
                self.assertIn(mark, reach)
        with self.subTest("the reach asks no report for the refused hold"):
            self.assertNotIn("store class `refused`", reach)
        with self.subTest("what the package does not claim"):
            self.assertIn("a host report entry for the deny phase's refused hold, or a `hold-store` page on it: the "
                          "host code builds a held restart's final status for a bump whose reply is unknown alone "
                          "(`held_status` in `host/recover.rs`)", drill["not_claimed"])
        for mark in ("the restart the drill drove, held in each phase, ends in its rerun's bump at the version that "
                     "rerun reads or, where its shard record names a standby on another host, in that standby's "
                     "takeover",
                     "which commits one attempt above the record it read by its own exact-version write",
                     "and leaves the former owner no restart of the shard",
                     "a write that committed with its reply lost is adopted only through a reread after the outage "
                     "ends, ends in a same-host restart or is left behind by that takeover, never by acknowledgment "
                     "during it"):
            with self.subTest("the expected outcome", mark=mark):
                self.assertIn(mark, expected)
        with self.subTest("the hypothesis"):
            self.assertIn("; a held restart ends in its rerun's bump at the version that rerun reads or, where the "
                          "shard record names a standby on another host, in that standby's takeover by its own "
                          "exact-version write", drill["hypothesis"][3]["clause"])
        # The deny phase's read is a prerequisite the package lists, and step S1 of the runbook it names uses it.
        denied = [p for p in drill["prerequisites"] if p.startswith("the read of a principal's denied calls")]
        with self.subTest("the read the deny phase rests on"):
            self.assertEqual(denied, ["the read of a principal's denied calls, which RB-blocker step S1 uses for a "
                                      "refused write: " + rd.TBD])
            self.assertEqual(len(drill["prerequisites"]), rd.GAMEDAY_PREREQUISITES["GD-6"])
            self.assertIn("RB-hold-store", package(LIVE["gamedays"], "GD-6")["runbooks"])
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/recover.rs", "entry.held_restart().then(|| Status {"),
                           ("failover/report.rs", "activated && self.recovery.unknown_bump_hold() && *self == "
                            "diagnostic"),
                           ("failover/report.rs", "Some(RecoveryNext::Hold),\n                Some(StoreClass::"
                            "Unknown),\n            )\n    }"),
                           ("failover/flip.rs", "consumed(read, successor, None)"),
                           ("host/recover.rs", "if shard.owner == holder.host {\n        return if shard.attempts > "
                            "0 {\n            Role::Restart")):
            with self.subTest("the code the package is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_the_committed_unknown_write_tabletop_disclaims_no_fleet_run_the_fleet_judges(self):
        """The simulated fleet delivers the repeated nomination after a takeover write that did not commit and judges
        the retake: the rule names the witness the standby's agent addressed, and its live control drops the
        nomination and fails at the missing takeover. So the tabletop's `not_claimed` holds no entry that says the
        fleet does not deliver it, while its expected outcome keeps the choice the nomination starts."""
        tabletop = package(CTX["gamedays"], "GD-11")
        with self.subTest("what the tabletop does not claim"):
            self.assertEqual(tabletop["not_claimed"], ["a live unknown write, which staging cannot produce on purpose",
                                                       "how the system behaves, which the fleet world judges"])
        for stale in ("does not deliver the repeated nomination", "a fleet run of the writer's return"):
            with self.subTest("no package disclaims the fleet's run", stale=stale):
                self.assertEqual([e["id"] for e in CTX["gamedays"]["entries"]
                                  if any(stale in claim for claim in e["not_claimed"])], [])
        with self.subTest("the choice the nomination starts"):
            self.assertIn("the writer's return to its standby wait, where a repeated nomination starts the takeover "
                          "again, when it still names the predecessor owner and the writer standby",
                          tabletop["oracle"]["expected"])
        fleet = ROOT / "crates/kestrike/src/net/takeover_history_tests/fleet"
        for name, code in (("oracles.rs", "pub(crate) const TAKEOVER_RETAKEN: &str = "),
                           ("oracles.rs", "that host's agent addressed it no nomination witness for the shard that "
                            "names the target of the record that takeover read"),
                           ("oracles.rs", "if let Some(failed) = retake_verdict(report, &of_shard) {"),
                           ("restarting_tests.rs", "let report = planted(lost, Plant::DroppedNomination, 0);"),
                           ("restarting_tests.rs", 'assert_eq!(at, "no takeover after the standby wait");')):
            with self.subTest("the fleet's judgment of the repeated nomination", name=name, code=code):
                self.assertIn(code, (fleet / name).read_text(encoding="utf-8"))

    def test_a_committed_package_whose_runbooks_use_a_blocked_read_names_the_read_tools(self):
        readme = (ROOT / rd.RUNBOOKS / "README.md").read_text(encoding="utf-8")
        blocked = {"-".join(re.sub(r"[^a-z0-9 -]", "", title.lower()).split())
                   for title, body in re.findall(r"^### ([^\n]+)\n(.*?)(?=^#|\Z)", readme, re.M | re.S)
                   if rd.TBD in " ".join(body.split())}
        self.assertEqual(blocked, {"reading-the-reconciler-status", "reading-a-host-report", "reading-a-store-record"})
        try:
            index = json.loads((ROOT / rd.RUNBOOKS / "index.json").read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            self.fail(f"the runbook index does not load: {error}")
        files = {entry["id"]: entry["file"] for entry in index["entries"]}

        def owed(catalog, spelled=lambda text: text):
            # A package owes the prerequisite while a runbook it walks links a blocked section and no prerequisite of
            # it both names the read tools and carries the marker. The links are those `rd.cited_anchors` reads, as
            # in `makes`, so a link behind `./`, in angle brackets or with a title counts. `spelled` rewrites a
            # runbook's text ahead of the read, for a case that spells its links another way.
            found = []
            for e in catalog["entries"]:
                links = set()
                for slug in e["runbooks"]:
                    links |= rd.cited_anchors(spelled((ROOT / files[slug]).read_text(encoding="utf-8")))
                if links & blocked and not any(p.startswith(READ_TOOLS) and rd.TBD in p for p in e["prerequisites"]):
                    found.append(e["id"])
            return found
        self.assertEqual(owed(LIVE["gamedays"]), sorted(READ_TOOLS_EXEMPT))
        unmarked = copy.deepcopy(LIVE["gamedays"])
        handoff = package(unmarked, "GD-1")["prerequisites"]
        handoff[next(at for at, p in enumerate(handoff) if p.startswith(READ_TOOLS))] = READ_TOOLS
        self.assertEqual(owed(unmarked), ["GD-1", *sorted(READ_TOOLS_EXEMPT)])
        link = re.compile(r"\(README\.md#([a-z0-9-]+)\)")
        for label, spelled in (("links behind ./", lambda text: link.sub(r"(./README.md#\1)", text)),
                               ("links in angle brackets", lambda text: link.sub(r"(<README.md#\1>)", text)),
                               ("links with a title", lambda text: link.sub(r'(README.md#\1 "a section")', text))):
            with self.subTest(label):
                self.assertEqual(owed(unmarked, spelled), ["GD-1", *sorted(READ_TOOLS_EXEMPT)])
                self.assertEqual(owed(LIVE["gamedays"], spelled), sorted(READ_TOOLS_EXEMPT))

    def test_a_package_that_stops_or_restarts_hosts_carries_the_volume_guardrails_and_a_manual_restoration(self):
        for name in HOST_STOPPING:
            with self.subTest(name):
                for guard in GUARDS:
                    self.refused(BASE, f"{name} stops or restarts hosts, a partition or an AZ without the abort "
                                 "guardrails", packages(
                                     lambda c, name=name, guard=guard: package(c, name)["guardrail"].remove(guard)))
                self.refused(BASE, f"{name} stops or restarts hosts, which stay down until an operator step",
                             packages(lambda c, name=name: package(c, name)["restoration"].update(
                                 {"class": "automatic"})))
        only = rd.check(BASE, packages(lambda c: package(c, "GD-4").update(guardrail=list(GUARDS))))
        self.assertIn("GD-4", only["gamedays"])

    def test_a_package_names_the_owning_judge_the_grader_reruns_or_none(self):
        self.assertEqual({e["id"]: e["judge"] for e in CTX["gamedays"]["entries"] if e["judge"]},
                         {rd.RERUN: "scripts/gameday-judge.py"})
        for name, judge in (("GD-14", "scripts/gameday-judge.py"), ("GD-14", "scripts/stand-in-judge.py"),
                            ("GD-2", None), ("GD-2", "scripts/readiness.py")):
            expected = repr(rd.GAMEDAY_JUDGES.get(name))
            self.refused(BASE, f"{name} judge is not {expected}, the owning judge GAMEDAY_JUDGES fixes",
                         packages(lambda c, n=name, j=judge: package(c, n).update(judge=j)))
        self.refused(BASE, "entries are not", packages(lambda c: package(c, "GD-14").pop("judge")))

    def test_a_package_off_its_shape_is_refused(self):
        clause = {"clause": "x", "bound": None, "items": ["census-full-staging"]}
        for label, edit, message in (
                ("blank reach", lambda e: e["oracle"].update(reach=""), "names no reach of its intended fault"),
                ("blank expected", lambda e: e["oracle"].update(expected=" "), "and no expected outcome"),
                ("oracle key", lambda e: e["oracle"].update(extra="x"), "and no expected outcome"),
                ("mode type", lambda e: e.update(mode=["causal"]), "GD-9 mode is not causal"),
                ("mode", lambda e: e.update(mode="rehearsal"), "GD-9 mode is not causal"),
                ("foreign item", lambda e: e["hypothesis"][0].update(items=["support-model"]),
                 "hypothesis is no clause list"),
                ("empty items", lambda e: e["hypothesis"][0].update(items=[]), "hypothesis is no clause list"),
                ("blank clause", lambda e: e["hypothesis"][0].update(clause=" "), "hypothesis is no clause list"),
                ("clause key", lambda e: e["hypothesis"][0].pop("bound"), "hypothesis is no clause list"),
                ("unknown bound", lambda e: e["hypothesis"].append({**clause, "bound": "no-budget"}),
                 "hypothesis is no clause list"),
                ("bound type", lambda e: e["hypothesis"].append({**clause, "bound": 3}),
                 "hypothesis is no clause list"),
                ("no clause", lambda e: e.update(hypothesis=[]), "hypothesis is no clause list"),
                ("no guardrail", lambda e: e.update(guardrail=[]), "names no abort guardrail"),
                ("blank guardrail", lambda e: e.update(guardrail=[" "]), "names no abort guardrail"),
                ("one blank guardrail", lambda e: e["guardrail"].append(" "), "names no abort guardrail"),
                ("one blank not_claimed", lambda e: e["not_claimed"].append(" "), "GD-9 claim and not_claimed"),
                ("one blank item", lambda e: e["items"].append(" "), "package GD-9 grades no item"),
                ("injection key", lambda e: e["injection"].update(extra=1), "injection is no action"),
                ("restoration key", lambda e: e["restoration"].update(extra=1), "restoration is no class"),
                ("restoration class", lambda e: e["restoration"].update({"class": "manual"}),
                 "restoration is no class"),
                ("blank steps", lambda e: e["restoration"].update(steps=""), "restoration is no class"),
                ("blank action", lambda e: e["injection"].update(action=""), "injection is no action"),
                ("runbook", lambda e: e.update(runbooks=["RB-missing"]), "names a runbook the index lacks"),
                ("runbooks type", lambda e: e.update(runbooks={}), "names a runbook the index lacks"),
                ("class type", lambda e: e.update({"class": 3}), "GD-9 class is neither null nor a text"),
                ("blank claim", lambda e: e.update(claim=""), "GD-9 claim and not_claimed"),
                ("no not_claimed", lambda e: e.update(not_claimed=[]), "GD-9 claim and not_claimed"),
                ("blank not_claimed", lambda e: e.update(not_claimed=[" "]), "GD-9 claim and not_claimed"),
                ("prerequisites type", lambda e: e.update(prerequisites="none"), "GD-9 prerequisites"),
                ("blank prerequisite", lambda e: e.update(prerequisites=[""]), "GD-9 prerequisites"),
                ("no prerequisite", lambda e: e.update(prerequisites=[]), "GD-9 prerequisites"),
                ("prerequisite deleted", lambda e: e["prerequisites"].pop(), "GD-9 prerequisites"),
                ("prerequisite added", lambda e: e["prerequisites"].append("another"), "GD-9 prerequisites"),
                ("prerequisite repeated", lambda e: e["prerequisites"].__setitem__(1, e["prerequisites"][0]),
                 "GD-9 prerequisites"),
                ("entry key", lambda e: e.pop("runbooks"), "entries are not"),
                ("unknown class", lambda e: e.update({"class": "no-class"}), "GD-9 names class no-class")):
            with self.subTest(label):
                self.refused(BASE, message, packages(lambda c, edit=edit: edit(package(c, "GD-9"))))
        self.refused(BASE, "entries are not", packages(lambda c: c["entries"].reverse()))
        for label, edit, message in (
                ("budgets", lambda c: c.update(budgets=list(c["budgets"])), "budgets are not"),
                ("budget", lambda c: c["budgets"].update({"origin-load": ["unit", "meaning", "value"]}),
                 "budgets are not"),
                ("entries", lambda c: c.update(entries=5), "entries are not"),
                ("entry", lambda c: c["entries"].__setitem__(8, list(c["entries"][8])), "entries are not"),
                ("hypothesis", lambda c: package(c, "GD-9").update(hypothesis=5), "hypothesis is no clause list"),
                ("clause", lambda c: package(c, "GD-9")["hypothesis"].__setitem__(0, ["clause", "bound", "items"]),
                 "hypothesis is no clause list"),
                ("bound", lambda c: package(c, "GD-9")["hypothesis"][0].update(bound=["origin-load"]),
                 "hypothesis is no clause list"),
                ("injection", lambda c: package(c, "GD-9").update(injection=["action", "profile"]),
                 "injection is no action"),
                ("oracle", lambda c: package(c, "GD-9").update(oracle=["reach", "expected"]),
                 "oracle names no reach"),
                ("restoration", lambda c: package(c, "GD-9").update(restoration=["class", "steps"]),
                 "restoration is no class")):
            with self.subTest(label):
                self.refused(BASE, message, packages(edit))

    def test_the_catalog_head_and_budgets_are_fixed(self):
        for label, edit in (("catalog", lambda c: c.update(catalog="gamedays")), ("version", lambda c: c.update(
                version=0)), ("extra key", lambda c: c.update(extra=1)), ("no budgets", lambda c: c.pop("budgets")),
                ("no run rule", lambda c: c.pop("run_rule", None)),
                ("blank run rule", lambda c: c.update(run_rule=" "))):
            with self.subTest(label):
                self.refused(BASE, "the head is not", packages(edit))
        for label, edit in (
                ("negative", lambda c: c["budgets"]["origin-load"].update(value=-1)),
                ("zero", lambda c: c["budgets"]["origin-load"].update(value=0)),
                ("empty", lambda c: c.update(budgets={})), ("pruned", lambda c: c["budgets"].pop("origin-load")),
                ("no unit", lambda c: c["budgets"]["origin-load"].pop("unit")),
                ("unit", lambda c: c["budgets"]["origin-load"].update(unit="s")),
                ("blank meaning", lambda c: c["budgets"]["origin-load"].update(meaning=" ")),
                ("extra", lambda c: c["budgets"].update(extra={"unit": "s", "meaning": "x", "value": None}))):
            with self.subTest(label):
                self.refused(BASE, "budgets are not", packages(edit))

    def test_each_package_keeps_the_budget_bindings_and_the_fault_action_the_ticket_fixes(self):
        self.refused(BASE, "GD-2 binds the budgets [('re-enrollment-drain', 'host-loss-multi-shard-staging')]",
                     packages(unbind("GD-2", "origin-load", "host-loss-multi-shard-staging")))
        self.refused(BASE, "GD-7 binds the budgets [('re-enrollment-drain', 'control-plane-outage-staging')]",
                     packages(unbind("GD-7", "re-enrollment-drain", "reconciler-stop-staging")))
        for profile in ("fis-read-latency", "fis-unknown", None):
            with self.subTest(profile):
                self.refused(BASE, "GD-8 injection is no action with a fault-injection profile of the action "
                             "aws:ebs:pause-volume-io", packages(lambda c, profile=profile: package(
                                 c, "GD-8")["injection"].update(profile=profile)))
        self.refused(BASE, "GD-1 injection is no action with a null profile",
                     packages(lambda c: package(c, "GD-1")["injection"].update(profile="fis-pause")))
        fis = copy.deepcopy(CTX["fis"])
        fis["eligible_types"].pop("aws:ebs:pause-volume-io")
        self.refused(BASE, "GD-8 injection is no action", {**CTX, "fis": fis})

    def test_a_fault_injection_manifest_without_its_maps_is_refused_with_or_without_the_catalog(self):
        absent = {**CTX, "files": {**CTX["files"], "gamedays_sha256": None}, "gamedays": None}
        for fis in ({"profiles": "fis-pause", "eligible_types": {}}, {"profiles": {}}, [],
                    {"profiles": {"fis-pause": None}, "eligible_types": {}},
                    {**CTX["fis"], "profiles": {**CTX["fis"]["profiles"], "fis-unstated": None}}):
            with self.subTest(fis=fis):
                self.refused(BASE, "malformed fault-injection profiles: it holds no profiles map", {**CTX, "fis": fis})
                self.refused(edited(without_catalog), "malformed fault-injection profiles", {**absent, "fis": fis})

    def test_a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin(self):
        self.refused(edited(lambda r: item(r, "planned-handoff-staging").update(floor="retention")),
                     "GD-1 bounds a clause that grades the floor items ['planned-handoff-staging']")
        self.refused(edited(lambda r: item(r, "host-loss-multi-shard-safety").update(floor=None)),
                     "class host-loss-multi-shard holds no simulation safety floor item")
        self.assertIn("host-loss-multi-shard-staging-safety", rd.check(BASE, CTX)["floors"]["safety"])

    def test_a_package_keeps_its_staging_safety_items_and_no_other_on_the_safety_floor(self):
        for name, package_id, held in (("planned-handoff-staging-safety", "GD-1", []),
                                       ("reconciler-stop-staging-safety", "GD-7",
                                        ["control-plane-outage-staging-safety"])):
            with self.subTest(name):
                self.refused(edited(lambda r, name=name: item(r, name).update(floor=None)),
                             f"{package_id} holds the safety floor items {held}, not the items")
        self.refused(edited(lambda r: item(r, "census-full-staging").update(floor="safety")),
                     "GD-9 holds the safety floor items ['census-full-staging'], not the items []")
        on_floor = {i["id"] for i in BASE["items"] if i["floor"] == "safety" and i["kind"] == "staging"}
        self.assertEqual(on_floor, {i for held in rd.GAMEDAY_SAFETY.values() for i in held})

    def test_a_tabletop_item_is_invalidated_by_a_runbook_change(self):
        self.assertIn("runbook", item(BASE, "unknown-write-tabletop")["invalidators"])
        self.refused(edited(lambda r: item(r, "unknown-write-tabletop").update(invalidators=["revision", "catalog"])),
                     "GD-11 is a tabletop of a runbook, and its items ['unknown-write-tabletop'] lack the runbook "
                     "invalidator")

    def test_an_item_of_a_rehearsal_that_lists_a_runbook_is_invalidated_by_a_runbook_change(self):
        """A rehearsal carries out its runbooks' procedure, so a changed step changes what its run must show, while
        the package's digest reads no runbook file. The rule asks the label of a rehearsal that lists a runbook and
        of no other package by its list: a causal package states its expected outcome in its own entry, and a
        rehearsal with an empty list walks no runbook."""
        modes = {e["id"]: (e["mode"], e["runbooks"]) for e in LIVE["gamedays"]["entries"]}
        rehearsing = {name: runbooks for name, (mode, runbooks) in modes.items() if mode == "rehearsal" and runbooks}
        self.assertEqual(rehearsing, {"GD-1": ["RB-handoff"], "GD-5": ["RB-zone-hold", "RB-zone-return"],
                                      "GD-12": ["RB-wave"], "GD-13": ["RB-rollback", "RB-wave"]})
        owing = [i["id"] for i in RECORD["items"] if (i["source"] or "").partition(":")[2] in rehearsing]
        self.assertEqual(len(owing), 9)
        for name in owing:
            self.assertIn("runbook", item(RECORD, name)["invalidators"], name)

        def unlabeled(name):
            record = copy.deepcopy(RECORD)
            item(record, name)["invalidators"].remove("runbook")
            return record
        self.refused(unlabeled("az-loss-return-staging"), "GD-5 rehearses the runbooks ['RB-zone-hold', "
                     "'RB-zone-return'], and its items ['az-loss-return-staging'] lack the runbook invalidator", LIVE)

        causal = [i["id"] for i in RECORD["items"] if modes.get((i["source"] or "").partition(":")[2], ("", []))
                  == ("causal", ["RB-census"])]
        self.assertEqual(causal, ["census-full-staging"])
        self.assertNotIn("runbook", item(RECORD, "census-full-staging")["invalidators"])
        self.assertIn("GD-9", rd.check(RECORD, LIVE)["gamedays"])
        self.assertEqual(package(CTX["gamedays"], "GD-1")["runbooks"], [])
        listless = edited(lambda r: item(r, "planned-handoff-staging")["invalidators"].remove("runbook"))
        self.assertIn("GD-1", rd.check(listless, CTX)["gamedays"])

    def test_an_item_of_a_package_whose_oracle_reads_the_runbook_index_is_invalidated_by_a_runbook_change(self):
        indexed = sorted(e["id"] for e in CTX["gamedays"]["entries"] if rd.RUNBOOK_INDEX in e["oracle"]["expected"])
        self.assertEqual(indexed, ["GD-14"])
        for name in ("safety-alarm-routing-staging", "paging-route-drill-staging"):
            self.assertIn("runbook", item(BASE, name)["invalidators"], name)
        self.refused(
            edited(lambda r: item(r, "paging-route-drill-staging").update(
                invalidators=["revision", "catalog", "guardrail"])),
            "GD-14's oracle reads the runbook index, and its items ['paging-route-drill-staging'] lack the runbook "
            "invalidator")

        def reads_the_index(c):
            package(c, "GD-9")["oracle"]["expected"] += f"; each page names its entry of the {rd.RUNBOOK_INDEX}"
        self.assertNotIn("runbook", item(BASE, "census-full-staging")["invalidators"])
        self.refused(BASE, "GD-9's oracle reads the runbook index, and its items ['census-full-staging'] lack the "
                     "runbook invalidator", packages(reads_the_index))
        bound = edited(lambda r: item(r, "census-full-staging")["invalidators"].append("runbook"))
        self.assertIn("GD-9", rd.check(bound, packages(reads_the_index))["gamedays"])

    def test_the_rollback_refusal_items_are_invalidated_by_a_format_change_and_the_record_names_declared_formats(self):
        """`rollout::compatible` judges every format family, the exchanged ones beside the stored, in both directions
        over the builds' declared format sets, and GD-13's reach picks its two artifacts by those sets. A change to
        the format set so changes which pair injects, and the record names the declared formats as the package does."""
        reading = [e["id"] for e in CTX["gamedays"]["entries"] if "declared format set" in e["oracle"]["reach"]]
        self.assertEqual(reading, ["GD-13"])
        graded = [i for i in RECORD["items"] if i["source"] == "gameday:GD-13"]
        self.assertEqual([i["id"] for i in graded], ["rollback-refusal-staging", "rollback-refusal-staging-safety"])
        for i in graded:
            self.assertIn("format", i["invalidators"], i["id"])
        self.assertIn("a rollback whose declared formats are incompatible", package(CTX["gamedays"], "GD-13")["claim"])
        meaning = RECORD["classes"]["rollback-refusal"]["meaning"]
        criterion = item(RECORD, "format-set")["criterion"]
        self.assertIn("whose declared formats are incompatible is refused before any restart", meaning)
        self.assertIn("reads every format version the target declares it writes and the target reads theirs, in "
                      "every family, stored or exchanged", criterion)
        for text in (meaning, criterion):
            self.assertNotIn("stored formats", text)

    def test_the_committed_fire_drill_links_only_the_revision_of_an_entry_a_met_rehearsal_verified(self):
        """The index checks `verified_revision` for its commit shape alone and keeps a rehearsal that was not MET on
        a DRAFT entry, so a DRAFT entry can hold a revision. The drill's prerequisite and its expected outcome ask
        the entry's status, one of the two a MET rehearsal gives, beside the revision."""
        self.assertEqual(list(rd.VERIFIED), [s for s in rd.STATUSES if s != "DRAFT"])
        met = " or ".join(rd.VERIFIED)
        self.assertEqual(met, "VERIFIED or VERIFIED WITH LIMITATIONS")
        drill = package(CTX["gamedays"], "GD-14")
        self.assertEqual(drill["prerequisites"][-1], "the pinned runbook index holds, for every runbook a drilled "
                         f"alarm's catalog row names, an entry whose `status` is {met}, with its `verified_revision`: "
                         + rd.TBD)
        self.assertIn("the revision the pinned runbook index records as that entry's `verified_revision`, the "
                      f"entry's `status` being {met}, and a page whose link is missing, names another runbook or "
                      "names a revision other than a verified one fails the objective", drill["oracle"]["expected"])
        self.assertEqual(len(drill["prerequisites"]), rd.GAMEDAY_PREREQUISITES["GD-14"])

    def test_a_package_item_is_invalidated_by_a_guardrail_and_by_the_manifest_of_its_profile(self):
        for name, package_id, label, owed in (
                ("census-full-staging", "GD-9", "guardrail", ["guardrail"]),
                ("unknown-write-tabletop", "GD-11", "guardrail", ["guardrail"]),
                ("volume-impairment-hold-staging-safety", "GD-8", "manifest", ["guardrail", "manifest"])):
            with self.subTest(name):
                self.assertIn(label, item(BASE, name)["invalidators"])
                self.refused(edited(lambda r, n=name, gone=label: item(r, n)["invalidators"].remove(gone)),
                             f"{package_id} items ['{name}'] lack the invalidators {owed}")

    def test_the_base_context_checks_when_the_committed_catalog_names_a_runbook(self):
        live = copy.deepcopy(LIVE)
        package(live["gamedays"], "GD-11")["runbooks"] = [SLUG]
        with mock.patch.object(support, "LIVE", live):
            ctx = state()
        self.assertEqual(rd.check(BASE, ctx)["verdict"], "NOT READY")

    def test_a_catalog_file_that_holds_no_object_is_refused(self):
        for data, parsed in ((b"null", None), (b"[]", [])):
            ctx = {**CTX, "files": {**CTX["files"], "gamedays_sha256": data}, "gamedays": parsed}
            pinned = edited(lambda r, d=data: r["pins"].update(gamedays_sha256=hashlib.sha256(d).hexdigest()))
            self.refused(pinned, "the head is not", ctx)

    def test_set_budgets_and_met_prerequisites_unblock_the_packages(self):
        report = rd.check(BASE, packages(ready))
        self.assertEqual(report["open"]["gamedays"],
                         ["GD-11 is blocked: it names no runbook to walk", rd.STANDING["gamedays"]])
        self.assertEqual(report["gamedays"]["GD-11"]["blocked"], ["it names no runbook to walk"])
        self.assertEqual(report["gamedays"]["GD-2"]["blocked"], [])
        self.refused(edited(lambda r: r["gates"]["gamedays"].update(lifted=True)),
                     "gate gamedays is lifted while GD-11 is blocked: it names no runbook to walk", packages(ready))
        self.assertNotIn("budgets", report["open"])
        self.assertEqual(report["gamedays"]["GD-8"]["blocked"], [])

    def test_a_package_lists_exactly_its_missing_prerequisites_and_its_own_null_budgets(self):
        missing = package(CTX["gamedays"], "GD-2")["prerequisites"][1]

        def mixed(c):
            e = package(c, "GD-2")
            e["prerequisites"] = [p.replace(rd.TBD, "named in the filled package") if p != missing else p
                                  for p in e["prerequisites"]]
            c["budgets"]["origin-load"]["value"] = 50
        report = rd.check(BASE, packages(mixed))
        self.assertEqual(report["gamedays"]["GD-2"]["blocked"], [missing, "budget re-enrollment-drain is null"])
        self.assertEqual(report["open"]["budgets"], [f"budget {b} is null" for b in BUDGETS if b != "origin-load"])

        prerequisites = package(CTX["gamedays"], "GD-2")["prerequisites"]
        self.assertEqual(len(prerequisites), rd.GAMEDAY_PREREQUISITES["GD-2"])
        self.assertEqual(len(prerequisites), 6)
        unbound = prerequisites[4]
        self.assertTrue(unbound.startswith("the run's evidence is bound to sources its judge can check"), unbound)

        def evidence_unbound(c):
            ready(c)
            e = package(c, "GD-2")
            e["prerequisites"][4] = unbound
        self.assertEqual(rd.check(BASE, packages(evidence_unbound))["gamedays"]["GD-2"]["blocked"], [unbound])

        linked = [e["id"] for e in CTX["gamedays"]["entries"] if "`verified_revision`" in e["oracle"]["expected"]]
        self.assertEqual(linked, ["GD-14"])
        unverified = package(CTX["gamedays"], "GD-14")["prerequisites"][-1]
        self.assertTrue(unverified.startswith("the pinned runbook index holds, for every runbook a drilled alarm's "
                                              "catalog row names, an entry whose `status` is"), unverified)

        def index_unverified(c):
            ready(c)
            package(c, "GD-14")["prerequisites"][-1] = unverified
        self.assertEqual(rd.check(BASE, packages(index_unverified))["gamedays"]["GD-14"]["blocked"], [unverified])

        zone_return = package(CTX["gamedays"], "GD-5")["prerequisites"]
        self.assertEqual(len(zone_return), rd.GAMEDAY_PREREQUISITES["GD-5"])
        blocked = zone_return[3:]
        self.assertTrue(blocked[0].startswith(READ_TOOLS), blocked[0])
        self.assertIn("RB-zone-return step 3", blocked[1])

        def return_blocked(c):
            ready(c)
            package(c, "GD-5")["prerequisites"][3:] = blocked
        self.assertEqual(rd.check(BASE, packages(return_blocked))["gamedays"]["GD-5"]["blocked"], blocked)

        def met(c):
            for e in c["entries"]:
                e["prerequisites"] = [p.replace(rd.TBD, "named in the filled package") for p in e["prerequisites"]]
        self.assertEqual(rd.check(BASE, packages(met))["gamedays"]["GD-7"]["blocked"],
                         ["budget re-enrollment-drain is null"])

    def test_an_unpinned_catalog_keeps_the_budgets_gate_open(self):
        unpinned = edited(lambda r: r["pins"].update(gamedays_sha256=None))
        report = rd.check(unpinned, packages(ready))
        self.assertEqual(report["open"]["budgets"], ["pin gamedays_sha256 is null, so the record pins no budget "
                                                     "value"])
        self.refused(edited(lambda r: r["pins"].update(gamedays_sha256=None),
                            lambda r: r["gates"]["budgets"].update(lifted=True)), "gate budgets is lifted while",
                     packages(ready))

    def test_an_absent_catalog_lists_no_package_and_keeps_its_gates_open(self):
        ctx = {**CTX, "files": {**CTX["files"], "gamedays_sha256": None}, "gamedays": None}
        self.refused(edited(lambda r: r["pins"].update(gamedays_sha256=None)), "class host-loss-multi-shard cites "
                     "gameday:GD-2, which names no package of the game-day catalog", ctx)
        report = rd.check(edited(without_catalog), ctx)
        self.assertEqual(report["gamedays"], {})
        self.assertEqual(report["open"]["budgets"], ["the game-day catalog verification/readiness/gamedays.json is "
                                                     "absent, so no budget value is set"])
        self.assertEqual(report["open"]["gamedays"], ["pin gamedays_sha256 is null, so the record pins no "
                                                      "verification/readiness/gamedays.json"])
        for name in ("gamedays", "budgets"):
            self.refused(edited(without_catalog, lambda r, n=name: r["gates"][n].update(lifted=True)),
                         f"gate {name} is lifted while", ctx)

    def test_a_citation_of_a_package_needs_the_catalog(self):
        absent = copy.deepcopy(CTX)
        absent["gamedays"] = None
        absent["files"] = {**absent["files"], "gamedays_sha256": None}
        self.refused(edited(lambda r: r["pins"].update(gamedays_sha256=None)), "class host-loss-multi-shard cites "
                     "gameday:GD-2", absent)
