"""Texts of the committed runbooks and of the code they describe, each pinned beside the other.

The cases cover the cap raise and the census read, the emergency stop, the store runbook's watermark
log, the activation and the retirement behind it, and the guides' reading of a roll that is due."""

from readiness_tests.support import *


class Runbooks(RunbookCase):
    def census_row(self, name):
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        row = re.search(rf"^\| {name} \|.*$", census, re.M)
        assert row is not None, name
        return row.group()

    def test_a_committed_cap_raise_proves_the_directory_file_by_its_time_its_version_and_no_refusal(self):
        proof = self.step("RB-census.md", 3).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("`observed_at_us` is later than the last modification of `{directory_file}`",
                     "its `directory_version` is non-null and equals the file's `version`",
                     "no shard reads `Unobserved` with source `Succession` or `Directory`"):
            self.assertIn(mark, proof)
        failed = self.step("RB-census.md", 3).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("The directory proof fails: stop.",
                     "Where `directory_version` reads null, or a shard reads `Unobserved` with source `Succession` "
                     "or `Directory`, the tick refused the file: follow the rule of "
                     "[editing the directory file](README.md#editing-the-directory-file) for a refused file first",
                     "Where the document is older than the file's last modification, or reads another "
                     "`directory_version` than the file's `version`, the next tick rereads the file: read the proof "
                     "again on its document"):
            self.assertIn(mark, failed)
        self.assertIn("`{directory_file}`, its modification time and its `version` for the target proof",
                      self.census_row("Required access"))

    def test_a_committed_cap_raise_reads_the_gate_in_its_fields_form_and_takes_done_for_a_last_color_alone(self):
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("The check passes on `gate` null;",
                     "on `gate.state` `Idle`, which the gate gives only while no wave is installed and no action is "
                     "unreleased",
                     "on `gate.state` `Done` where the controller's record shows the installed color to be the last "
                     "of its release's color order and no action is unreleased",
                     "never reads `Idle` again in that process",
                     "a `Done` of a release with a color left is a wave in flight, as is `Admitting` or `Verifying`",
                     "`Held` and `Halted` do not show whether a wave is installed, and the restart drops a latched "
                     "halt",
                     "return once `gate.state` reads `Idle`, or `Done` for the release's last color"):
            self.assertIn(mark, raised)
        self.assertNotIn("`idle`", raised)
        self.assertIn("and of the installed release's color order and its colors done: `" + rd.TBD,
                      self.census_row("Required access"))

    def test_a_committed_cap_raise_accounts_for_each_abandon_the_controller_sent_ahead_of_the_restart(self):
        # An `Abandon` frees its action's slot and cancels no request, and the controller can send one with no
        # emergency stop in progress. The gate then reads `Idle` or `Done` over a request that can still withdraw
        # its owner, so the check reads the controller's action log and passes only on abandons accounted for,
        # at the first check and, with the decisions of the commands sent before the stop, at the second.
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("An `Abandon` needs no emergency stop: the controller can send one by itself, and it frees "
                     "the action's slot and cancels no request ([RB-emergency-stop](RB-emergency-stop.md) step 1)",
                     "So the check also reads the controller's action log for every `Abandon` it sent for the "
                     f"zone: `{rd.TBD}`, as that step reads it",
                     "Each is accounted for where the evidence of a run of RB-emergency-stop step 4 holds a proof "
                     "for its action, where the evidence of [RB-wave](RB-wave.md) step 7 holds the target proof it "
                     "was sent under, or where one of the three proofs of RB-emergency-stop step 4's Action shows "
                     "for its action now",
                     "One that is not is an abandoned action whose request can still withdraw its owner: stop here "
                     "and return once such a proof shows",
                     "An accepted `Abandon` among those decisions is one of that read, and the second check passes "
                     "only where it is accounted for"):
            with self.subTest("the check reads the abandons", mark=mark):
                self.assertIn(mark, raised)
        with self.subTest("the log's read stands ahead of the step's own stop, and the decisions' rule behind it"):
            order = [raised.find(mark) for mark in (
                "So the check also reads the controller's action log",
                "Otherwise stop the zone's deploy dispatch at the controller",
                "An accepted `Abandon` among those decisions")]
            self.assertEqual(order, sorted(order))
            self.assertNotIn(-1, order)
        with self.subTest("the access row holds the log's read"):
            self.assertIn("the read of the controller's action log for each `Abandon` it sent for the zone, as "
                          f"[RB-emergency-stop](RB-emergency-stop.md) step 1 reads it: `{rd.TBD}`",
                          self.census_row("Required access"))
        stop = self.step("RB-emergency-stop.md", 1).partition("**Action:**")[2].partition("- **Expected")[0]
        for mark in ("An abandon frees its action's slot and cancels no request, so one the controller sends by "
                     "itself adds an action step 4 must account for",
                     "read the controller's action log for every `Abandon` it sent for the zone before the stop "
                     "that no earlier run of step 4 accounted for",
                     f"That readback is `{rd.TBD}`"):
            with self.subTest("the emergency stop's step 1 states what the check cites", mark=mark):
                self.assertIn(mark, stop)
        account = self.step("RB-emergency-stop.md", 4).partition("**Action:**")[2].partition("- **Expected")[0]
        with self.subTest("the account's Action holds three proofs"):
            self.assertEqual([f" {n}. " in account for n in (1, 2, 3, 4)], [True, True, True, False])
        abandon = self.step("RB-wave.md", 7).partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        with self.subTest("an approved abandon goes out under a proof that ends its request"):
            self.assertIn("under each proof the action's request can no longer withdraw its owner", abandon)

    def test_a_committed_cap_raise_holds_the_controllers_dispatch_stopped_from_the_gate_check_to_the_restart(self):
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("That read holds for its tick alone",
                     "A `gate` that reads null needs no more: the loop then holds no deploy phase and refuses every "
                     "command",
                     "While `gate` reads non-null the loop accepts a controller's command at any time and decides it "
                     "on a later tick (`ZoneLoop::command`)",
                     "a `Start` sent after the read is either discarded undecided by the restart, or decided first, "
                     "and the restart then finds a wave in flight",
                     "On a non-null `gate` the check asks one thing more: no emergency stop of the zone waits at its "
                     "accounts ([RB-emergency-stop](RB-emergency-stop.md) step 4)",
                     "`Gate::unreleased` leaves out an abandoned action",
                     "the gate reads `Idle` or `Done` while a request of that action can still withdraw its owner",
                     "Where the check passes on a non-null `gate`, read first whether the zone's dispatch is already "
                     f"stopped and which procedure stopped it: `{rd.TBD}`",
                     "Where another procedure stopped it, stop here and leave it stopped",
                     "Otherwise stop the zone's deploy dispatch at the controller "
                     "with `{controller_stop}`, as [RB-emergency-stop](RB-emergency-stop.md) step 1 names it",
                     "take the check again on a document that follows the deploy phase which decided the last "
                     "command sent before the stop, with the decision read of every command sent before the stop",
                     "A document's `gate` is the outcome of the last deploy phase that ran before its tick "
                     "(`fn status` in `failover/zone_loop/deploy.rs`)",
                     "the document of the tick whose deploy phase decides a command still shows the gate from "
                     "before it",
                     "An accepted `Start`, `Rollback` or `Handoff` among those decisions fails the second check, "
                     "whatever the document reads",
                     "The decision reads the same where the command installed a wave or admitted a transfer and "
                     "where it repeats one the gate already holds",
                     "the gate accepts a `Start` or `Rollback` of the installed release under the installed "
                     "authorization, or of an earlier color of that release, and changes nothing",
                     "it answers a repeated `Handoff` with the action its first copy admitted (`Gate::start`, "
                     "`Gate::command`)",
                     "this step does not tell a repeat from an install and fails on both",
                     "A repeat leaves the gate as the first check read it, so behind one that return is due at once "
                     "and the repeat costs one more pass of this step",
                     "Keep the dispatch stopped through the restart and resume the dispatch from the stop this "
                     "step set after the first document that follows",
                     "Where the second check does not pass, a command went out ahead of the stop: this step has "
                     "sent no `Abandon`, so resume the dispatch from the stop this step set, stop here"):
            self.assertIn(mark, raised)
        with self.subTest("the step resumes the dispatch, and a stop is not resumed"):
            self.assertNotIn("resume the stop", raised)
        with self.subTest("a tick after the stop does not bind the document to the commands' deploy phase"):
            self.assertNotIn("on the document of a tick after the stop", raised)
        with self.subTest("an accepted decision does not show that its command installed or admitted anything"):
            self.assertNotIn("behind it a wave is installed or a transfer was admitted", raised)
        for unowned in ("resume it after the first document that follows", "so resume the dispatch, stop here"):
            with self.subTest("the step resumes no stop it did not set", unowned=unowned):
                self.assertNotIn(unowned, raised)
        stop = self.step("RB-emergency-stop.md", 1).partition("**Action:**")[2].partition("- **Expected")[0]
        self.assertIn("stop the zone's deploy dispatch at the deployment controller", stop)
        self.assertIn("with `{controller_stop}`, the controller's command the operator file names", stop)
        self.assertIn("where that check passes on a non-null `gate`, the controller's stop of the zone's deploy "
                      "dispatch, `{controller_stop}`, and its resume", self.census_row("Required access"))
        self.assertIn("and the read of whether that dispatch is already stopped and of the procedure that stopped "
                      f"it: `{rd.TBD}`", self.census_row("Required access"))

    def test_a_committed_census_read_takes_each_shards_owner_and_need_from_its_records(self):
        confirm = self.step("RB-census.md", 2)
        action = confirm.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("read the shard record `shard#<shard>` and the record of its active volume",
                     "(README.md#reading-a-store-record)",
                     "The shard record names the owner; the row does not",
                     "A `NoCandidate` row prints a null `target` and no `need`",
                     "An `Enrolling` row with `CensusFull` prints `need` `Standby`",
                     "holds another tenure than the record's and can name an earlier owner",
                     "Take a `NoCandidate` row's need from the two records as the `need-fresh` row of "
                     "[RB-route-standby-capacity](RB-route-standby-capacity.md) takes it",
                     "read the owner entry of the owner the record names"):
            self.assertIn(mark, action)
        guide = (ROOT / rd.RUNBOOKS / "RB-route-standby-capacity.md").read_text(encoding="utf-8")
        row = re.search(r"^\| `need-fresh` \|.*$", guide, re.M)
        assert row is not None
        self.assertIn("take the need as `need_of` does", row.group())
        deviation = confirm.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("an owner does not serve and the shard's need is not fresh: open [RB-blocker](RB-blocker.md)",
                     "A row the records leave undecided between the two needs is recorded undecided",
                     "where its owner does not serve, open [RB-blocker](RB-blocker.md) for it as well"):
            self.assertIn(mark, deviation)
        self.assertIn("`{store_read_role}` (the census read of step 1 and the shard and volume records of step 2)",
                      self.census_row("Required access"))

    def test_a_committed_census_read_takes_the_owner_entry_at_the_records_volume_and_tenure(self):
        action = self.step("RB-census.md", 2).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("A report holds one entry for each volume",
                     "take the entry whose `entries.shard` is the shard, whose `entries.volume` is the record's "
                     "active volume and whose `entries.tenure` reads the record's `(g, 2E)`",
                     "that entry reads `entries.serving` `serving`",
                     "One host's report can hold an entry of an earlier tenure of the shard beside it, on another "
                     "volume, and that entry can still read `serving`",
                     "it does not show that the record's owner serves",
                     "Where the report holds no entry at the record's volume and tenure, or that entry reads "
                     "another state, read the owner as not serving"):
            self.assertIn(mark, action)
        self.assertNotIn("(README.md#reading-a-host-report)): `entries.serving` `serving`", action)
        guide = (ROOT / rd.RUNBOOKS / "RB-route-ownership.md").read_text(encoding="utf-8")
        self.assertIsNotNone(re.search(r"^\| `stale-serving` \|", guide, re.M))

    def test_a_committed_cap_raise_admits_a_full_census_under_a_null_cap_below_and_passes_unlisted_entries(self):
        census = " ".join((ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8").split())
        code = census.partition("## What the code does")[2].partition("### Step 1:")[0]
        for mark in ("The cap counts every entry of the census",
                     "A later directory may leave a shard out",
                     "The survey reads the records of listed shards alone",
                     "Each tick that plans steps gives one of them a release, as the plan's last step",
                     "the entries taking turns in shard order by the tick number",
                     "(DIRECTORY-SCOPE, `Zone::release_outside` in `failover/zone_loop/plan.rs`)",
                     "behind the steps of the listed shards and the retirement of displaced volumes, on a write "
                     "they leave (`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`)",
                     "The release drops the entry exactly where `Census::released` does",
                     "while its shard's record names a standby or holds the entry's `(g, owner, E)`",
                     "or while its host, another host than the owner, holds a live attach of the record's active "
                     "volume and does not read lost",
                     f"On this tree the release takes `StandbyGate`, so no process runs it (`{rd.TBD}`)",
                     "a shard the directory lists reads `CensusFull` under a cap at or above the directory's shard "
                     "count only while such entries hold places",
                     "they number `census` less the shard rows that print a `target`"):
            self.assertIn(mark, code)
        raised = self.step("RB-census.md", 3)
        before = raised.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("the cap is below the directory's shard count, which `cap_below` shows by reading non-null",
                     "or `census` reads at least `cap` and a shard row reads `CensusFull`;"):
            self.assertIn(mark, before)
        self.assertNotIn("by the owner's decision", before)
        action = raised.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("Where `cap_below` reads null and the census is full",
                     "removing the field gives the directory's shard count again and leaves the census full",
                     "Set the explicit value in both cases",
                     "Whatever `cap_below` reads, the new value is at least the directory's shard count plus the "
                     "entries of shards the directory does not list",
                     "The cap counts every entry, those among them (What the code does). On a document with no "
                     "`Unobserved` row, `census` less the shard rows that print a `target` is the number of all "
                     "unlisted entries, those the census's own rule frees included",
                     "An `Unobserved` row prints a null `target` whatever entry its shard holds (`plan` in "
                     "`failover/zone_loop/plan.rs`)",
                     "this step's target proof admits one of source `Store`",
                     "the difference reads above that number by one for each such row whose shard holds an entry",
                     "on such a document take the number from the census record's read below alone",
                     "it bounds the kept ones from above and does not count them",
                     "that the census keeps",
                     "An unlisted entry that the rule frees is no reason for a raise",
                     "Each tick that plans steps gives one unlisted entry a release step, and the turns run over "
                     "every unlisted entry in shard order, the kept ones included",
                     "over an unchanged census, `n` such ticks in a row give each of `n` unlisted entries one turn "
                     "(`Zone::release_outside` in `failover/zone_loop/plan.rs`)",
                     "A turn on an entry the rule frees drops it, on a write the listed shards leave, and its "
                     "place then admits a listed shard; a turn on a kept entry releases none",
                     "Read the census record and, for each unlisted entry, its shard record and that record's "
                     "active volume record, and count the entries the rule keeps",
                     "until the gate opens every unlisted entry stays, and the count is all of them",
                     "Under that value every shard the directory lists can hold an entry once the entries the rule "
                     "frees have left, so no order of admission and no later need leaves one of them refused",
                     "Where the cap is at or above the directory's shard count and the rule frees every unlisted "
                     "entry, do not raise it",
                     "Removing the field is enough only where no such entry stands",
                     "Where one does, the shard count falls short by their number",
                     "Under a non-null `cap_below` a raise to the shard count leaves up to that many listed shards "
                     "reading `CensusFull`",
                     "A kept entry stays until its shard's record changes or, where its host's live attach of the "
                     "record's active volume is what keeps it, until that attach ends or the loop reads the host "
                     "lost",
                     "the release counts a host it reads lost as holding no live attach (`Reconciler::release`, "
                     "with the loss evidence of `Tick::lost` in `failover/zone_loop/actuate.rs`)",
                     "No operator act of this runbook moves any of the three",
                     "this raise is irreversible"):
            self.assertIn(mark, action)
        with self.subTest("the count of step 3 stands under the condition What the code does gives it"):
            self.assertNotIn("(What the code does). `census` less the shard rows", action)
        for gone in ("No rule releases such an entry", "no rule releases it",
                     "the plan releases an entry only of a shard the directory lists",
                     "and they number `census` less the shard rows that print a `target`. An unlisted",
                     "the plan releases one such entry on each tick that plans steps",
                     "A kept entry stays until its shard's record or its host's attach changes"):
            self.assertNotIn(gone, census)

    def test_a_committed_census_runbook_applies_to_a_full_census_under_a_null_cap_below(self):
        applies = self.census_row("Applies to / excludes")
        for mark in ("A zone whose standby census lists `population_cap` shards;",
                     "a configured cap below the zone's shard count;",
                     "a census that is full under a cap at or above the directory's shard count, where `cap_below` "
                     "reads null because entries of shards the directory does not list hold places (step 3)",
                     "Excludes a shard with a slot that cannot attach ([RB-attach-slots](RB-attach-slots.md))"):
            self.assertIn(mark, applies)

    def test_a_committed_cap_raise_takes_no_value_below_a_place_for_every_listed_shard(self):
        raised = self.step("RB-census.md", 3)
        action = raised.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("This step takes no smaller value, because the operator cannot fix which shards a smaller one "
                     "admits",
                     "the plan takes the shards that have no census entry in its own order: a fresh need first, "
                     "then the longer `exposure_us`, then the owner with more shards past `E = 0` that lack a "
                     "live named standby whose pair is enrolled, then the lower shard number",
                     "Each one whose candidate passes the planner's other checks takes a place, until the census "
                     "reaches the cap (`plan` and `Zone::admit` in `failover/zone_loop/plan.rs`)",
                     "A shard that comes to need a standby between the approver's read and the restart, or after "
                     "it, takes its turn in that order, a fresh need ahead of every row read before",
                     "the order holds no place for a start that opens a new attach",
                     "in a tick where the attach window is spent (`attach_starts_per_window` new starts within "
                     "`attach_window_us`, 16 within 600 s by default), or where `holds.operator` or "
                     "`holds.zone_host` reads true, the plan passes that start over and counts no place for it",
                     "a later row whose candidate holds a live attach of its active volume takes the place",
                     "No status field names that limit",
                     "A smaller value can so admit an entry nobody agreed to and leave an intended shard refused, "
                     "with `census-refused-full` still firing",
                     "A cap the owner keeps below the shard count is step 4's"):
            self.assertIn(mark, action)
        for gone in ("smaller raise", "the raise is sized for", "the raise is meant to help"):
            self.assertNotIn(gone, raised)
        before = raised.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("the census entries it admits, which can be one for every shard the directory lists (Action) "
                     "and which a later lower cap leaves listed",
                     "read them first for each shard row that reads `CensusFull`"):
            self.assertIn(mark, before)
        self.assertIn("A cap raise (step 3): `census-refused-full` and `census-cap-below-shards` stop;",
                      self.census_row("Verification"))
        kept = self.step("RB-census.md", 4)
        self.assertIn("the owner keeps a cap below the shard count",
                      kept.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        self.assertIn("`census-cap-below-shards` keeps firing while it holds",
                      kept.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])

    def test_a_committed_cap_raise_stops_before_the_edit_where_it_needs_a_cap_above_4096(self):
        raised = self.step("RB-census.md", 3)
        action = raised.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("A census holds at most 4096 entries, and the service refuses a `population_cap` above 4096",
                     "it exits 2 at its start, and the unit starts it again after no exit of 2, so the zone has no "
                     "reconciler until the previous file is back",
                     "(`MAX_SLOTS` in `failover/standbys.rs`, `ZoneConfig::validate`;",
                     "(../../agents/reconciler.md#deployment)",
                     "Where the value this step needs is above 4096, as it is once the directory's shard count and "
                     "the unlisted entries the census keeps pass it together, stop before the edit and escalate to "
                     "`{escalation_owner}`",
                     "no cap then admits every listed shard until one of those entries leaves by the census's own "
                     "rule"):
            self.assertIn(mark, action)
        holds = raised.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("the new value is above 0 and at most 4096 (`ZoneConfig::validate`)", holds)
        guide = (ROOT / "docs/agents/reconciler.md").read_text(encoding="utf-8")
        deployment = " ".join(guide.partition("\n## Deployment\n")[2].split())
        self.assertIn("The unit restarts the service after every exit except 2, 3 and 4", deployment)
        unit = (ROOT / "crates/kestrike-reconciler/kestrike-reconciler.service").read_text(encoding="utf-8")
        self.assertIn("RestartPreventExitStatus=2 3 4", unit)

    def test_a_committed_cap_raise_reads_placement_for_a_standby_need_alone_and_declares_the_capacity_reads(self):
        self.assertIn(" 4. sits in another partition and another color than the owner", self.capacity())
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("as the capacity proof of [RB-host-replacement](RB-host-replacement.md"
                     "#the-capacity-proof-of-step-4) lists them",
                     "Item 4 holds for a standby need alone",
                     "for a shard whose need is fresh, count a candidate in any partition and color",
                     "where the record of a shard with no census entry names a standby that holds a live attach of "
                     "the active volume, that host is the shard's one candidate until the loop reads it lost",
                     "in any partition and color and also where the directory reads it `draining`",
                     "count no other host for it"):
            self.assertIn(mark, raised)
        access = self.census_row("Required access")
        for mark in ("for step 3's read of the planner's other checks, what the capacity proof of "
                     "[RB-host-replacement](RB-host-replacement.md#the-capacity-proof-of-step-4) reads",
                     "the content of `{directory_file}`",
                     "`{store_read_role}` for the shard, volume and census records and the replacement receipts",
                     "`{report_viewer}` for the candidates' reports",
                     "`{ec2_read_role}` for its instance and attachment reads"):
            self.assertIn(mark, access)

    def test_a_committed_cap_raise_counts_a_named_standbys_roles_without_the_designation_it_converts(self):
        capacity = self.capacity()
        for mark in (" 6. has role room", "fewer roles in all than the directory's `host_roles_max`",
                     "one for each record that names it standby while the shard has no census entry or its entry "
                     "names another host"):
            self.assertIn(mark, capacity)
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("Item 6 counts one role less for that host",
                     "the reservation turns the record's designation of it for this shard into the census entry and "
                     "adds no role",
                     "leave that designation out of its roles in all",
                     "a host that stands at the directory's `host_roles_max` with it counted passes",
                     "(`Zone::roles` and `Zone::fits`)",
                     "Its standby roles are held to `standbys_per_host_max` as item 6 states, which counts no "
                     "designation of a shard without a census entry"):
            self.assertIn(mark, raised)

    def test_a_committed_cap_raise_counts_a_named_standby_whose_live_attach_is_unenrolled(self):
        # Item 3 of the capacity proof leaves out every host whose attach of the volume is live and unenrolled, since
        # no status field shows the stuck set. `Zone::stuck` returns false for the record's named standby, and it is
        # the one read of that set in the candidate filter of `Zone::choose`, so the planner takes that host at any
        # age of its attach. `Zone::holds_slot` reads the set for the slot's in-flight unit and bars no candidate.
        # Step 3 names that host the shard's one candidate, so it states that item 3 does not bar it.
        capacity = self.capacity()
        for mark in (" 3. holds no stuck attach of the shard's active volume",
                     "do not count a host whose attach of the volume is live and unenrolled"):
            with self.subTest("item 3 of the capacity proof", mark=mark):
                self.assertIn(mark, capacity)
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("count no other host for it. Item 3 does not bar that host and holds for every other",
                     "the planner's candidate filter never reads the named standby's own unenrolled entry as stuck "
                     "(`Zone::stuck` in `failover/zone_loop/plan.rs`)",
                     "so count that host whatever the age of its live, unenrolled attach. Item 6 counts one role less "
                     "for that host"):
            with self.subTest("step 3 lifts item 3 for the shard's one candidate", mark=mark):
                self.assertIn(mark, raised)
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        for code in ("let keeps = record.standby == Some(host);\n        let seq = volume\n            .live(host)\n"
                     "            .filter(|_| !keeps && volume.enrolled(host).is_none());\n"
                     "        seq.is_some_and(|seq| self.stuck.contains(&(volume.volume, seq)))",
                     ".filter(|view| !self.stuck(records, view.entry.host));"):
            with self.subTest("the code the step is written from", code=code):
                self.assertEqual(plan.count(code), 1)

    def test_a_committed_census_runbook_reads_cap_below_as_null_or_the_cap_and_the_shard_count(self):
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        self.assertIn("`cap_below` reading non-null and `census-cap-below-shards` still firing",
                      self.census_row("Verification"))
        kept = self.step("RB-census.md", 4).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        self.assertIn("`cap_below` in the document, which reads non-null and names the cap and the shard count", kept)
        for form in ("`cap_below` reading true", "`cap_below` reads true", "`cap_below` holds"):
            self.assertNotIn(form, " ".join(census.split()))

    def test_a_committed_cap_raise_sends_a_masked_blocker_to_the_procedure_its_verification_row_names(self):
        outcome = self.census_row("Outcome")
        self.assertIn("the procedure the Verification row names for that blocker takes it from there", outcome)
        self.assertNotIn("RB-blocker.md", outcome)
        verification = self.census_row("Verification")
        for mark in ("`AttachClosed` to [RB-attach-slots](RB-attach-slots.md)",
                     "`DeviceFailureHold` to [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)",
                     "`ControlPlaneUnavailable` to [RB-control-plane](RB-control-plane.md)",
                     "every other one is an observation, recorded as the `no-standby-past-target` row of the "
                     "standby-capacity guide reads it ([RB-route-standby-capacity](RB-route-standby-capacity.md))"):
            self.assertIn(mark, verification)
        self.assertNotIn("RB-blocker.md", verification)

    def test_a_committed_cleanup_proves_an_untagged_retired_volume_by_the_scan(self):
        prove = self.step("RB-orphan-cleanup.md", 2)
        target = prove.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("A retired volume with no create-token tag has no token to read, and its proof needs none",
                     "every shard record and every receipt of the table"):
            self.assertIn(mark, target)
        self.assertNotIn("until a way to name its shard exists apart from the token", target)
        holds = prove.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("no receipt of the table records it", holds)
        delete = self.step("RB-orphan-cleanup.md", 5).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("its token tag value where it carries one", "for a tagged volume, the token as its client token"):
            self.assertIn(mark, delete)

    def test_a_committed_retirement_reads_the_shard_records_again_after_the_hosts_processes_stop(self):
        action = self.step("RB-host-replacement.md", 4).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        self.assertEqual(lacking(action, ("stop the old host's owner and standby processes",
                                          "read every shard record of the zone again",
                                          "set the old host `retired`")), [])

    def test_a_committed_host_change_verifies_every_host_it_starts_and_keeps_a_retired_host_stopped(self):
        retire = self.step("RB-host-replacement.md", 4)
        before = retire.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("its reports issued after step 3 are accepted under the report key step 3 wrote",
                     "Its verdict reads live", "In a replacement,",
                     "In a decommission with no replacement, step 3 is skipped",
                     "no unreleased handoff whose target is the old host"):
            self.assertIn(mark, before)
        self.assertIn("keep them stopped", retire.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])
        verify = self.step("RB-zone-return.md", 4)
        self.assertIn("every host of the batch", verify.partition("**Target proof:**")[2].partition("- **Action:**")[0])
        action = verify.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("aws ec2 describe-instance-status", "a report issued after its start"):
            self.assertIn(mark, action)

    def test_a_committed_orphan_scan_lists_the_volumes_that_carry_no_create_token(self):
        action = self.step("RB-orphan-cleanup.md", 1).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("Name=tag-key,Values=kestrike:create-token", "without the tag filter",
                     "a shard's first volume carries no token", "whose record `volume#<volume id>` reads retired",
                     "recorded short of retired leaves the scan"):
            self.assertIn(mark, action)

    def test_a_committed_rollback_rehearsal_submits_the_incompatible_artifact_to_the_gate(self):
        text = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        rehearsal = " ".join(text.partition("## Rehearsal (game day GD-13)")[2].split())
        for mark in ("step 2", "`Refused(Incompatible)`", "no host restarts"):
            self.assertIn(mark, rehearsal)
        self.assertIn("[the rehearsal](#rehearsal-game-day-gd-13)", self.step("RB-rollback.md", 1))
        submitted = [e["id"] for e in LIVE["gamedays"]["entries"]
                     if "submit a rollback wave whose artifact cannot read" in e["injection"]["action"]]
        self.assertEqual(submitted, ["GD-13"])
        self.assertIn("RB-rollback", package(LIVE["gamedays"], "GD-13")["runbooks"])

    def test_a_committed_emergency_stop_holds_the_zones_dispatch_until_each_abandoned_action_is_accounted_for(self):
        abandon, account = self.step("RB-emergency-stop.md", 2), self.step("RB-emergency-stop.md", 4)
        self.assertIn("send `Abandon { id }` for each unreleased action", abandon)
        stop = self.step("RB-emergency-stop.md", 1).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        held = account.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for command in ("every color", "`Start`", "`Rollback`", "`Handoff`", "`Resume`", "no new authorization"):
            self.assertIn(command, stop)
            self.assertIn(command, held)
        close = self.step("RB-emergency-stop.md", 3)
        self.assertIn(rd.TBD, close.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])
        self.assertIn("step 4 follows step 2 and does not wait on this step", close)
        self.assertIn("whether or not step 3 ran", held)
        action = account.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("keep the dispatch stopped", "`entries.exit.operation`", "`resumed-*`",
                     "another generation or attempt counter", "serving at that tenure", "terminated",
                     "Elapsed time is no proof"):
            self.assertIn(mark, action)
        self.assertLess(action.find("Elapsed time is no proof"), action.find("Then choose"))
        self.assertIn(rd.TBD, account.partition("**Timeout:**")[2].partition("- **Deviation:**")[0])
        self.assertIn("keep the dispatch stopped and escalate",
                      account.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])
        for name in ("RB-wave.md", "RB-rollback.md", "RB-handoff.md"):
            row = re.search(r"^\| Entry conditions \|.*$", (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8"),
                            re.M)
            assert row is not None, name
            self.assertIn("[RB-emergency-stop](RB-emergency-stop.md) step 4", row.group(), name)

    def test_a_committed_emergency_stop_reads_the_authorizations_end_on_the_loops_clock_and_waits_out_its_abandons(
            self):
        # The gate compares `until_us` with the loop's clock. A wall-clock reading is far above it, and an abandon
        # sent on that reading goes out under a current authorization and frees a slot the wave fills again.
        status = (ROOT / "crates/kestrike-reconciler/src/status.rs").read_text(encoding="utf-8")
        for printed in ('"observed_us": context.now_us', '"observed_at_us": context.wall_us'):
            with self.subTest(printed):
                self.assertEqual(status.count(printed), 1, printed)
        lapse = self.step("RB-emergency-stop.md", 2)
        action = lapse.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        with self.subTest("the loop's clock is named ahead of the bound it is compared with"):
            self.assertIn("`observed_us` in `status.json`", action.partition("`until_us`")[0])
        for mark in ("`observed_at_us` is the wall clock", "no input of the gate",
                     "Once `observed_us` reads at or above the authorization's `until_us`"):
            with self.subTest(mark):
                self.assertIn(mark, action)
        timeout = lapse.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
        for mark in ("a document whose `observed_us` reads at or above `until_us`",
                     "one tick for the deploy phase that decides the abandons",
                     "one more for each repeat of the list read"):
            with self.subTest(mark):
                self.assertIn(mark, timeout)

    def test_a_committed_emergency_stop_blocks_on_the_controllers_stop_command(self):
        # No file of this tree holds the controller or its stop, so each place that rests on the stop carries the
        # marker the activation audit lists a step by.
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        row = re.search(r"^\| Required access \|.*$", stop, re.M)
        assert row is not None
        access = row.group().partition("`{deploy_controller}`")[2].partition("The control that closes")[0]
        for mark in ("`{controller_stop}`", rd.TBD, "(O-12)"):
            with self.subTest("Required access", mark=mark):
                self.assertIn(mark, access)
        halt = self.step("RB-emergency-stop.md", 1)
        action = halt.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        command = action.partition("`{controller_stop}`")[2].partition("Under the O-12 assumption")[0]
        for mark in (rd.TBD, "(O-12)", "`ZoneLoop::command`, has no production caller on this tree"):
            with self.subTest("step 1 Action", mark=mark):
                self.assertIn(mark, command)
        deviation = halt.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("step 1 Deviation"):
            self.assertIn("the operator file names no stop command", deviation)

    def test_a_committed_emergency_stop_reads_a_resumed_handoffs_retry_as_no_wave_admission(self):
        # Past the authorization's end the gate still admits the one retry of a handoff that resumed in place, so
        # step 2's Action names the states that retry shows.
        lapse = self.step("RB-emergency-stop.md", 2)
        action = lapse.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        # A document's `gate` stays the outcome of a phase before the end while no deploy phase runs, so the order
        # of the documents proves no phase past the end; the abandons rest on the clock alone.
        phase = action.partition("A document's `gate` is")[2].partition("The gate reads `Held` with reason")[0]
        for mark in ("the outcome of the last deploy phase that ran before its tick",
                     "a tick runs a deploy phase only inside a `ZoneLoop::actuate` call the loop accepts",
                     "leaves the earlier outcome in the documents that follow",
                     "only from a document that follows a deploy phase proved at or above `until_us`",
                     "`ZoneLoop::actuate` has no production caller on this tree", rd.TBD,
                     "The abandons below wait for no such proof"):
            with self.subTest("the document that shows a phase past the end", mark=mark):
                self.assertIn(mark, phase)
        with self.subTest("document order alone proves no phase past the end"):
            self.assertNotIn("judge the gate past the end from a later document", action)
        retry = action.partition("An unreleased handoff that resumed in place")[2].partition(
            "If the expiry cannot be proved")[0]
        for mark in ("`Gate::advance` runs `Gate::retry` ahead of its authorization check",
                     "`Held` with `Resumed`", "`Verifying` under a refusal the gate waits out",
                     "`Admitting` on the tick that admits the retry",
                     "an `Abandon` of the handoff it replaced abandons the retry"):
            with self.subTest("step 2 Action", mark=mark):
                self.assertIn(mark, retry)
        deviation = lapse.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        # No reading of the step excuses an admission past the end: the owner's entry keeps `resumed-*` until its
        # owner takes another request, and a `Handoff` command's admission shows no `Admitting`. So every action
        # admitted after the end escalates, the gate's own retry included, and the escalation's owner closes that one.
        for mark in ("an action is admitted after the authorization's end: escalate, whatever the action",
                     "One rule covers a restart of the release, the transfer of a `Handoff` command and the gate's "
                     "one retry",
                     "no reading of this step excuses it",
                     "until that owner takes another request",
                     "it cannot tell the retry from a wave admission under a renewed authorization",
                     "`{escalation_owner}` closes the escalation where the admitted action is the retry",
                     "only in a document that follows a deploy phase proved at or above `until_us`",
                     "where the proof cannot be had, escalate",
                     "A `Handoff` command's admission reads no `Admitting`",
                     "an action on the list whose `admitted_us` reads at or above `until_us`",
                     "the abandon does not replace the escalation"):
            with self.subTest("step 2 Deviation", mark=mark):
                self.assertIn(mark, deviation)
        for excuse in ("is no deviation", "unless", "is a `Handoff` command taken from the queue",
                       "in a later document than the one whose"):
            with self.subTest("step 2 Deviation excuses no admission", excuse=excuse):
                self.assertNotIn(excuse, deviation)
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", stop, re.M)
        assert verification is not None
        with self.subTest("Verification"):
            self.assertIn("whose ticks can read `Verifying` or `Admitting`",
                          verification.group().partition("the gate's own retry of a resumed handoff")[2])

    def test_a_committed_store_runbook_reads_a_failed_watermark_log_through_the_rerun_that_follows_it(self):
        # A completion that shows the store client withdrawn ends the incarnation `Rerun::Withdrawn`, and the next
        # incarnation opens an admitted client over the log as it stands. So the entry's alarm can read `clear`
        # again and the host can write again with nothing repaired, and steps L1 and L2 say so.
        read = self.step("RB-store-degraded.md", "L1")
        invariant = read.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("`Rerun::Withdrawn`", "next incarnation"):
            with self.subTest("step L1 Expected invariant", mark=mark):
                self.assertIn(mark, invariant)
        deviation = read.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("step L1 Deviation"):
            self.assertIn("reads `clear` on a later report", deviation)
        # The agent seals an entry only from a fresh status, so an ended process that nothing reruns leaves the
        # report with no entry for the volume, and the alarm, quiet on a missing entry, ends with no repair.
        for mark in ("A later report holds no entry for the volume", "`Agent::seal` in `host/agent.rs`",
                     "shows no repair of the log either"):
            with self.subTest("step L1 Deviation, the entry that left the report", mark=mark):
                self.assertIn(mark, deviation)
        with self.subTest("step L2 keeps no client withdrawn across a rerun"):
            self.assertNotIn("or the client stays withdrawn", self.step("RB-store-degraded.md", "L2"))
        text = (ROOT / rd.RUNBOOKS / "RB-store-degraded.md").read_text(encoding="utf-8")
        # A view's completion returns the exit its poll names ahead of the rerun, and such an exit can park the
        # process until a role read on the withdrawn client ends it. A client opens only over a log that reloads.
        section = text.partition("## A host owner's failed watermark log")[2].partition("### Step L1")[0]
        for mark in ("`viewed` in `host/duties.rs`", "`Rerun::Records`"):
            with self.subTest("the section, a view's completion whose poll names an exit", mark=mark):
                self.assertIn(mark, " ".join(section.split()))
        with self.subTest("step L1 Expected invariant, a view's completion whose poll names an exit"):
            self.assertIn("`Rerun::Records`", invariant)
        repair = self.step("RB-store-degraded.md", "L2")
        for part in (repair.partition("**Action:**")[2].partition("- **Expected invariant:**")[0],
                     repair.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]):
            with self.subTest("step L2 opens a client only where the log reloads", part=part[:40]):
                self.assertIn("where the log reloads", part)
        # A rerun's session comes from its own acknowledged write, so on the path where the entry reads `clear`
        # again the shard record can read otherwise than step L1 first read it. The Verification row asks for the
        # unchanged record under `log` alone, and under `clear` for the tenure and the `ver` that read found.
        verification = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verification is not None
        log = verification.group().partition("A host owner's failed watermark log (steps L1 and L2):")[2]
        kept, _, rerun = log.partition("; or the entry reads `clear` on a later report")
        with self.subTest("Verification, the record reads as step L1 read it under `log` alone"):
            self.assertIn("reads as step L1 read it", kept)
            self.assertNotIn("reads as step L1 read it;", rerun)
        for mark in ("the shard record's `ver` at that read are recorded with the escalation",
                     "`Rerun` in `host/exit.rs`", "the escalation is acknowledged"):
            with self.subTest("Verification, the rerun's branch", mark=mark):
                self.assertIn(mark, rerun)
        with self.subTest("Verification, the branch of an entry that left the report"):
            self.assertIn("; or a later report holds no entry for the volume, and the last report that held it",
                          rerun)

    def test_a_committed_activation_waits_for_a_retirement_that_proves_its_volume_is_its_shards(self):
        # `Reconciler::retire`, `retire_spare` for a volume its shard record names in no role, and `add_spare` write
        # only where the volume's own record names the shard they are given, and refuse `ForeignVolume` otherwise.
        # The flip reads the records of the spare it activates and of the volume it displaces before its first
        # write and refuses `ForeignVolume` where either names another shard. RB-activation
        # holds the change that gives one of these steps a production caller, the standby gate's opening or an
        # operator's retire command, until all of them prove the pairing from the records. `create_shard` takes
        # the pair on its caller's word and no gate either, so the
        # step holds a change that gives any of the four a caller outside the zone loop's actuation. The step is
        # held to the code it is written from and to every runbook act that drives one of the four. The names
        # `retire` and `create_shard` are also methods of the store client and of other types, so no count of a
        # name holds their callers: the inventory below holds `add_spare` and `retire_spare` alone.
        proof = self.step("RB-activation.md", 8)

        def field(name, then=None):
            rest = proof.partition(f"**{name}:**")[2]
            return rest.partition(f"- **{then}:**")[0] if then else rest

        with self.subTest("the step's name"):
            self.assertEqual(proof.partition(" - **Effect:** ")[0],
                             "### Step 8: A retirement proves that its volume is its shard's")
        with self.subTest("the step reads and changes nothing"):
            self.assertEqual(field("Effect", "Precondition").strip(), "READ-ONLY")
        marks = {
            ("Precondition", "Target proof"): (
                "the change gives `Reconciler::retire`, `Reconciler::retire_spare`, `Reconciler::add_spare` or "
                "`Reconciler::create_shard` a production caller",
                "None of the four takes a gate (`failover/reconcile.rs`), and each takes its volume and its shard "
                "from its caller as separate inputs, so two changes do",
                "the one that opens the standby gate, under which the zone loop's actuation calls the first three",
                "one that gives any of the four a caller outside that actuation, whether or not it opens a gate",
                "An operator's retire command is such a caller, and so is a path of the service or a command that "
                "creates a shard.",
                "On this tree, outside the tests, the actuation is the one caller of the first three, and "
                "`create_shard` has none."),
            ("Target proof", "Action"): (
                "`retire` and `retire_spare` and the tests of their refusals in the change's tree",
                "`Reconciler::add_spare` and the flip (`Reconciler::flip`, `flip_to` and `flip_for`)",
                "each caller of `create_shard` that the change adds"),
            ("Action", "Expected invariant"): (
                "confirm that the proof of the pairing that #2588 asks for has landed for each of the four steps "
                "the Target proof names",
                "each refuses, before its first write, a volume that the store's records do not show to be the "
                "given shard's",
                "On this tree `retire`, `retire_spare`, `add_spare` and the flip each do.",
                "takes the shard and the volume it acts on as separate inputs and judges the volume against that "
                "shard's record, so the caller supplies a volume the shard owns (the doc of `Reconciler`)",
                "A volume record names its shard where a replacement's create or a flip wrote it "
                "(SHARD-FROM-RECORDS), and the retirement steps read that name (RETIRE-UNDER-NAMED-SHARD in "
                "`failover/reconcile.rs`), as the spare naming and the flip do (NAME-UNDER-NAMED-SHARD there)",
                "`retire` reads the volume record and the record of the shard it is given, and no other shard's",
                "It refuses `Named` where that shard record names the volume active, or spare before the volume "
                "reads retired",
                "then refuses `ForeignVolume`, before any write, unless the volume record names that shard, for a "
                "volume already retired too",
                "A record that names no shard is refused as one that names another shard is",
                "`retire_spare` makes the same check for a volume that its shard record names in no role (its "
                "third case, and its first case for such a volume)",
                "removes a spare that its shard record names on that record's word, whatever the volume record "
                "names",
                "a call that carries a shard whose record does not name the volume writes nothing unless the "
                "volume's own record names that shard",
                "the tests `retire_refuses_a_volume_whose_record_names_another_shard` and "
                "`retire_refuses_a_volume_whose_record_names_no_shard`, and their `retire_spare` siblings, hold "
                "the refusals",
                "A retired record stays retired (RETIRED-IS-FINAL)",
                "`Reconciler::add_spare` writes the spare slot only for a volume whose record names the shard it is "
                "given",
                "after its `Stale` and `Conflict` refusals it refuses `ForeignVolume`, before its receipt read and "
                "any write, for a record that names another shard or none",
                "it returns a shard record that already names the spare as it is, with no write",
                "The flip reads the record of the spare it activates and the record of the active volume it "
                "displaces before its first write, and refuses `ForeignVolume` where either names another shard "
                "than the shard record it read",
                "it names its shard on a record that names none, which its own shard read names spare or active",
                "The tests `add_spare_refuses_a_volume_whose_record_names_another_shard`, "
                "`add_spare_refuses_a_volume_whose_record_names_no_shard`, "
                "`a_flip_refuses_a_spare_whose_record_names_another_shard_before_any_write` and "
                "`a_flip_refuses_a_displaced_volume_whose_record_names_another_shard_before_any_write` hold these "
                "refusals, and `two_shards_cannot_both_name_and_activate_one_volume` holds the two steps together",
                "those two name and activate no volume that the records show under another shard",
                "the removal of a spare that `add_spare` named rests on a naming that the records bear out",
                f"Three runbook acts drive `retire` for an operator, and each reads `{rd.TBD}`",
                "[RB-volume-unnamed step 3](RB-volume-unnamed.md#step-3-retire-the-stranded-volume), which names "
                "the same issue"),
            ("Expected invariant", "Timeout"): (
                "`retire` and `retire_spare` each refuse a volume under a shard that the records do not pair it "
                "with, and write nothing",
                "`add_spare` and the flip refuse a volume that the records show under another shard",
                "a test that fails without its refusal holds each of those four refusals",
                "no test holds a retirement under another shard as its expected outcome"),
            ("Deviation", "Retry or reconcile"): (
                "`retire`, `retire_spare`, `add_spare` or the flip still takes its caller's word for the shard, or "
                "a caller of `create_shard` names a volume that its flow did not provision: the gate stays closed, "
                "and no caller of an ungated pairing write outside the zone loop's actuation ships",),
            ("Evidence", None): (
                "the commits of the proof, the names of the tests that hold the four refusals",
                "for a caller of `create_shard` the lines that provision the volume it names"),
        }
        for (name, then), clauses in marks.items():
            for mark in clauses:
                with self.subTest(name, mark=mark):
                    self.assertIn(mark, field(name, then))
        acts = []
        drives = re.compile(r"`Reconciler::(?:retire(?:_spare)?|add_spare|create_shard)[`(]")
        for path in sorted({e["file"] for e in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}):
            if path.endswith("/RB-activation.md"):
                continue
            for found in re.finditer(r"^### Step (\w+)[^\n]*\n.*?(?=^#|\Z)", committed(path), re.M | re.S):
                action = found.group().partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
                if drives.search(action):
                    acts.append((Path(path).name, found.group(1), rd.TBD in action))
        for spelling in ("`Reconciler::retire`", "`Reconciler::retire(shard, volume)`", "`Reconciler::retire_spare`",
                         "`Reconciler::retire_spare(shard, request)`", "`Reconciler::add_spare`",
                         "`Reconciler::add_spare(shard, target, &attached)`", "`Reconciler::create_shard`",
                         "`Reconciler::create_shard(record)`"):
            with self.subTest("the sweep reads an act of each of the four steps", spelling=spelling):
                self.assertRegex(spelling, drives)
        with self.subTest("the runbook acts that drive one of the four steps: three drive `retire`, each blocked"):
            self.assertEqual(acts, [("RB-orphan-cleanup.md", "4", True), ("RB-retirement.md", "6", True),
                                    ("RB-volume-unnamed.md", "3", True)])
        for name, number, _ in acts:
            with self.subTest("the step names the act", act=(name, number)):
                self.assertIn(f"[{name.removesuffix('.md')} step {number}]({name}#step-{number}-",
                              field("Action", "Expected invariant"))
        with self.subTest("no runbook act drives `add_spare` or `create_shard`"):
            self.assertIn("No runbook act drives `add_spare` or `create_shard`.", field("Action", "Expected invariant"))
        for mark in ("`Reconciler::create_shard` takes the active volume of the shard record it creates on its "
                     "caller's word as well, and reads no volume record",
                     "its caller runs it under the shard-provisioning principal, which cannot read one, so no proof "
                     "from the records can stand inside it",
                     "it relies on its caller to name a newly provisioned volume (ONE-TENURE-PER-VOLUME)",
                     "Where the change gives it a caller, confirm in the change that the caller names active only a "
                     "volume that its own flow provisioned.",
                     "`provision` and `record_attach`, the other two writes that take no gate, write a volume's own "
                     "record and name no shard."):
            with self.subTest("the step on a shard's creation", mark=mark):
                self.assertIn(mark, field("Action", "Expected invariant"))
        with self.subTest("the invariant of a shard's creation"):
            self.assertIn("a caller of `create_shard` that the change adds names active only a volume that its own "
                          "flow provisioned", field("Expected invariant", "Timeout"))
        act = " ".join(self.step("RB-volume-unnamed.md", 3).partition("**Action:**")[2].split())
        for mark in ("The act proves the pairing of volume and shard that #2588 asks of `retire`",
                     "it writes only where the volume's own record names the shard it is given",
                     "refuses `ForeignVolume` before any write for a record that names another shard or none "
                     "(RETIRE-UNDER-NAMED-SHARD)",
                     "It proves nothing of another shard's record, which step 1's scan reads",
                     "[RB-activation step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-"
                     "shards) holds the command that reaches it"):
            with self.subTest("the stranded volume's act names the issue the step names and what it proves",
                              mark=mark):
                self.assertIn(mark, act)
        reach = " ".join(committed(f"{rd.RUNBOOKS}README.md").partition("\n## Production reach on this tree\n")[2]
                         .partition("\n## ")[0].split())
        for mark in ("Four of the six writes that take no gate take a volume and a shard from their caller as "
                     "separate inputs: `retire`, `retire_spare`, `add_spare` and `create_shard`.",
                     "`retire`, `retire_spare` for a volume its shard record names in no role, and `add_spare` write "
                     "only where the volume's own record names that shard; `create_shard` pairs the two on its "
                     "caller's word.",
                     "For a step that drives one of the four it is any change that gives that write a caller outside "
                     "the zone loop's actuation, an operator's retire command among them, whether or not it opens "
                     "a gate.",
                     "[RB-activation](RB-activation.md) lists the conditions each of those changes must meet",
                     "[step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards) holds "
                     "each such caller.",
                     "No step here drives `add_spare` or `create_shard`."):
            with self.subTest("the README sends a caller of an ungated pairing write to the step", mark=mark):
                self.assertIn(mark, reach)
        text = committed(f"{rd.RUNBOOKS}RB-activation.md")
        rows = {
            "Outcome": "before the change that opens the production gate, or that gives an ungated pairing write "
                       "a caller outside the zone loop's actuation (step 8), ships; or the gate stays closed and no "
                       "such caller ships",
            "Applies to / excludes": "and a change that gives an ungated pairing write a caller outside the zone "
                                     "loop's actuation, an operator's retire command among them. The ungated "
                                     "pairing writes are the four that take no gate and take a volume and a shard "
                                     "from their caller as separate inputs: `Reconciler::retire`, "
                                     "`Reconciler::retire_spare`, `Reconciler::add_spare` and "
                                     "`Reconciler::create_shard` (step 8)",
            "Entry conditions": "A change that opens one of the gates, or that gives an ungated pairing write a "
                                "caller outside the zone loop's actuation, is proposed.",
            "Global abort": "the gate stays closed, and no caller of an ungated pairing write outside the zone "
                            "loop's actuation ships",
            "Highest effect and overlays": "(step 11, the decision to open the gate)",
            "Entry points": "A proposed gate-opening change, or a proposed caller of an ungated pairing write "
                            "outside the zone loop's actuation, an operator's retire command among them.",
            "Evidence": "The record of steps 1 to 11",
        }
        for name, mark in rows.items():
            row = re.search(rf"^\| {re.escape(name)} \|.*$", text, re.M)
            assert row is not None, name
            with self.subTest("the header", row=name):
                self.assertIn(mark, row.group())
        with self.subTest("the steps that read and change nothing"):
            self.assertIn("Steps 1 to 10 are READ-ONLY", " ".join(text.split()))
        with self.subTest("the steps, the decision last"):
            self.assertEqual(re.findall(r"^### Step (\w+): ", text, re.M), [str(n) for n in range(1, 12)])
        with self.subTest("the decision waits for the step"):
            decision = self.step("RB-activation.md", 11)
            self.assertTrue(decision.startswith("### Step 11: Decide "), decision[:40])
            self.assertIn("**Precondition:** steps 1 to 10 hold with evidence.", decision)

        def flat(path):
            return " ".join(committed(path).replace("///", " ").split())

        reconcile = flat("crates/kestrike/src/failover/reconcile.rs")
        for code in ("Each step takes the shard and the volume it acts on as separate inputs and judges the volume "
                     "against that shard's record, so the caller supplies a volume the shard owns.",
                     "- SHARD-FROM-RECORDS: the shard a volume record names is one its writing step read from a "
                     "record.",
                     "- RETIRE-UNDER-NAMED-SHARD: a retirement step writes for a volume that its shard read names "
                     "in no role only //! where the volume record names the shard the step was given.",
                     "pub fn retire(&mut self, shard: Shard, volume: VolumeId) -> Result<Retired, ReconcileError> {",
                     "pub fn retire_spare( &mut self, shard: Shard, request: &Retirement, ) -> "
                     "Result<Retired, ReconcileError> {",
                     "if record.value().active == volume || (!retired && named(record.value(), volume)) { return "
                     "Err(ReconcileError::Named); } belongs(read.value(), shard)?; "
                     "self.unissued(shard, read.value())?; if !retired { "
                     "self.write_retired(read)?; } self.settle_on(record, volume) }",
                     "(false, _) => { belongs(read.value(), shard)?; self.unissued(shard, read.value())?; "
                     "record } }; if !retired { "
                     "self.write_retired(&read)?; } self.settle_on(&record, volume) }",
                     "fn belongs(held: &VolumeRecord, shard: Shard) -> Result<(), ReconcileError> { match "
                     "held.shard { Some(named) if named == shard => Ok(()), Some(_) | None => "
                     "Err(ReconcileError::ForeignVolume), } }",
                     "- NAME-UNDER-NAMED-SHARD: no step names a volume spare, activates it or displaces it for "
                     "another shard than the //! one its record names.",
                     "if held == Some(spare) { return Ok(read); } belongs(candidate.value(), shard)?; "
                     "self.unheld(shard, attached.volume)?;",
                     "nameable(spare.value(), after.shard)?; let active = self .client "
                     ".read::<VolumeRecord>(Key::Volume(read.value().active))?; nameable(active.value(), "
                     "after.shard)?; let shard = Some(after.shard); let mut activated = spare.value().clone(); "
                     "activated.shard = shard; self.client.replace(&spare, activated)?;",
                     "fn nameable(held: &VolumeRecord, shard: Shard) -> Result<(), ReconcileError> { match "
                     "held.shard { Some(named) if named != shard => Err(ReconcileError::ForeignVolume), Some(_) | "
                     "None => Ok(()), } }"):
            with self.subTest("the reconciler's code the step is written from", code=code):
                self.assertEqual(reconcile.count(code), 1)
        with self.subTest("`add_spare` takes no gate and its shard from its caller"):
            self.assertEqual(reconcile.count("pub fn add_spare( &mut self, shard: Shard, target: Target, attached: "
                                             "&AttachRecorded, ) -> Result<Read<ShardRecord>, ReconcileError> {"), 1)
            self.assertEqual(reconcile.count("pub struct AttachRecorded { volume: VolumeId, host: Host, }"), 1)
        with self.subTest("`create_shard` takes no gate and names its caller's volume"):
            self.assertEqual(reconcile.count("pub fn create_shard( &mut self, record: ShardRecord, ) -> "
                                             "Result<Read<ShardRecord>, ReconcileError> {"), 1)
            for code in ("The caller runs it under the shard-provisioning principal;",
                         "The caller names a newly provisioned volume active, whose record the provisioning "
                         "principal cannot read.",
                         "[`Reconciler::create_shard`] //! relies on its caller to name a newly provisioned volume "
                         "active."):
                self.assertEqual(reconcile.count(code), 1, code)

        def uses(name):
            # Each use of the name `name` in the code outside the tests, by file: a method call, a path such as
            # `Reconciler::add_spare(...)` and a use as a function value all count, and a comment line does not.
            found = {}
            for path in sorted((ROOT / "crates").rglob("*.rs")):
                if any("tests" in part for part in path.relative_to(ROOT).parts):
                    continue
                code = "\n".join(line for line in path.read_text(encoding="utf-8").splitlines()
                                 if not line.lstrip().startswith("//"))
                count = len(re.findall(rf"\b{name}\b", code))
                if count:
                    found[path.relative_to(ROOT).as_posix()] = count
            return found

        replace = flat("crates/kestrike/src/failover/zone_loop/replace.rs")
        with self.subTest("the zone loop's naming step is the one use of `add_spare` beside its definition"):
            self.assertEqual(uses("add_spare"), {"crates/kestrike/src/failover/reconcile.rs": 1,
                                                 "crates/kestrike/src/failover/zone_loop/replace.rs": 1})
            self.assertEqual(replace.count("let named = (self.reconciler.record_attach(volume, host, era)) "
                                           ".and_then(|attached| self.reconciler.add_spare(shard, target, "
                                           "&attached));"), 1)
        with self.subTest("the zone loop holds the two uses of `retire_spare` beside its definition"):
            self.assertEqual(uses("retire_spare"), {"crates/kestrike/src/failover/reconcile.rs": 1,
                                                    "crates/kestrike/src/failover/zone_loop/replace.rs": 2})
            self.assertEqual(replace.count("self.reconciler.retire_spare(shard, &request)"), 2)
        pinned = flat("crates/kestrike/src/failover/reconcile_tests.rs")
        for code in ("fn retire_refuses_a_volume_whose_record_names_another_shard() {",
                     "fn retire_refuses_a_volume_whose_record_names_no_shard() {",
                     "fn retire_spare_refuses_a_volume_in_no_role_whose_record_names_another_shard() {",
                     "fn retire_spare_refuses_a_volume_in_no_role_whose_record_names_no_shard() {",
                     "fn add_spare_refuses_a_volume_whose_record_names_another_shard() {",
                     "fn add_spare_refuses_a_volume_whose_record_names_no_shard() {",
                     "fn a_flip_refuses_a_spare_whose_record_names_another_shard_before_any_write() {",
                     "fn a_flip_refuses_a_displaced_volume_whose_record_names_another_shard_before_any_write() {",
                     "fn two_shards_cannot_both_name_and_activate_one_volume() {",
                     'assert_eq!( flipped, Err(ReconcileError::ForeignVolume), "{what}: the flip\'s result" );'):
            with self.subTest("the tests the step names", code=code):
                self.assertEqual(pinned.count(code), 1)
        with self.subTest("the retirement's and the spare naming's refusals are each asserted on the step's result"):
            self.assertEqual(pinned.count('assert_eq!( result, Err(ReconcileError::ForeignVolume), '
                                          '"{what}: the step\'s result" );'), 2)
            for helper in ("fn refuses_a_foreign_volume(", "fn refuses_to_name_a_foreign_volume("):
                self.assertEqual(pinned.count(helper), 1, helper)
        with self.subTest("no test holds a retirement under another shard as its expected outcome"):
            self.assertNotIn("fn retire_judges_only_the_shard_it_is_given() {", pinned)

    def test_a_committed_retire_act_refuses_the_volume_of_a_create_still_issued(self):
        # `Reconciler::retire` reads the receipt of the shard a volume record names before it retires a volume
        # short of active, and refuses `Conflict` while that receipt reads `Issued`: the create's retry takes only
        # the record the create stored. The two runbook acts that retire a volume short of active state the read,
        # the refusal and what the operator does with it, and neither says that the act reads no receipt. Both
        # are held to the code they are written from.
        strand = " ".join((ROOT / rd.RUNBOOKS / "RB-volume-unnamed.md").read_text(encoding="utf-8").split())
        code = strand.partition("## What the code does")[2].partition("### Step 1")[0]
        for mark in ("Over a retired record that retry would refuse `Conflict` on every repeat, the receipt would "
                     "stay `Issued`",
                     "for a volume record short of active, `Reconciler::retire` reads the receipt of the shard the "
                     "record names, after its check of that name, and refuses `Conflict` before any write while "
                     "that receipt reads `Issued` (RETIRE-AFTER-ISSUED-CREATE in `failover/reconcile.rs`)",
                     "An `Issued` receipt names no volume, so the act cannot tell the volume of that create from "
                     "another one",
                     "A record at or past active, as a flip leaves the volume it displaces, meets no receipt read",
                     "Step 2's read of the receipt stays the procedure's own check ahead of the act"):
            with self.subTest("the stranded volume's code section", mark=mark):
                self.assertIn(mark, code)
        for gone in ("and no receipt, so it retires such a volume when asked", "is the one guard against that"):
            with self.subTest("the act is not said to read no receipt", gone=gone):
                self.assertNotIn(gone, strand)
        act = self.step("RB-volume-unnamed.md", 3)
        for mark in ("for a volume record short of active it then reads that shard's receipt and refuses `Conflict` "
                     "while the receipt reads `Issued`",
                     "`Conflict`: the receipt of the shard the volume record names reads `Issued`, and the volume "
                     "record reads short of active; nothing was written",
                     "the act refuses every such volume until the receipt records the volume that create made",
                     "the release of a pending receipt that reads `held` is "
                     "[RB-correlated-hold](RB-correlated-hold.md)'s and does not wait for this volume"):
            with self.subTest("the stranded volume's act", mark=mark):
                self.assertIn(mark, act)
        orphan = self.step("RB-orphan-cleanup.md", 4)
        for mark in ("The act refuses while the receipt of the shard the volume record names reads `Issued` "
                     "(RETIRE-AFTER-ISSUED-CREATE in `failover/reconcile.rs`), by its own read at the time of the "
                     "act",
                     "then reads that shard's receipt, since the volume record reads short of active, and refuses "
                     "`Conflict` while the receipt reads `Issued`",
                     "`Conflict`: the receipt of the shard the volume record names reads `Issued`; nothing was "
                     "written"):
            with self.subTest("the act on a volume left provisioning", mark=mark):
                self.assertIn(mark, orphan)
        with self.subTest("the act on a volume left provisioning is not said to retire a create in flight"):
            self.assertNotIn("which then refuses `Conflict` over a retired record", orphan)
        reconcile = " ".join(committed("crates/kestrike/src/failover/reconcile.rs").replace("///", " ").split())
        for code in ("- RETIRE-AFTER-ISSUED-CREATE: a retirement step writes the retired state of a volume that its "
                     "shard read names //! in no role, and whose record reads short of active, only after a read "
                     "of the shard's replacement receipt //! that does not read issued.",
                     "fn unissued(&mut self, shard: Shard, held: &VolumeRecord) -> Result<(), ReconcileError> { if "
                     "held.state >= VolumeState::Active { return Ok(()); } match self.receipt(shard)? { "
                     "Some(receipt) if receipt.value().phase == Phase::Issued => { Err(ReconcileError::Conflict) } "
                     "Some(_) | None => Ok(()), } }",
                     "belongs(read.value(), shard)?; self.unissued(shard, read.value())?; if !retired {",
                     "belongs(read.value(), shard)?; self.unissued(shard, read.value())?; record }"):
            with self.subTest("the reconciler's code the acts are written from", code=code):
                self.assertEqual(reconcile.count(code), 1)
        pinned = " ".join(committed("crates/kestrike/src/failover/reconcile_tests.rs").split())
        for code in ("fn retire_refuses_the_volume_of_an_issued_create() {",
                     "fn retire_passes_a_receipt_that_does_not_read_issued() {",
                     "fn retire_at_or_past_active_reads_no_receipt() {",
                     "fn retire_refuses_an_issued_create_s_volume_that_names_no_shard() {"):
            with self.subTest("the tests that hold the act's refusal", code=code):
                self.assertEqual(pinned.count(code), 1)

    def decide(self):
        """The number of RB-activation's last step, the decision, with the runbook's text."""
        text = (ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")
        steps = re.findall(r"^### Step (\d+): (.*)$", text, re.M)
        assert steps and steps[-1][1] == "Decide", steps
        assert [int(number) for number, _ in steps] == list(range(1, len(steps) + 1)), steps
        return len(steps), text

    def test_a_committed_activation_asks_all_four_builders_of_every_owner_and_no_sequence_arena_of_every_host(self):
        # Every deployed owner publishes checkpoints and rolls at a bound, and no code enforces the builders that
        # make it so: `Duties::new` sets neither a capture policy nor a roll nor a link, ROLL-START asks for a roll
        # cap and a capture policy, a request without a capture policy resumes `cut`, and one without the intake is
        # dropped. Only the link's drain delivers a request to that intake, and only the link's cell takes a status,
        # so duties with the intake and no link receive no request and publish nothing.
        # Two statements raise `roll_due` and none lowers it, so the gate's `roll` refusal stands for such a tenure.
        last, text = self.decide()
        owners = self.step("RB-activation.md", 9)
        with self.subTest("the step's name"):
            self.assertTrue(owners.startswith(
                "### Step 9: Serving duties hold a capture policy, a roll cap and the request intake - **Effect:** "
                "READ-ONLY"), owners[:120])
        action = owners.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("builds the duties through `Duties::capturing`, `Duties::rolling`, `Duties::requesting` and "
                     "`Duties::linked` (`host/duties_status.rs`)",
                     "ends the tenure before it serves when `Duties::capturing` refuses the policy (`Uncaptured`, "
                     "`host/duties_capture.rs`)",
                     "Every deployed owner publishes checkpoints, and a tenure bound starts one cooperative "
                     "same-host restart where the record names a standby (R1 and D22 of #255)",
                     "`Duties::new` builds serving duties with none of the four, each builder is optional, and "
                     "duties without one serve"):
            with self.subTest("what the step confirms", mark=mark):
                self.assertIn(mark, action)
        policy = action.partition("- No capture policy:")[2].partition("- No roll cap:")[0]
        for mark in ("the tenure publishes no checkpoint and completes no planned exit",
                     "It starts no bound roll (ROLL-START)",
                     "a requested restart or transfer resumes `cut` before any drain stage (REQUEST-START)",
                     "At a suffix bound it sets `entries.roll_due` (`stepped` in `host/duties.rs`), refuses "
                     "mutations before their acknowledgment and serves hits",
                     "No turn of the tenure lowers the flag",
                     "A restart of the owner lowers the flag and leaves the bound, since only a Publish raises the "
                     "floor its capacity counts from",
                     "Where the next tenure's suffix reservation is refused, as it is after every due publication "
                     "(`reserve_suffix` in `storage/checkpoint.rs`), that tenure's open stops (`settle` in "
                     "`host/duties.rs`)",
                     "it runs no suffix step, reports the flag unavailable on every report, and its log stays closed "
                     "and refuses each mutation",
                     "Where the reservation is admitted, the next tenure reports the flag unavailable until a suffix "
                     "step samples its log, and it records no mutation past the bound",
                     "A Publish by a tenure with a capture policy moves the bound",
                     "While the flag reads true the deploy gate refuses the restart of the standby's host with "
                     "`roll` (`Reason::Roll`, `failover/rollout/gate.rs`)",
                     "it refuses nothing for a flag that reads unavailable (`owner_ready`)"):
            with self.subTest("duties with no capture policy", mark=mark):
                self.assertIn(mark, policy)
        cap = action.partition("- No roll cap:")[2].partition("- No request intake:")[0]
        for mark in ("the tenure starts no bound roll, whatever its capture policy (`roll_starts`)",
                     "At a due handoff, a capture start with no free checkpoint slot or a stage refused for "
                     "placement it sets `entries.roll_due` and serves hits",
                     "its log refuses a mutation only at its own bound (`record` in `storage/recovery/suffix.rs`)",
                     "the gate refuses the restart of its standby's host with `roll` for as long as the flag "
                     "reads true"):
            with self.subTest("duties with no roll cap", mark=mark):
                self.assertIn(mark, cap)
        for gone in ("A restart of the owner lowers the flag and leaves the bound: the next tenure reports the flag "
                     "unavailable until a suffix step samples its log",
                     "refuses mutations at the bound and serves hits"):
            with self.subTest("no sentence gives every restarted tenure a step or stops mutations at the flag",
                              gone=gone):
                self.assertNotIn(gone, action)
        intake = action.partition("- No request intake:")[2].partition("- No link:")[0]
        for mark in ("a planned request changes nothing on the tenure (`admit_request`)",
                     "it starts neither the deploy gate's restart nor a transfer"):
            with self.subTest("duties with no request intake", mark=mark):
                self.assertIn(mark, intake)
        link = action.partition("- No link:")[2]
        for mark in ("the turn drains no inbox and publishes no status (`inbound` and `publish` in "
                     "`host/duties_status.rs`)",
                     "No planned request reaches the intake that `Duties::requesting` sets",
                     "the deploy gate's restart and a transfer start nothing",
                     "no peer read time reaches the owner's authority",
                     "agent receives no status of the serving tenure",
                     "reads the process silent once its last status is older than `RESTART_GRACE_US` (HOST-HEALTH, "
                     "step 1)"):
            with self.subTest("duties with no link", mark=mark):
                self.assertIn(mark, link)
        holds = owners.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        with self.subTest("the expected invariant"):
            self.assertIn("every tenure of a deployed owner serves under duties built through all four builders",
                          holds)
        deviation = owners.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("a place builds serving duties without one of the four builders",
                     "lets a tenure serve after `Duties::capturing` refused its policy: the gate stays closed"):
            with self.subTest("the deviation", mark=mark):
                self.assertIn(mark, deviation)
        with self.subTest("the evidence"):
            self.assertIn("each place that builds serving duties, with its four builder calls and what it does "
                          "with `Uncaptured`", owners.partition("**Evidence:**")[2])
        for gone in ("none of the three", "all three builders", "one of the three builders",
                     "its three builder calls"):
            with self.subTest("no sentence counts three builders", gone=gone):
                self.assertNotIn(gone, owners)
        arena = self.step("RB-activation.md", 3)
        with self.subTest("step 3's name"):
            self.assertTrue(arena.startswith("### Step 3: Every host runs on storage with no sequence arena - "),
                            arena[:90])
        before = arena.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        anchor = "step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
        for mark in ("the change ships an owner process", "Every owner process publishes checkpoints",
                     f"([step 9](#{anchor}))", "the condition binds every host"):
            with self.subTest("step 3's precondition", mark=mark):
                self.assertIn(mark, before)
        with self.subTest("the step the precondition links"):
            self.assertIn(anchor, rd.anchors(text))
        layout = arena.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("confirm that every host runs on a storage with no sequence arena",
                     "a deployed host caches no object above `EXTENT_PAYLOAD` (253,952 bytes, "
                     "`storage/geometry.rs`) until a warm installer for multi-extent entries exists",
                     "`Duties::capturing` refuses a storage with a sequence arena (`CaptureRefusal::SequenceArena`, "
                     "`host/duties_capture.rs`) and returns the duties with no capture policy, which step 9 admits "
                     "to no deployed host",
                     "without an arena a FILL of a larger object refuses `Layout(MultipleExtents)`"):
            with self.subTest("step 3's action", mark=mark):
                self.assertIn(mark, layout)
        with self.subTest("step 3's deviation"):
            self.assertIn("a host runs on a storage with a sequence arena, or a workload needs larger objects on any "
                          "host: the gate stays closed",
                          arena.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])
        for gone in ("every host that publishes checkpoints", "A publishing host", "on a publishing host",
                     "the change enables checkpoint capture on a host", "no capturing tenure on a storage"):
            with self.subTest("the condition is no longer a publishing host's alone", gone=gone):
                self.assertNotIn(gone, arena)
        flat = " ".join(text.split())
        for mark in (f"TWO-PERSON-REQUIRED (step {last}, the decision to open the gate)",
                     f"The record of steps 1 to {last}, in `{{evidence_store}}`",
                     f"Steps 1 to {last - 1} are READ-ONLY",
                     f"- **Precondition:** steps 1 to {last - 1} hold with evidence."):
            with self.subTest("the header and the decision count the steps", mark=mark):
                self.assertIn(mark, flat)
        for number in range(1, last):
            with self.subTest("a step ahead of the decision reads and changes nothing", step=number):
                self.assertIn("- **Effect:** READ-ONLY - **Precondition:**", self.step("RB-activation.md", number))
        source = ROOT / "crates/kestrike/src"
        for path, code in (("host/duties.rs", "            capture: None,"),
                           ("host/duties.rs", "            rolling: None,"),
                           ("host/duties.rs", "            linking: None,"),
                           ("host/duties.rs", "            roll_due: false,"),
                           ("host/duties.rs",
                            "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                           ("host/duties_status.rs",
                            "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),"),
                           ("host/duties_roll.rs", "let bound = roll.roll_deadline.is_some();"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_roll.rs",
                            "Step::StopFills if !self.capture_runs() => Step::Resume(Resume::Cut),"),
                           ("host/duties_roll.rs",
                            "let Some((key, _)) = self.rolling.as_ref().and_then(|roll| roll.requests) else {"),
                           ("host/duties_capture.rs",
                            "None if self.lane.storage().has_sequence_arena() && !admit_arena => {"),
                           ("failover/rollout/gate.rs",
                            "if entry.roll_due == Some(true) || entry.roll_active == Some(true) {"),
                           ("host/duties.rs",
                            "Err(WriteRefused::Chain) if next == Open::Opened && self.reopens() => {"),
                           ("host/duties.rs",
                            "if self.open != Open::Opened || self.lane.outstanding() > 0 || now < self.step_at {"),
                           ("storage/checkpoint.rs",
                            "(last.end <= floor.min(last.start).saturating_add(region)).then_some(())"),
                           ("storage/recovery/suffix.rs", "return Err(SuffixRefusal::Capacity);"),
                           ("storage/geometry.rs", "pub const EXTENT_PAYLOAD: u64 = 253_952;")):
            with self.subTest("the code the steps are written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        # The link is the one way in for a request and the one way out for a status: `linked` alone sets it, the
        # drain and the publication each return ahead of their work without it, the intake admits what the drain
        # delivered, and the other writer of that list is compiled for tests alone.
        status = (source / "host/duties_status.rs").read_text(encoding="utf-8")
        roll = (source / "host/duties_roll.rs").read_text(encoding="utf-8")
        unlinked = "let Some(linking) = self.linking.as_ref() else {\n            return;\n        };"
        for name, body, marks in (
                ("the builder that sets the link", status.partition("pub fn linked(mut self, linked: Linked<'l>)")[2],
                 ("self.linking = Some(Linking {",)),
                ("the drain returns without a link", status.partition("pub(super) fn inbound<")[2],
                 (unlinked, "linking.linked.link.inbox.drain(|message| match message {",
                  "owner.authority_event(Event::Peer { read_at }, now);", "delivered.push(bytes);")),
                ("the publication returns without a link", status.partition("pub(super) fn publish<")[2],
                 (unlinked, "let observed = self.observed();", "let published = link.status.publish(status);")),
                ("the intake admits what the drain delivered", roll.partition("pub(super) fn intake<")[2],
                 ("let mut delivered = std::mem::take(&mut self.delivered);",
                  "self.admit_request(owner, &bytes, now);",
                  "#[cfg(test)]\n    pub(super) fn deliver(&mut self, bytes: &[u8]) {",
                  "self.delivered.push(request);"))):
            with self.subTest("the code the link's bullet is written from", name=name):
                self.assertEqual(lacking(body, marks), [])
        # Every line of code in the duties' module that names the delivered list or the link, whatever its form: a
        # second writer of either, by `extend`, `replace`, `get_or_insert_with`, an alias or a struct literal, would
        # name it too. Both fields are private to the module, whose files these are. Two lines fill the list, one
        # of them compiled for tests alone, and one sets the link; a new line fails here until the "No link"
        # bullet of RB-activation step 9 is read again.
        writers = [(path.name, line.strip()) for path in sorted((source / "host").glob("duties*.rs"))
                   if not path.name.endswith("_tests.rs")
                   for line in path.read_text(encoding="utf-8").splitlines()
                   if re.search(r"\b(delivered|linking)\b", line) and not line.lstrip().startswith("//")]
        with self.subTest("each statement that names the delivered list or the link"):
            self.assertEqual(writers, [
                ("duties.rs", "linking: Option<status::Linking<'l>>,"),
                ("duties.rs", "delivered: Vec<super::link::Request>,"),
                ("duties.rs", "linking: None,"),
                ("duties.rs", "delivered: Vec::with_capacity(super::link::INBOX),"),
                ("duties_roll.rs", "let mut delivered = std::mem::take(&mut self.delivered);"),
                ("duties_roll.rs", "for bytes in delivered.drain(..) {"),
                ("duties_roll.rs", "self.delivered = delivered;"),
                ("duties_roll.rs", "self.delivered.push(request);"),
                ("duties_status.rs", "self.linking = Some(Linking {"),
                ("duties_status.rs",
                 "recovery: (self.linking.as_ref()).and_then(|linking| linking.linked.recovery),"),
                ("duties_status.rs", "self.linking.as_mut()?.unpublished.take()"),
                ("duties_status.rs", "let Some(linking) = self.linking.as_ref() else {"),
                ("duties_status.rs",
                 "let (request, delivered) = (&mut self.request, &mut self.delivered);"),
                ("duties_status.rs", "linking.linked.link.inbox.drain(|message| match message {"),
                ("duties_status.rs", "if delivered.len() < delivered.capacity() {"),
                ("duties_status.rs", "delivered.push(bytes);"),
                ("duties_status.rs", "let Some(linking) = self.linking.as_ref() else {"),
                ("duties_status.rs",
                 "if !last && now < linking.status_at && linking.phase == Some(phase) {"),
                ("duties_status.rs", "let (link, run) = (linking.linked.link, linking.linked.run);"),
                ("duties_status.rs", "let Some(linking) = self.linking.as_mut() else {"),
                ("duties_status.rs", "linking.phase = Some(phase);"),
                ("duties_status.rs", "let period = match linking.linked.status_us {"),
                ("duties_status.rs", "linking.status_at = now.saturating_add(period);"),
                ("duties_status.rs", "linking.unpublished = Some(status);")])
        # Every line of code under `host/` that names the flag, whatever its form: a tuple assignment, a
        # `mem::take` or a struct update that lowered it would name it too. Two of the lines write the flag and both
        # raise it; a new line fails here until the runbooks' sentences on the flag are read again.
        named = [(path.name, line.strip()) for path in sorted((source / "host").glob("*.rs"))
                 if not path.name.endswith("_tests.rs")
                 for line in path.read_text(encoding="utf-8").splitlines()
                 if "roll_due" in line and not line.lstrip().startswith("//")]
        with self.subTest("each statement that writes the flag raises it"):
            self.assertEqual(named, [
                ("duties.rs", "roll_due: bool,"),
                ("duties.rs", "roll_due: false,"),
                ("duties.rs", "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                ("duties.rs", "pub fn roll_due(&self) -> bool {"),
                ("duties.rs", "self.roll_due"),
                ("duties_capture.rs", "self.roll_due |= bound;"),
                ("duties_roll.rs", "let Some(record) = roll.viewed.as_ref().filter(|_| bound && self.roll_due) else {"),
                ("duties_status.rs", "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),")])

    def test_a_committed_activation_blocks_on_the_rollout_of_a_report_schema_change(self):
        # The first report a production build seals freezes the schema, and a reader accepts its own schema alone:
        # `authenticated` refuses other bytes before it reads the writer. So a host that writes another schema reads
        # without a fresh report to its zone's loop, and no rule on this tree states how such a build rolls out.
        last, text = self.decide()
        named = {title: number for number, title in re.findall(r"^### Step (\d+): (.*)$", text, re.M)}
        number = named.get("A change of the report schema has a stated rollout")
        with self.subTest("the step's name and its place ahead of the decision"):
            self.assertIn(number, [str(at) for at in range(1, last)], sorted(named))
        schema = self.step("RB-activation.md", number) if number else ""
        with self.subTest("the step's effect and precondition"):
            self.assertIn("- **Effect:** READ-ONLY - **Precondition:** the change ships a production build that "
                          "seals a host report.", schema)
        action = schema.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("how a build that writes another report schema than a zone's readers accept rolls out",
                     "which side moves first, the hosts that write the reports or the loop that reads them",
                     "what a reader does with the other schema while builds of both run",
                     f"On this tree no rule states it: `{rd.TBD}`",
                     "the first report a production build seals freezes schema 3",
                     "an appended label included, uses a new schema (the module documentation of "
                     "`failover/report.rs`)",
                     "A reader accepts its own schema alone",
                     "`authenticated` refuses other bytes at the schema field, before it reads the writer or "
                     "verifies the tag",
                     "the zone's loop counts the refusal under `zones.events.refused.schema` and accepts no report "
                     "of a host that writes another schema",
                     "(the `report-schema` row of [RB-route-deploy](RB-route-deploy.md))",
                     "Once that host's last accepted report is older than the loop's fresh window, the deploy gate "
                     "reads the host without a fresh report (`Observation::report` in `failover/rollout/gate.rs`)",
                     "it refuses `stale` an admission that needs the report",
                     "grades the host's own restart `Inconclusive` (`failover/rollout/grade.rs`)",
                     "an action unverified past the progress bound halts the wave `progress-unverified` "
                     "(`Gate::action_halt`)",
                     "The same holds in the other direction, for a loop of the new build over hosts of the old "
                     "one"):
            with self.subTest("the action", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("the blocked line names the issue that decides the rule"):
            self.assertIn(f"On this tree no rule states it: `{rd.TBD}` (issue #2673).", action)
        for mark in ("The one rule this tree holds refuses the wave and states no rollout",
                     "a build reads and writes one report schema (`Family::Report` of `FormatSet::current` in "
                     "`failover/rollout/formats.rs`)",
                     "`compatible` there asks each of two builds to read every version the other writes",
                     "`Gate::start` refuses `incompatible` a start or a rollback whose target's format set fails "
                     "that against the set the release lists for the build of a host with a fresh report "
                     "(`failover/rollout/gate.rs`)",
                     "So where the release lists each build's own set, the deploy gate admits no wave between host "
                     "builds of two report schemas"):
            with self.subTest("the rule the gate holds between host builds", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("the expected invariant"):
            self.assertIn("a stated order of the two sides and a stated reader rule",
                          schema.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0])
        with self.subTest("the deviation"):
            self.assertIn("the change states no rule: the gate stays closed",
                          schema.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])
        source = ROOT / "crates/kestrike/src/failover"
        report = (source / "report.rs").read_text(encoding="utf-8")
        for path, code in (("report.rs", "pub const SCHEMA: u16 = 3;"),
                           ("report.rs", "A production build's first sealed report freezes them."),
                           ("report.rs", "a change to any of them, an appended label included, uses a new schema."),
                           ("report.rs", "return Err(ReportError::Schema { found });"),
                           ("report/status/events.rs", "ReportError::Schema { .. } => Refused::Schema,"),
                           ("zone_loop/deploy.rs", "&& silence.silent_us <= fresh_us"),
                           ("rollout/gate.rs", "self.host(host).filter(|fact| fact.fresh)?.report"),
                           ("rollout/gate.rs", "let report = observation.report(host).ok_or(Reason::Stale)?;"),
                           ("rollout/gate.rs", "return Some(Reason::ProgressUnverified);"),
                           ("rollout/grade.rs", "let (Some(record), Some(report)) = (fact.record, "
                                                "observation.report(serving)) else {"),
                           ("rollout/formats.rs", "Family::Report => Versions::one(version(report::SCHEMA)),"),
                           ("rollout/formats.rs", "self.reads.0 <= writer.writes.0 && writer.writes.1 <= self.reads.1"),
                           ("rollout/formats.rs", "return Err(FormatRefusal::PresentReads(family));"),
                           ("rollout/formats.rs", "return Err(FormatRefusal::TargetReads(family));"),
                           ("rollout/gate.rs", "sets.all(|(_, set)| set == first).then_some(first)"),
                           ("rollout/gate.rs", "let report = observation.report(fact.host);"),
                           ("rollout/gate.rs", "if let Err(reason) = passed.check(&release, &digest) {"),
                           ("rollout/gate.rs", "formats(release, digest)?;"),
                           ("rollout/gate.rs", "compatible(present, target).map_err(|_| Reason::Incompatible)"),
                           ("rollout/gate.rs", "} => self.start(release, authorization, observation, false),"),
                           ("rollout/gate.rs", "} => self.start(release, authorization, observation, true),")):
            with self.subTest("the code the step is written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        check = report.partition("pub(crate) fn authenticated<'a>(")[2]
        with self.subTest("the schema is checked ahead of the writer and the tag"):
            self.assertEqual(lacking(check, ("if found != schema {", "let writer = take_writer(", "ct_eq(tag)")), [])
        # The start's pass skips the format check of a digest it kept, and it keeps a digest only behind that
        # digest's own check, so the step's sentence holds for the build of every host with a fresh report.
        passed = (source / "rollout/gate.rs").read_text(encoding="utf-8").partition("impl Passed {")[2]
        with self.subTest("a pass keeps a digest only behind its format check"):
            self.assertEqual(lacking(passed, ("if self.0.contains(&Some(*digest)) {", "formats(release, digest)?;",
                                              "self.0 = [Some(*digest), self.0[0]];")), [])
        row = next(row for row in json.loads(committed(ALARMS))["rows"] if row["id"] == "report-schema")
        with self.subTest("the count the catalog's row reads"):
            self.assertEqual((row["signal"], row["runbook"]), ("zones.events.refused.schema", "RB-route-deploy"))

    def guide_row(self, name, alarm):
        """The cells of guide `name`'s one decision row for `alarm`: id, severity, meaning, first read, procedure."""
        lines = [line for found, line in table_lines((ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8"))
                 if found == alarm]
        assert len(lines) == 1, (name, alarm, len(lines))
        cells = [cell.strip() for cell in lines[0].strip().strip("|").split("|")]
        assert len(cells) == 5, (name, alarm, len(cells))
        return cells

    def test_a_committed_deploy_guide_reads_roll_due_as_a_bound_that_only_capturing_and_rolling_duties_end(self):
        # `roll_due` reports that the tenure stands at a bound. ROLL-START starts the roll only under a roll cap and
        # a capture policy, and nothing lowers the flag inside a tenure, so for other duties the flag stands and the
        # gate refuses the standby's host for as long. The row says which owner rolls and which does not.
        # A capture start with no free checkpoint slot and a stage refused for placement raise the flag and leave the
        # roll unpublished, so the next tenure of an owner with a capture policy reads the flag down beside the same
        # checkpoint after a roll that ran: the row reads that state as no repair only for an owner with no capture
        # policy, whose restart leaves the bound and whose next open stops where the suffix reservation is refused.
        # Step G1 reads the capture count and the tenure ahead of the checkpoint, so it sends only the owner with no
        # capture policy to the escalation of step G2.
        _, _, means, read, procedure = self.guide_row("RB-route-deploy.md", "handoff-due")
        for mark in ("a due handoff or, for duties with no capture policy, a due publication (`stepped` in "
                     "`host/duties.rs`)",
                     "a capture start with no free checkpoint slot or a stage refused for placement (`bound_refused` "
                     "in `host/duties_capture.rs`)",
                     "The flag reports the bound and not a roll to come",
                     "only duties built through both `Duties::capturing` and `Duties::rolling` start that restart by "
                     "themselves (ROLL-START in `host/duties_roll.rs`)",
                     "no turn of a tenure lowers the flag"):
            with self.subTest("what the alarm means", mark=mark):
                self.assertIn(mark, means)
        with self.subTest("the read that tells duties with no capture policy"):
            self.assertIn("`entries.captures.refused`, which reads unavailable for duties with no capture policy "
                          "(`Duties::captures` in `host/duties_capture.rs`)", read)
        # An entry of a restart that held or of a waiting process reads the count unavailable too, so the phase
        # is read ahead of it.
        with self.subTest("the phase is read ahead of the capture count"):
            self.assertIn("`entries.phase`, then `entries.captures.refused`, which reads unavailable for duties "
                          "with no capture policy (`Duties::captures` in `host/duties_capture.rs`) and, whatever "
                          "the duties held, on an entry of phase `held` or `standby` (`VolumeEntry::unobserved` in "
                          "`failover/report.rs`)", read)
        # The alarm record holds neither the tenure nor the checkpoint, and the guide names no read of an earlier
        # report, so the row takes both from the operator's own read while the flag still reads true and marks
        # the read of the report that fired the alarm as blocked.
        for mark in ("`entries.tenure` and `entries.checkpoint`, by its `entries.checkpoint.session` and "
                     "`entries.checkpoint.capture`: record these two from the first report read for the ticket that "
                     "still reads `entries.roll_due` true",
                     "step G1 compares a later report with these two",
                     "The report that fired the alarm holds them too, and its read is `TBD - BLOCKS EXECUTION`",
                     "the alarm record names the row, the series, the time and the severity and carries neither "
                     "field (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`)",
                     "no read this guide names shows a report earlier than the newest one ([reading a host report]"
                     "(README.md#reading-a-host-report))"):
            with self.subTest("the reads a later report is compared with", mark=mark):
                self.assertIn(mark, read)
        with self.subTest("the row takes no field from a report the operator cannot read"):
            self.assertNotIn("each from the report that fired the alarm", read)
        for mark in ("An owner whose duties hold a capture policy and a roll cap starts the bound roll itself once "
                     "its local checks hold, which need a named standby",
                     # The roll's local checks need an idle capture pass, and the gate refuses the standby's restart
                     # on either roll bit.
                     "an idle capture pass (`roll_starts` in `host/duties_roll.rs`)",
                     "while the owner's entry reads `entries.roll_due` or `entries.roll_active` true "
                     "(`owner_ready` in `failover/rollout/gate.rs`",
                     "An owner whose duties hold no capture policy or no roll cap starts no bound roll",
                     "`entries.roll_due` stays true for the rest of the tenure",
                     "the tenure serves hits",
                     "its log refuses a mutation only at its own bound (`record` in `storage/recovery/suffix.rs`)",
                     "which a tenure flagged by a capture start with no free checkpoint slot or a stage refused for "
                     "placement may not have reached",
                     "the gate keeps refusing its standby's restart with `roll`",
                     "A restart of an owner with no capture policy lowers the flag and leaves the bound",
                     "no Publish moved the floor the log's capacity counts from",
                     "The next tenure's suffix reservation is refused where the ended tenure's reserved end stood "
                     "less than one reservation step under that capacity, as every due publication leaves it, or "
                     "where the record's chain is full (`reserve_suffix` in `storage/checkpoint.rs`)",
                     "The refusal stops that tenure's open (`settle` in `host/duties.rs`)",
                     "it runs no suffix step, reports the flag unavailable on every report, and its log stays closed "
                     "and refuses each mutation",
                     "the gate, which refuses `roll` only on a flag that reads true, holds its standby's restart no "
                     "longer",
                     "Where the reservation is admitted, the next tenure reports the flag unavailable until a suffix "
                     "step samples its log",
                     "its log admits no record past the same bound",
                     "So for an owner whose `entries.captures.refused` reads unavailable on an entry that a "
                     "tenure's duties published, a flag that clears with no later checkpoint in "
                     "`entries.checkpoint` shows no repair",
                     "An entry of phase `held` or `standby` reads `entries.roll_due`, `entries.captures.refused` "
                     "and `entries.checkpoint` unavailable and shows neither a missing capture policy nor a repair",
                     "step G1 reads the entry's phase first",
                     "For an owner whose `entries.captures.refused` reads a count, a flag that reads unavailable or "
                     "false at a later `entries.tenure` shows that a restart ended the tenure the alarm fired for",
                     "A later checkpoint in `entries.checkpoint` there shows a Publish",
                     "The same checkpoint shows a restart that published nothing, and by itself no bound left standing",
                     "the owner's own roll publishes nothing when it starts after a capture start with no free "
                     "checkpoint slot or a stage refused for placement (`publish` in `roll_start` of "
                     "`host/duties_roll.rs`)",
                     "The next tenure's fence ends the quarantine that left the ended tenure no free checkpoint slot "
                     "(`PossiblyNamed::new` in `storage/checkpoint.rs`), with no Publish",
                     "a layout below its floor, or a cut of more rows than a slot holds, outlives the restart, and "
                     "the next tenure's capture that meets it raises that tenure's flag",
                     "A Publish moves the record's cut, and with it the floor the log's capacity counts from",
                     "the `publication-stuck` row of [RB-route-recovery](RB-route-recovery.md) reads what the new "
                     "tenure owes",
                     "No deployed owner is built without a capture policy or a roll cap ([RB-activation]("
                     "RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
                     "))",
                     "name such an owner in the escalation with its `entries.captures.refused`",
                     "no report field shows a missing roll cap"):
            with self.subTest("what the operator does", mark=mark):
                self.assertIn(mark, procedure)
        for gone in ("So for an owner whose `entries.captures.refused` reads unavailable, a flag that clears",
                     # A held entry holds its recovery part, which the duties report too: the row names the three
                     # fields step G1 names and no wider set.
                     "reads each field the duties report unavailable",
                     "The owner starts an eligible bound roll itself", "placement, or a due publication.",
                     "bound, so a flag that clears with no later checkpoint",
                     "Only a Publish by a tenure with a capture policy moves the bound",
                     "the tenure refuses mutations at the bound and serves hits"):
            with self.subTest("no sentence gives every owner a roll or reads every cleared flag as no repair",
                              gone=gone):
                self.assertNotIn(gone, " ".join((means, procedure)))
        step = STEP_G1.search((ROOT / rd.RUNBOOKS / "RB-route-deploy.md").read_text(encoding="utf-8"))
        cleared = " ".join(STEP_DEVIATION.search(step.group()).group(1).split())
        for mark in ("the field no longer reads it: the condition ended; record it.",
                     "For `handoff-due`, an `entries.roll_due` that no longer reads true does not show by itself "
                     "that the bound ended",
                     "each tenure starts with the flag down (`Duties::new` in `host/duties.rs`), so the flag reads "
                     "unavailable or false after any restart of the owner",
                     "Read `entries.phase` first.",
                     "An entry of phase `held` or `standby` is none that a tenure's duties published",
                     "the final status of a restart or a bring-up that held (`held_status` and `held_load_status` in "
                     "`host/recover.rs`) and the status of a waiting process (`standing` in `host/recover.rs`) are "
                     "each built on `VolumeEntry::unobserved` (`failover/report.rs`)",
                     "so `entries.roll_due`, `entries.captures.refused` and `entries.checkpoint` read unavailable "
                     "there whatever the ended tenure's duties held",
                     "a held restart's `entries.tenure` can equal the earlier tenure's",
                     "Such an entry shows neither a missing capture policy nor a repair.",
                     "Phase `held` or `parked`: the reconciler reads an owner's entry of that phase as class "
                     "`blocked` (`entry_class` in `failover/report/status/build.rs`)",
                     "record it and open [RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard) at step 1 for "
                     "the shard, whose steps 2 and 3 read the hold by `entries.recovery` and `entries.metadata`",
                     "Phase `standby`: this host's process waits and holds no tenure of the shard",
                     "record the entry, read whether a fresh report holds an entry of the shard that reads "
                     "`entries.serving` `serving`, as the `exit-stuck` row does, and escalate to "
                     "`{escalation_owner}` when none does.",
                     "Phase `starting`: read the next report.",
                     "The readings below are of an entry that a tenure's duties published, of phase `recovering`, "
                     "`serving`, `withdrawn` or `closing` (`publish` in `host/duties_status.rs`).",
                     "Read `entries.captures.refused`, `entries.tenure` and `entries.checkpoint` on the report, and "
                     "compare the last two with those recorded from the first report read for the ticket that still "
                     "read the flag true, as the row's \"Read first\" says",
                     "No such record, as where the flag had cleared by the first read: the comparison is `TBD - "
                     "BLOCKS EXECUTION`.",
                     "The alarm record names the row, the series, the time and the severity and carries neither "
                     "field (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`)",
                     "no read this guide names shows a report earlier than the newest one",
                     "Record the alarm record and that the report that fired the alarm was not read.",
                     "`entries.captures.refused` unavailable on the report: go to step G2, since the row names such "
                     "an owner in the escalation whatever its checkpoint reads.",
                     "A count: record the report in the place of the missing one, then read `entries.roll_due` on "
                     "the next reports and the `publication-stuck` row of [RB-route-recovery](RB-route-recovery.md) "
                     "for what the tenure owes.",
                     "a later checkpoint reads a higher `entries.checkpoint.session`, or the same session with a "
                     "higher `entries.checkpoint.capture`",
                     "`entries.captures.refused` unavailable: the owner holds no capture policy, and a restart of "
                     "such an owner lowers the flag and leaves the bound",
                     "with no later checkpoint the cleared flag shows no repair, as the row says; go to step G2.",
                     "`entries.captures.refused` a count at a later `entries.tenure`: a restart ended the tenure "
                     "the alarm fired for",
                     "A later checkpoint shows a Publish by the tenure whose `g * 2^32 + a` reads in "
                     "`entries.checkpoint.session`, for the `g` and the `a` of an `entries.tenure`.",
                     "The ended tenure's shows that the ended tenure published after the recorded report, as its "
                     "roll does where it publishes.",
                     "A later tenure's shows a capture of that tenure: the report holds one checkpoint, the one the "
                     "shard record names, so it then shows nothing on whether the ended tenure's roll published.",
                     "The same checkpoint shows a restart that published nothing, as the owner's roll does after a "
                     "capture start with no free checkpoint slot or a stage refused for placement (`bound_refused` "
                     "in `host/duties_capture.rs`, `publish` in `roll_start` of `host/duties_roll.rs`)",
                     "that is no failed roll and by itself no bound left standing",
                     "Either way the condition ended for the tenure the alarm fired for: record both reports",
                     "read the new tenure's `entries.roll_due` on its next reports and the `publication-stuck` row "
                     "of [RB-route-recovery](RB-route-recovery.md) for what that tenure owes",
                     "`entries.captures.refused` a count at the same `entries.tenure`: read the next report."):
            with self.subTest("step G1 reads a flag that cleared", mark=mark):
                self.assertIn(mark, cleared)
        for gone in ("Read `entries.checkpoint`: with no later checkpoint there the cleared flag shows no repair",
                     "and reports it unavailable until a suffix step samples its log"):
            with self.subTest("the step reads no cleared flag as no repair before it reads the capture count",
                              gone=gone):
                self.assertNotIn(gone, cleared)
        # A later checkpoint is the capturing tenure's, which the session names: the new tenure's own capture is
        # no Publish of the ended tenure's roll. And the compared report is one the operator read.
        for gone in ("the ended tenure's after a roll that published",
                     "with those of the report that fired the alarm"):
            with self.subTest("the step gives no Publish to a tenure the session does not name, and compares no "
                              "report the operator cannot read", gone=gone):
                self.assertNotIn(gone, cleared)
        with self.subTest("the phase is read ahead of each reading of the capture count"):
            self.assertEqual(lacking(cleared, ("Read `entries.phase` first.",
                                               "Phase `held` or `parked`:",
                                               "Phase `standby`:",
                                               "The readings below are of an entry that a tenure's duties published",
                                               "Read `entries.captures.refused`, `entries.tenure` and",
                                               "`entries.captures.refused` unavailable on the report: go to step G2",
                                               "`entries.captures.refused` unavailable: the owner holds no capture")),
                             [])
        with self.subTest("the missing record is read ahead of the comparison's branches"):
            self.assertEqual(lacking(cleared, ("those recorded from the first report read for the ticket",
                                               "No such record, as where the flag had cleared by the first read",
                                               "`entries.captures.refused` unavailable on the report: go to step G2",
                                               "A count: record the report in the place of the missing one",
                                               "`entries.captures.refused` unavailable: the owner holds no capture",
                                               "The ended tenure's shows that the ended tenure published",
                                               "A later tenure's shows a capture of that tenure",
                                               "The same checkpoint shows a restart that published nothing")), [])
        with self.subTest("the capture count and the tenure are read ahead of the checkpoint's verdict"):
            self.assertEqual(lacking(cleared, ("Read `entries.captures.refused`, `entries.tenure` and",
                                               "`entries.captures.refused` unavailable:",
                                               "the cleared flag shows no repair",
                                               "`entries.captures.refused` a count at a later `entries.tenure`:",
                                               "The same checkpoint shows a restart that published nothing")), [])
        with self.subTest("the step of RB-activation the row links"):
            self.assertIn("step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake",
                          rd.anchors((ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")))
        source = ROOT / "crates/kestrike/src"
        for path, code in (("host/duties.rs",
                            "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                           ("host/duties.rs", "roll_due: false,\n            sampled: false,"),
                           ("host/duties_roll.rs", "let bound = roll.roll_deadline.is_some();"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_capture.rs", "refused: counts.map(|capture| capture.refused),"),
                           ("host/duties_status.rs",
                            "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),"),
                           ("net/owner.rs", "captures: observed.captures,"),
                           ("net/owner.rs", "checkpoint: recorded.named_since.map(|(checkpoint, _)| checkpoint),"),
                           ("host/duties_capture.rs", "self.roll_unpublished |= bound;"),
                           ("host/duties_capture.rs", "session: owner.tenure().get(),"),
                           ("storage/recovery/session.rs",
                            "session_of(self.generation.get() as u32, self.epoch.get())"),
                           ("net/owner_view.rs",
                            "self.named_since = record.checkpoint.map(|checkpoint| match self.named_since {"),
                           ("failover/report/alarm_tests/mod.rs",
                            'format!("{host}/{}/{}", entry["shard"], entry["volume"]),'),
                           ("host/agent.rs", "phase: Some(status.phase),"),
                           ("failover/report/status/build.rs",
                            "if matches!(entry.phase, Some(Phase::Held | Phase::Parked))"),
                           ("host/duties_roll.rs", "let publish = !self.roll_unpublished && !self.open_again;"),
                           ("failover/planned/machine.rs",
                            "ExitKind::Roll { publish: false } => self.stop_mutations(),"),
                           ("host/duties.rs",
                            "if self.open != Open::Opened || self.lane.outstanding() > 0 || now < self.step_at {"),
                           ("storage/recovery/suffix.rs", "self.reserved >= self.capacity"),
                           ("storage/volume/placement.rs",
                            "layout.check_floor().map_err(PlacementRefusal::Layout)?;"),
                           ("storage/volume/placement.rs", "if entries > u64::from(layout.entries) {"),
                           ("storage/checkpoint.rs", "cut: cut.cut(),"),
                           ("failover/rollout/gate.rs",
                            "if entry.roll_due == Some(true) || entry.roll_active == Some(true) {")):
            with self.subTest("the code the row is written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        # The stopped open of a tenure with no capture policy, the quarantine a tenure starts without, the bounds a
        # record is refused at and the two refusals that leave a roll unpublished, each in its own function.
        duties = (source / "host/duties.rs").read_text(encoding="utf-8")
        named = (source / "storage/checkpoint.rs").read_text(encoding="utf-8")
        log = (source / "storage/recovery/suffix.rs").read_text(encoding="utf-8")
        capture = (source / "host/duties_capture.rs").read_text(encoding="utf-8")
        for name, body, marks in (
                ("a refused reservation stops the open of duties that cannot publish",
                 duties.partition("    fn settle(")[2].partition("\n    #[inline(never)]\n")[0],
                 ("Err(WriteRefused::Chain) if next == Open::Opened && self.reopens() => {",
                  "| WriteRefused::Chain\n", ") => self.open = Open::Stopped,", "fn reopens(&self) -> bool {",
                  "        self.capture.is_some()\n    }")),
                ("a reservation past the capacity over the floor is refused",
                 named.partition("pub fn reserve_suffix<")[2].partition("\npub fn certify<")[0],
                 ("let (session, floor) = (possible.tenure.1, suffix_floor(read.value()));",
                  "(last.end <= floor.min(last.start).saturating_add(region)).then_some(())")),
                ("the open reserves one step from the end of the last suffix",
                 named.partition("pub fn open_suffix<")[2].partition("\npub struct SuffixDue")[0],
                 ("let start = suffix_start(read.value());",
                  "end: start.saturating_add(bounds.step).min(super::LSN_LIMIT + 1),",
                  "read = reserve_suffix(client, possible, (&read, own), suffix)?;")),
                ("a tenure starts with no slot quarantined",
                 named.partition("    pub fn new(tenure: (Shard, u64), layout: Layout, named: ")[2].partition("\n    }\n")[0],
                 ("quarantined: Vec::new(),",)),
                ("the log refuses a record at its bounds",
                 log.partition("    pub fn record(")[2].partition("\n    fn collect(")[0],
                 ("let (limits, j) = self.open.ok_or(SuffixRefusal::Closed)?;",
                  "return Err(SuffixRefusal::Exhausted);", "return Err(SuffixRefusal::Capacity);",
                  "return Err(SuffixRefusal::Reserved);")),
                ("a start with no free slot leaves the roll unpublished",
                 capture.partition("    fn start<")[2].partition("\n    fn bound_refused(")[0],
                 ("let slot = refusal == CaptureError::NoFreeCheckpointSlot;", "self.bound_refused(None, slot);")),
                ("a stage refused for placement leaves the roll unpublished",
                 capture.partition("    pub(super) fn stage_refused(")[2].partition("\n    }\n")[0],
                 ("let placement = matches!(refusal, StageRefusal::Reserve(ReserveRefusal::Placement(_)));",
                  "self.bound_refused(Some(counter), placement);"))):
            with self.subTest("the code the row's readings are written from", name=name):
                self.assertEqual(lacking(body, marks), [])
        # The entries a serving tenure's duties do not publish. `unobserved` leaves each field the duties report
        # unavailable, the three statuses of a held restart, a held bring-up and a waiting process are built on
        # it, and the duties publish under four other phases.
        report = (source / "failover/report.rs").read_text(encoding="utf-8")
        recover = (source / "host/recover.rs").read_text(encoding="utf-8")
        status = (source / "host/duties_status.rs").read_text(encoding="utf-8")
        built = "..VolumeEntry::unobserved(holder.volume, shard)"
        for name, body, marks in (
                ("an unobserved entry reads the duties' fields unavailable",
                 report.partition("    pub fn unobserved(volume: VolumeId, shard: Shard) -> Self {")[2]
                 .partition("\n    }\n")[0],
                 ("checkpoint: None,", "captures: Captures {\n                refused: None,", "phase: None,",
                  "roll_due: None,")),
                ("a waiting process's entry is built on it",
                 recover.partition("pub(crate) fn standing(")[2].partition("\n}\n")[0],
                 (built, "..Status::idle(shard, holder.volume, run, Phase::Standby)")),
                ("a held restart's entry is built on it, with its recovery part",
                 recover.partition("pub fn held_status(")[2].partition("\n}\n")[0],
                 ("phase: Some(Phase::Held),", "recovery: recovery.recovery(now_us),", built,
                  "..Status::idle(shard, holder.volume, run, Phase::Held)")),
                ("a held bring-up's entry is built on it, with its recovery part",
                 recover.partition("pub fn held_load_status(")[2].partition("\n}\n")[0],
                 ("phase: Some(Phase::Held),", "recovery: recovery.recovery(now_us),", built,
                  "..Status::idle(shard, holder.volume, run, Phase::Held)")),
                ("the duties publish under four phases",
                 status.partition("pub(super) fn publish<")[2].partition("\n    }\n")[0],
                 ("State::PreBoundary | State::Recovering => Phase::Recovering,",
                  "State::Serving => Phase::Serving,", "State::Withdrawn => Phase::Withdrawn,",
                  "State::Closed => Phase::Closing,", "entry: owner.report_entry_at(authority, now, &observed),"))):
            with self.subTest("the code the phase read is written from", name=name):
                self.assertEqual(lacking(body, marks), [])
        # Every line of code under `host/` that builds a status or an entry of phase held or standby: a fourth
        # builder, which might carry the duties' fields, fails here until step G1's phase read is read again.
        phased = [(path.name, line.strip()) for path in sorted((source / "host").glob("*.rs"))
                  if not path.name.endswith("_tests.rs")
                  for line in path.read_text(encoding="utf-8").splitlines()
                  if re.search(r"Phase::(Held|Standby)\b", line) and re.search(r"Status::idle\(|phase: ", line)
                  and not line.lstrip().startswith("//")]
        with self.subTest("each statement that builds a status or an entry of phase held or standby"):
            self.assertEqual(phased, [
                ("recover.rs", "..Status::idle(shard, holder.volume, run, Phase::Standby)"),
                ("recover.rs", "phase: Some(Phase::Held),"),
                ("recover.rs", "..Status::idle(shard, holder.volume, run, Phase::Held)"),
                ("recover.rs", "phase: Some(Phase::Held),"),
                ("recover.rs", "..Status::idle(shard, holder.volume, run, Phase::Held)")])
        with self.subTest("the step of RB-blocker the phase read opens"):
            self.assertIn("step-1-find-the-blocked-shard",
                          rd.anchors((ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")))
        with self.subTest("the read of the `exit-stuck` row the phase read names"):
            self.assertIn("holds an entry of the shard that reads `entries.serving` `serving`",
                          self.guide_row("RB-route-deploy.md", "exit-stuck")[3])
        # A firing holds the row, the series, the time and the severity: neither the tenure nor the checkpoint of
        # the report that fired. The README's host-report read names one viewer, still blocked, and no earlier
        # report.
        fired = re.search(r"^pub\(crate\) struct Fired \{\n(.*?)^\}", committed(FIRED), re.M | re.S)
        assert fired is not None
        with self.subTest("a firing carries neither the tenure nor the checkpoint"):
            self.assertEqual(re.findall(r"^\s*pub\(crate\) (\w+):", fired.group(1), re.M),
                             ["row", "series", "at_us", "severity"])
        reading = committed(f"{rd.RUNBOOKS}README.md").partition("### Reading a host report\n")[2]
        reading = " ".join(reading.partition("\n### ")[0].split())
        with self.subTest("the host-report read names one blocked viewer and no earlier report"):
            self.assertIn("The tool that shows an operator a host report: `TBD - BLOCKS EXECUTION` "
                          "(`{report_viewer}`).", reading)
            self.assertEqual([word for word in ("earlier", "histor", "previous", "retain")
                              if word in reading], [])
        contract = json.loads((source / "failover/report/contract.json").read_text(encoding="utf-8"))
        with self.subTest("the report's fields the row reads"):
            self.assertEqual(sorted(field for field in contract["units"] if "roll" in field),
                             ["entries.roll_active", "entries.roll_due"])
            self.assertIn("entries.captures.refused", contract["nullable"])
            self.assertIn("entries.tenure", contract["nullable"])
            for field in ("entries.checkpoint", "entries.checkpoint.session", "entries.checkpoint.capture",
                          "entries.tenure.g", "entries.tenure.a"):
                self.assertIn(field, contract["units"])
        with self.subTest("the phases an entry reads, and the tenure a held restart's entry can repeat"):
            self.assertEqual(contract["labels"]["phase"], ["starting", "recovering", "held", "standby", "serving",
                                                           "withdrawn", "closing", "parked"])
            self.assertIn("can equal the tenure of the earlier session whose bump set E",
                          contract["units"]["entries.tenure.a"])
        with self.subTest("the session a checkpoint names is its capturing tenure's"):
            self.assertEqual(contract["units"]["entries.checkpoint.session"], "capturing session (g * 2^32 + a)")
            self.assertEqual(contract["units"]["entries.checkpoint.capture"],
                             "capture number within the capturing session")

    def test_a_committed_handoff_runbook_reads_handoff_due_as_a_bound_and_gives_no_owner_a_roll_it_starts_not(self):
        # The header's entry points tell the planned handoff from the bound the deploy row `handoff-due` reads.
        # ROLL-START starts the bound roll only under a roll cap and a capture policy, so the header gives the roll
        # to that owner alone and sends the reader to the deploy row for the other.
        text = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        entry = dict(HEADER_ROW.findall(text))["Entry points"]
        for mark in ("The deploy rows `exit-restarting` and `exit-stuck` read this procedure's outcomes",
                     "`handoff-due` reads a bound of the owner's tenure and not this procedure",
                     "an owner whose duties hold a capture policy and a roll cap starts the bound roll itself once "
                     "its local checks hold (ROLL-START in `host/duties_roll.rs`)",
                     "an owner whose duties hold no capture policy or no roll cap starts none "
                     "([RB-route-deploy](RB-route-deploy.md))"):
            with self.subTest("the entry points", mark=mark):
                self.assertIn(mark, entry)
        with self.subTest("no sentence gives every owner a roll"):
            self.assertNotIn("reads a roll the owner starts itself", text)
        _, _, _, _, procedure = self.guide_row("RB-route-deploy.md", "handoff-due")
        for mark in ("An owner whose duties hold a capture policy and a roll cap starts the bound roll itself once "
                     "its local checks hold",
                     "An owner whose duties hold no capture policy or no roll cap starts no bound roll"):
            with self.subTest("the deploy row the entry points send the reader to", mark=mark):
                self.assertIn(mark, procedure)
        roll = (ROOT / "crates/kestrike/src/host/duties_roll.rs").read_text(encoding="utf-8")
        check = roll.partition("pub(super) fn roll_starts<")[2].partition("\n    }\n")[0]
        for code in ("let bound = roll.roll_deadline.is_some();",
                     "let Some(record) = roll.viewed.as_ref().filter(|_| bound && self.roll_due) else {",
                     "&& (self.capture.as_ref()).is_some_and(|capture| matches!(capture.pass, Pass::Idle))"):
            with self.subTest("the code the entry points are written from", code=code):
                self.assertIn(code, check)

    def test_a_committed_recovery_guide_gives_no_roll_and_no_publication_to_an_owner_with_no_capture_policy(self):
        # For duties with no capture policy a due publication sets `roll_due`, and ROLL-START starts no roll for
        # them, so the publication stays due: the row sends such an owner to no roll's conditions. An owner with a
        # capture policy and a roll cap publishes in its roll unless a placement condition suppressed that Publish.
        # The row also reads the suffix backlog and the ancestry gauge, which tell a refused suffix reservation's
        # closed log from an open one and the reservation's two causes apart.
        _, _, _, read, procedure = self.guide_row("RB-route-recovery.md", "publication-stuck")
        with self.subTest("the reads of the row"):
            self.assertEqual(read, "`entries.publication_due`, `entries.suffix.blocks`, `entries.pressure.ancestry`, "
                                   "`entries.checkpoint_age_us`, `entries.roll_due`, `entries.roll_active`, "
                                   "`entries.captures.refused`")
        due = procedure.partition("`entries.roll_due` true:")[2].partition("Both false:")[0]
        anchor = "step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
        for mark in ("the tenure also stands at a bound, which the deploy guide's `handoff-due` row reads "
                     "([RB-route-deploy](RB-route-deploy.md))",
                     "An owner whose duties hold a capture policy and a roll cap publishes in the roll it starts",
                     "unless a capture start with no free checkpoint slot or a stage refused for placement set the "
                     "flag (`Duties::rolling` in `host/duties_roll.rs`)",
                     "read that row's handoff and standby-capacity diagnosis for what the roll waits for",
                     "An owner with no capture policy, whose `entries.captures.refused` reads unavailable, publishes "
                     "nothing and starts no roll (ROLL-START)",
                     "for it a due publication sets the flag as a due handoff does (`stepped` in `host/duties.rs`)",
                     "the publication stays due for the rest of the tenure",
                     f"No deployed owner is built so ([RB-activation](RB-activation.md#{anchor}))",
                     "name it in the escalation"):
            with self.subTest("a publication due beside a roll due", mark=mark):
                self.assertIn(mark, due)
        for gone in ("publishes only through a planned same-host restart", "so the due publication sets the roll due",
                     "waits for that roll's conditions"):
            with self.subTest("no roll is promised to an owner with no capture policy", gone=gone):
                self.assertNotIn(gone, procedure)
        with self.subTest("the step of RB-activation the row links"):
            self.assertIn(anchor, rd.anchors((ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")))
        source = ROOT / "crates/kestrike/src"
        for path, code in (("host/duties.rs",
                            "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                           ("host/duties.rs", "capture.publish_due |= due.publication;"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_capture.rs", "self.roll_unpublished |= bound;"),
                           ("host/duties_capture.rs", "refused: counts.map(|capture| capture.refused),")):
            with self.subTest("the code the row is written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        row = next(row for row in json.loads(committed(ALARMS))["rows"] if row["id"] == "publication-stuck")
        with self.subTest("the signal and the window the catalog's row reads"):
            self.assertEqual((row["signal"], row["window"], row["runbook"]),
                             ("entries.publication_due", {"reports": 6}, "RB-route-recovery"))

    def test_a_committed_wave_runbook_names_the_owner_whose_roll_refusal_does_not_clear_by_itself(self):
        # The gate refuses a standby's host `roll` while its owner's entry reads `roll_due` or `roll_active` true. A
        # roll clears that flag, and ROLL-START starts one only under a roll cap and a capture policy; for other
        # duties nothing lowers the flag inside the tenure, so step 4 names the owner whose hold stands.
        held = self.step("RB-wave.md", 4)
        action = held.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        roll = action.partition("clear by themselves once their input clears.")[2].partition("`rebuilding` from")[0]
        anchor = "step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
        for mark in ("The input of `roll` is the report of the owner that the candidate's host stands by for",
                     "whose entry reads `entries.roll_active` or `entries.roll_due` true",
                     "`entries.roll_active` reads true while a roll or a requested restart of that owner runs, and "
                     "clears when the exit restarts the tenure or resumes it in place",
                     "`entries.roll_due` clears by itself only where that owner's duties hold a capture policy and "
                     "a roll cap",
                     "the owner starts its bound roll, and the tenure the roll starts reports the flag unavailable "
                     "or false until it reaches a bound of its own",
                     "An owner built without `Duties::capturing` or `Duties::rolling` starts no roll",
                     "no turn of its tenure lowers `entries.roll_due` (ROLL-START in `host/duties_roll.rs`)",
                     "so a `roll` on that flag stands until the tenure ends",
                     "The `handoff-due` row of the deploy guide [RB-route-deploy](RB-route-deploy.md) tells an owner "
                     "with no capture policy by its `entries.captures.refused`, which reads unavailable",
                     "no report field shows a missing roll cap",
                     f"[RB-activation](RB-activation.md#{anchor}) admits no owner of the second kind to a deployed "
                     "host"):
            with self.subTest("the input of the roll refusal", mark=mark):
                self.assertIn(mark, roll)
        with self.subTest("no sentence has the report tell an owner with no roll cap"):
            self.assertNotIn("tells the two owners apart", held)
        contract = json.loads((ROOT / "crates/kestrike/src/failover/report/contract.json")
                              .read_text(encoding="utf-8"))
        with self.subTest("the report's fields on a roll and on the capture policy"):
            self.assertEqual(sorted(field for field in contract["units"] if "roll" in field),
                             ["entries.roll_active", "entries.roll_due"])
            self.assertIn("entries.captures.refused", contract["nullable"])
        with self.subTest("the refusal stays among those that call for no Resume"):
            self.assertIn("`placement`, `owner-not-serving`, `roll`), clear by themselves once their input clears.",
                          action)
            self.assertIn("None of these calls for `Resume`", action.partition("`rebuilding` from")[2])
        deviation = held.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("the deviation"):
            self.assertIn("For `roll`, name in the escalation the owner whose entry reads the flag, with what the "
                          "`handoff-due` row read on it", deviation)
        with self.subTest("the step of RB-activation the step links"):
            self.assertIn(anchor, rd.anchors((ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")))
        source = ROOT / "crates/kestrike/src"
        gate = (source / "failover/rollout/gate.rs").read_text(encoding="utf-8")
        ready = gate.partition("fn owner_ready(")[2].partition("\n}\n")[0]
        for code in ("let report = observation.report(record.owner).ok_or(Reason::Stale)?;",
                     "if entry.roll_due == Some(true) || entry.roll_active == Some(true) {",
                     "return Err(Reason::Roll);"):
            with self.subTest("the gate's check of the owner a candidate stands by for", code=code):
                self.assertIn(code, ready)
        for code in ("if record.standby == Some(host) {", "owner_ready(record, observation)?;"):
            with self.subTest("the caller that checks each shard the candidate stands by for", code=code):
                self.assertIn(code, gate)
        waits = gate.partition("fn waits(self) -> bool {")[2].partition("\n    }\n")[0]
        with self.subTest("the refusal holds the zone and is not waited out in Verifying"):
            self.assertNotIn("Self::Roll", waits)
            self.assertIn("Self::Busy | Self::HostCap | Self::HandoffCap | Self::Spacing | Self::Canary", waits)
        for path, code in (("host/duties_roll.rs", "let bound = roll.roll_deadline.is_some();"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_roll.rs",
                            "matches!(kind, Some(ExitKind::Restart | ExitKind::Roll { .. }))"),
                           ("host/duties.rs", "            roll_due: false,"),
                           ("host/duties_status.rs",
                            "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),"),
                           ("host/duties_status.rs", "roll_active: Some(self.restart_active()),")):
            with self.subTest("the code the sentences are written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
