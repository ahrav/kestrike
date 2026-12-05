"""Texts of the committed runbooks and of the code they describe, each pinned beside the other.

The cases cover the attach-slot runbook, a create in flight and the orphan listing, the drains, the
reads of a zone return, the store hold, the outcomes a runbook's steps allow, the release of a moved
shard on its target's lineage, the read that clears an impaired volume and the owner's entry beside
another host's device hold."""

from readiness_tests.support import *


class Runbooks(RunbookCase):
    def test_a_committed_slot_runbook_reads_its_bounds_from_the_configuration_and_keeps_an_old_pair_stalled(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", slots, re.M)
        assert access is not None
        self.assertIn("`{config}`", access.group())
        code = " ".join(slots.partition("## What the code does")[2].partition("### Step 1")[0].split())
        for mark in ("are the defaults", "read the zone's values from `{config}`", "`owner.registrant_max`",
                     "`detach_settle_us`", "`attach_stuck_us`", "has no default",
                     "only a value below 8 lowers it"):
            self.assertIn(mark, code)
        self.assertNotIn("`owner.registrant_max` (8)", code)
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("the old pair is still the stall", "by the old entry's key"):
            self.assertIn(mark, find)
        self.assertNotIn("under a new entry: no stall", find)
        capacity = self.capacity()
        for mark in ("each pending replacement whose created volume's first attach event names it",
                     "one for each census entry that names it"):
            self.assertIn(mark, capacity)

    def test_a_committed_slot_runbook_stops_no_registration_whose_pair_pins_no_ended_entry(self):
        # The owner drops only the pairs of ended entries, so a stop for any other pair frees nothing, and a stop
        # on a host that the records name in a role can move the shards it owns.
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        live, shed = find.partition("The volume record lists no pair")[::2]
        self.assertTrue(shed)
        for mark in ("That pair pins no `Ended` entry", "Keep step K2 unrun", "escalate to `{escalation_owner}`"):
            with self.subTest("the live attach keeps step K2 unrun", mark=mark):
                self.assertIn(mark, live)
        with self.subTest("no case goes on to step K2"):
            self.assertNotIn("Go on to step K2", find)
        stop = self.step("RB-attach-slots.md", "K2")
        with self.subTest("the stop asks for an ended entry"):
            self.assertIn("the pair pins an `Ended` entry", stop.partition("**Precondition:**")[2].partition(
                "- **Target proof:**")[0])
        proof = stop.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("shard-record read issued right before the stop",
                     "or owner of any shard, is not stopped under this step"):
            with self.subTest("the stop proves the host's roles", mark=mark):
                self.assertIn(mark, proof)

    def test_a_committed_slot_runbook_proves_the_stop_of_step_k2_by_every_shard_record_of_the_table(self):
        # A shard record names its owner only once it is read, so the proof that the host owns no shard lists the
        # records from the table itself, and a list that is cut short proves nothing. The scan is the one of
        # RB-orphan-cleanup step 2, so each of that step's signs of a cut list counts here: either marker in the
        # output, and an option added to the command, which can read a part of the table and mark nothing.
        proof = self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
            "- **Action:**")[0]
        for mark in ("of every shard record of the store table",
                     "RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records",
                     "and not from the directory file or from `status.json`",
                     "then filter the records for the host",
                     "no record of the table names the host owner",
                     "Run the scan as that step writes it and add no option to it",
                     "A scan that fails, that ran with an option added, or whose output is cut short",
                     "(it carries `NextToken` or `LastEvaluatedKey`)",
                     "proves no role absent: the host is not stopped"):
            with self.subTest(mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("the read presupposes no list of the host's shards"):
            self.assertNotIn("of every shard whose record names the host owner", proof)

    def test_a_committed_slot_runbook_binds_the_stop_of_step_k2_to_no_run_by_a_host_report(self):
        # A host report's entry holds neither the process id nor the incarnation of the run that produced it, so
        # the read that binds the stop to one run is blocked, and the step stays unrun until it exists.
        proof = self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
            "- **Action:**")[0]
        run = proof.partition("A shard-record read issued right before the stop")[0]
        for mark in (f"the volume's newest incarnation and its process id: `{rd.TBD}`",
                     "(`VolumeEntry` in `failover/report.rs`)", "(`Status` in `host/link.rs`)",
                     "keep this step unrun"):
            with self.subTest(mark=mark):
                self.assertIn(mark, run)
        with self.subTest("no host report shows the run that registers"):
            self.assertNotIn("still shows the same incarnation registering", proof)

    def test_a_committed_slot_runbook_ties_a_refused_attach_to_no_single_row_in_phase_recorded(self):
        # The refusal count drops the request's target, and a shard reads phase `Recorded` before any attach
        # request and while a listing is unavailable, so every such row is a candidate and none is the refusal.
        failed = self.step("RB-attach-slots.md", 1).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("The phase is no mark of a refusal", "before the loop has sent an attach request",
                     "(`Zone::enroll` in `failover/zone_loop/plan.rs`)",
                     "attribute the refusal to no one of them", "with every candidate"):
            with self.subTest(mark=mark):
                self.assertIn(mark, failed)
        with self.subTest("no single row stands for the refused request"):
            self.assertNotIn("the step's one observation of a request that did not land", failed)
        # The loop counts a replacement's refused attach on the line that counts an enrollment's, and the shard
        # of that request reads `Replacing` in phase `Created` with the replacement volume and no host.
        for mark in ("A replacement's attach counts in the same field",
                     "a shard row that reads `Replacing` in phase `Created`",
                     "(`attach_replacement` in `failover/zone_loop/replace.rs`)",
                     "`ZoneLoop::count` counts its refusal on the line that counts an enrollment's",
                     "Such a row prints the replacement volume as `volume` and no host",
                     "the host of the first entry of that volume's record, an attach entry (`ZoneLoop::replace`)",
                     "a record that holds no entry has had no request",
                     "That phase is no mark of a refusal either",
                     "Collect every row of both kinds of the zone",
                     "for a `Replacing` row the row's `volume` and the host of its record's first entry"):
            with self.subTest("a replacement's row is a candidate too", mark=mark):
                self.assertIn(mark, failed)
        with self.subTest("the candidates are not the `Enrolling` rows alone"):
            self.assertNotIn("Collect every such row of the zone", failed)
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", slots, re.M)
        assert access is not None
        with self.subTest("the Deviation's read of a host's instance has its access"):
            self.assertIn("`{directory_file}` on `{reconciler_host}` (a host's instance), for step 1's Deviation and "
                          "for step K2", access.group())

    def test_a_committed_slot_runbook_sends_an_ended_pair_at_the_entry_cap_to_the_owners_recovery(self):
        # The owner's drop asks for an ended pair and a serving owner and for no bound, so an ended entry that
        # keeps its pair below the pair cap leaves by the owner's recovery, and the entry cap alone escalates
        # only where no such pair is recorded.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        reclaim, none = choose.partition("- `KeyTaken`, or `EntryCap`")[::2]
        reclaim = reclaim.rpartition("- `EntryCap` with no gone entry the record can shed, where")[2]
        for mark in ("an `Ended` entry whose pair is still recorded", "whether or not its pairs reach the pair cap",
                     "(`VolumeRecord::dropped` in `failover/records.rs`)",
                     "[step P1](#step-p1-recover-the-owner)"):
            with self.subTest("the ended pair goes to the owner's recovery", mark=mark):
                self.assertIn(mark, reclaim)
        for mark in ("and no `Ended` entry whose pair is still recorded",
                     "no operator act frees it on this tree"):
            with self.subTest("the entry cap alone escalates", mark=mark):
                self.assertIn(mark, none.partition("- `LiveCap`")[0])
        with self.subTest("step P1 takes the branch"):
            self.assertIn("or the `EntryCap` branch of step 2", self.step("RB-attach-slots.md", "P1").partition(
                "**Precondition:**")[2].partition("- **Target proof:**")[0])

    def test_a_committed_slot_runbook_verifies_on_the_named_volume_record_ahead_of_the_zone_counts(self):
        # The status sums the attach fields over every active volume of the zone and counts every refusal of
        # the loop, so another volume can hide or mimic the target's change: the record is the check.
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        match = re.search(r"^\| Verification \| (.*) \|$", slots, re.M)
        assert match is not None
        row = match.group(1)
        for mark in ("on the named volume's record first", "sum over every active volume of the zone",
                     "supporting evidence only",
                     "Stall 1 and stall 3: the volume record no longer holds the ended pair",
                     "Stall 2: the record's entry reads `Gone`",
                     "or the record no longer holds it and holds a later attach entry",
                     "sheds the gone entry in the same write (`standby_successor` in `failover/reconcile.rs`)",
                     f"`attach-failed`: no completed check until a read binds the refused request's target (`{rd.TBD}`",
                     "A candidate row of step 1 that leaves its phase, `Recorded` for an `Enrolling` row and "
                     "`Created` for a `Replacing` one, supports the recovery",
                     "a row that stays in it is no deviation"):
            with self.subTest(mark=mark):
                self.assertIn(mark, row)
        for count in ("`zones.attaches.ended_paired`", "`zones.attaches.ended_unpaired`", "`zones.attaches.gone`",
                      "`zones.events.attaches.failed`"):
            with self.subTest("each zone count stands behind the record's read", count=count):
                self.assertIn(count, row.partition("supporting evidence only")[2])
        with self.subTest("no refusal's recovery waits for every candidate row"):
            self.assertNotIn("every candidate row of step 1 leaves phase `Recorded`", row)

    def test_a_committed_slot_runbook_lets_a_live_attach_enroll_below_a_full_set_of_recorded_pairs(self):
        # A new attach counts the live attaches that await enrollment toward the pair cap; a live attach is
        # refused only at a full set of recorded pairs, so below it that attach still enrolls and can take over.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        first = choose.partition("[stall 1](#stall-1-the-pair-cap-is-reached)")[2].partition(
            "- `EntryCap` with an `Ended` entry with no pair")[0]
        for mark in ("Where the recorded pairs alone stay below the cap",
                     "only at a full set of recorded pairs", "`VolumeRecord::enroll` refuses `Full` only there",
                     "Let them enroll before step P1 judges that no host has an enrolled pair",
                     "unless a recorded pair holds its own entry's key",
                     "`VolumeRecord::enroll` refuses it `Shared`", "its host counts as not enrolled"):
            with self.subTest("the stall", mark=mark):
                self.assertIn(mark, first)
        recover = self.step("RB-attach-slots.md", "P1").partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("where the recorded pairs alone reach the pair cap",
                     "Below that it can still enroll", "(`enroll_standby` in `failover/reconcile.rs`)",
                     "unless a recorded pair holds its entry's key (`KeyTaken`)",
                     "wait for it before judging that no host's pair is enrolled"):
            with self.subTest("the recovery", mark=mark):
                self.assertIn(mark, recover)

    def test_a_committed_slot_runbook_names_no_host_by_the_label_of_the_registrants_alone(self):
        # `entries.registrants` is one label for the whole Report and names neither the registering pair nor
        # its host, so every recorded pair that pins no live attach is a candidate until a read binds the key.
        find = self.step("RB-attach-slots.md", "K1")
        action = find.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("list every recorded pair of the volume record that pins no live attach",
                     "these pairs are the candidates", "it names neither the registering pair nor its host",
                     "(`Registrants` in `failover/report.rs`)",
                     "with one candidate it does not show that the candidate is the registrant",
                     f"The read that binds the registering key to one candidate: `{rd.TBD}`"):
            with self.subTest("the candidates", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("no single pair is taken for the registrant"):
            self.assertNotIn("take the host from the volume record's recorded pair that pins no live attach", action)
        invariant = find.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        with self.subTest("the step names a host only by the binding read"):
            self.assertIn("Until that read exists, this step names no host and step K2 stays unrun", invariant)
        before = self.step("RB-attach-slots.md", "K2").partition("**Precondition:**")[2].partition(
            "- **Target proof:**")[0]
        with self.subTest("the stop asks for the bound host"):
            self.assertIn("by the read that binds the registering key to its pair", before)

    def test_a_committed_slot_runbook_routes_an_unrecorded_ended_key_whose_entry_the_record_retains(self):
        # A late Register under the key of a pair the owner has dropped reads `ended-registrant` while the
        # record still retains the entry: no pair is left to drop, the owner's Preempt removes the
        # registration, and step K2, which asks for a recorded pair, stays unrun.
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        unrecorded = find.partition("The volume record lists no pair")[2]
        for mark in ("The owner has dropped the pair, or the record has shed the entry",
                     "still retains the ended or gone entry of the key's number",
                     "that entry names the host", "no pair is left to drop",
                     "(`EndedPreempt` in `storage/device/reservation.rs`,", rd.TBD,
                     "keep step K2 unrun, which asks for a recorded pair",
                     "escalate to `{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, unrecorded)
        with self.subTest("the branch does not wait for a shed entry"):
            self.assertNotIn("and the record retains no entry of its number", find)

    def test_a_committed_ownership_guide_gives_the_owners_drop_to_the_pairs_of_ended_entries_alone(self):
        # The owner drops only a pair whose entry reads `Ended`, so the guide that names the label's producers
        # promises no drop for a pair of a detach-marked attach, and sends it to step K1 of the slot runbook.
        guide = (ROOT / rd.RUNBOOKS / "RB-route-ownership.md").read_text(encoding="utf-8")
        listed = " ".join(guide.partition("- **Listed:**")[2].partition("- **Not listed:**")[0].split())
        self.assertTrue(listed)
        for mark in ("drops it only where its entry reads `Ended`",
                     "(`VolumeRecord::ended_pairs` and `VolumeRecord::dropped` in `failover/records.rs`)",
                     "stays recorded, and no owner drop frees it",
                     "[RB-attach-slots step K1](RB-attach-slots.md#step-k1-find-the-registering-host)"):
            with self.subTest(mark=mark):
                self.assertIn(mark, listed)
        with self.subTest("no drop is promised for every listed pair"):
            self.assertNotIn("The owner past its fencing boundary drops it once a Report shows its key absent.",
                             listed)

    def test_a_committed_slot_runbook_names_warm_up_among_the_holds_that_keep_the_loop_from_an_end(self):
        # A plan under warm-up holds no step, so neither end of a live attach runs while `holds.warm_up` reads
        # true, beside the two holds that withhold the crowded end alone.
        choose = self.step("RB-attach-slots.md", 2).partition("- `LiveCap`:")[2].partition(
            "- none of them is:")[0]
        for mark in ("only while `holds.operator` and `holds.zone_host` read false",
                     "Neither end runs while `holds.warm_up` reads true",
                     "a plan under warm-up holds no step (`plan` in `failover/zone_loop/plan.rs`)"):
            with self.subTest(mark=mark):
                self.assertIn(mark, choose)

    def test_a_committed_slot_runbook_gives_the_three_causes_of_an_unhealthy_bit_after_the_stop(self):
        # HOST-HEALTH turns the bit false for a hold, for a silence past the grace and for a process with no
        # status; the stop produces the second, and the bit does not say which one stands.
        after = self.step("RB-attach-slots.md", "K2").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("Three conditions give it", "(HOST-HEALTH in `host/agent.rs`)", "reports a hold",
                     "is silent past the restart grace after a status other than parked or closing",
                     "holds no status of it for longer than the grace",
                     "The stop of this step produces the second, and the bit does not say which of the three stands",
                     "escalate to `{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, after)

    def test_a_committed_slot_runbook_gives_no_wait_for_a_drop_that_no_process_runs(self):
        # Steps P1 and K2 tell the operator not to wait `{recovery_wait}` for a drop behind the gate, so the
        # Timeout of each gives that wait only for the time after the gate opens.
        for number in ("P1", "K2"):
            step = self.step("RB-attach-slots.md", number)
            timeout = step.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
            with self.subTest("the invariant tells the operator not to wait", step=number):
                self.assertIn("do not wait `{recovery_wait}`", step.partition("**Expected invariant:**")[2].partition(
                    "- **Timeout:**")[0])
            for mark in ("`{recovery_wait}` once the gate opens", "On this tree no wait applies"):
                with self.subTest(step=number, mark=mark):
                    self.assertIn(mark, timeout)

    def test_a_committed_slot_runbook_routes_a_full_pair_set_under_a_serving_owner_that_reads_no_ended_registrant(self):
        # With a serving owner and no registrant under an ended key the drop is the owner's own next step, so
        # the record matches a bullet of its own and does not fall to the step's Deviation.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        serving = choose.partition("- the same pair count with ended pairs recorded, while the owner serves")[2].partition(
            "- `EntryCap` with an `Ended` entry with no pair")[0]
        self.assertTrue(serving)
        for mark in ("does not read `ended-registrant`", "the drop is the owner's own next step",
                     "(`Volume::owner_reclaim` in `storage/volume/authority.rs`)",
                     "step P1 has no owner to recover", rd.TBD, "escalate to `{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, serving)

    def test_a_committed_slot_runbook_splits_the_entry_cap_branch_by_the_owners_state(self):
        # Step P1 recovers an owner that does not serve. An owner that serves and reads no `ended-registrant`
        # drops the pair by its own step, so the branch sends only the first case to step P1.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        branch = choose.rpartition("- `EntryCap` with no gone entry the record can shed, where")[2].partition(
            "- `KeyTaken`, or `EntryCap`")[0]
        absent, serving = branch.partition("Where the owner serves past it")[::2]
        self.assertTrue(serving)
        for mark in ("Where the owner does not serve past its fencing boundary",
                     "[step P1](#step-p1-recover-the-owner)"):
            with self.subTest("an owner that does not serve", mark=mark):
                self.assertIn(mark, absent)
        for mark in ("does not read `ended-registrant`", "step P1 has no owner to recover",
                     "the drop is the owner's own next step", rd.TBD, "escalate to `{escalation_owner}`"):
            with self.subTest("an owner that serves", mark=mark):
                self.assertIn(mark, serving)
        with self.subTest("step P1 takes the branch only for an owner that does not serve"):
            self.assertIn("in each case while the owner does not serve past its fencing boundary",
                          self.step("RB-attach-slots.md", "P1").partition("**Precondition:**")[2].partition(
                              "- **Target proof:**")[0])

    def test_a_committed_slot_runbook_covers_a_retained_attach_under_an_unrecorded_ended_key(self):
        # A format-2 attach that a later detach or force-detach marks is no live attach, so its key is spent
        # and an unrecorded registrant under it reads ended while the record retains the attach entry.
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        unrecorded = find.partition("The volume record lists no pair")[2]
        for mark in ("or the pair was never recorded",
                     "or the attach entry of that number that a later format-2 detach or force-detach marks",
                     "(`VolumeRecord::spent_key` in `failover/records.rs`)",
                     "its ended and gone entries that hold no pair and its detach-marked attach entries"):
            with self.subTest(mark=mark):
                self.assertIn(mark, unrecorded)

    def test_a_committed_slot_runbook_states_that_the_scan_of_step_k2_is_no_snapshot_of_the_table(self):
        # Each record is current when it is read and no later, so the proof narrows the owner case and does not
        # exclude it; the step's class and its second person stand for what the proof leaves open.
        proof = self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
            "- **Action:**")[0]
        limit = proof.partition("These reads do not rule that case out")[2]
        for mark in ("Nor is the scan a snapshot of the table",
                     "a record read early can name the host owner by the time of the stop",
                     "a shard record written behind the scan's page is not in its output",
                     "No step of this runbook holds the host's roles fixed from the scan to the stop",
                     "Treat every stop of this step as one that can reach it",
                     "that is why the step carries the class of an owner-process stop and asks for `{approver}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, limit)

    def test_a_committed_slot_runbook_rolls_the_stop_of_step_k2_back_only_where_no_takeover_committed(self):
        # A next incarnation reads its role from the records, so after a committed takeover a restart returns
        # nothing of the earlier role: the restart is a rollback only where no takeover committed.
        back = self.step("RB-attach-slots.md", "K2").partition("**Rollback or roll-forward:**")[2].partition(
            "- **Evidence:**")[0]
        for mark in ("where no takeover committed, start the process again",
                     "takes the role the records give it (`role` in `host/recover.rs`)",
                     "that role is `Unnamed`, whose wait issues no Register",
                     "or for a retired volume `Retired`, which ends the incarnation with `Exit::Retired` and parks"
                     " the process",
                     "it holds no device and issues only role reads"
                     " (`Exit::parks` in `host/exit.rs`, `wait` in `host/serve.rs`)",
                     "Neither registers, so the restart brings back no registration under the ended key",
                     "a restart returns nothing of it", "No step returns a committed takeover",
                     "[RB-blocker](RB-blocker.md#step-v2-stop-the-stale-process)",
                     "is the one path then"):
            with self.subTest(mark=mark):
                self.assertIn(mark, back)
        with self.subTest("no restart is promised to return the registration after a takeover"):
            self.assertNotIn("start the process again, which returns its registration.", back)
        with self.subTest("no restart is promised to register again"):
            self.assertNotIn("registers under it again", back)
        with self.subTest("a retired role is not said to end the process"):
            self.assertNotIn("ends the process with `Exit::Retired`", back)

    def test_a_committed_slot_runbook_routes_an_ended_pair_that_no_host_registers_under_out_of_own_entry(self):
        # A retained `Ended` entry of the judged host reads `OwnEntry` ahead of both caps. With its pair still
        # recorded and no registrant under its key the owner's drop frees it, so the record has a bullet that
        # splits by the owner's state and does not fall to the step's Deviation.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        own = choose.partition("- `OwnEntry` with a retained `Ended` entry of that host whose pair is still recorded")[2].partition(
            "- `OwnEntry` where the record holds no `Ended` entry")[0]
        self.assertTrue(own)
        absent, serving = own.partition("Where the owner serves past it")[::2]
        self.assertTrue(serving)
        for mark in ("while no host registers under its key", "at any pair count and entry count",
                     "Where the owner does not serve past its fencing boundary",
                     "[step P1](#step-p1-recover-the-owner)"):
            with self.subTest("an owner that does not serve", mark=mark):
                self.assertIn(mark, absent)
        for mark in ("the drop is the owner's own next step", rd.TBD, "escalate to `{escalation_owner}`"):
            with self.subTest("an owner that serves", mark=mark):
                self.assertIn(mark, serving)
        with self.subTest("step P1 takes the branch"):
            self.assertIn("or its `OwnEntry` branch", self.step("RB-attach-slots.md", "P1").partition(
                "**Precondition:**")[2].partition("- **Target proof:**")[0])

    def test_a_committed_slot_runbook_states_the_unhealthy_bit_after_the_stop_as_a_conditional_outcome(self):
        # The silence of the stopped process reaches the bit only where the agent's last sync names the host
        # owner beside a standby elsewhere, and not after a parked or closing status: a report that stays
        # `healthy` is the other outcome and shows no takeover.
        after = self.step("RB-attach-slots.md", "K2").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("can read `unhealthy` on a report after the stop; it does not after every stop",
                     "A report that still reads `healthy` after the grace is the other outcome and no deviation",
                     "the agent's last sync names the host in no such role for the stopped process's volume",
                     "or the process's last status was parked or closing",
                     "One report shows the bit at that report alone",
                     "can have read false between the stop and the report",
                     "once a later sync dropped the role from the agent's view",
                     "read every shard record again as the Target proof does",
                     "A shard whose owner or `(g, E)` differs from its record read before the stop",
                     "Compare `g` beside `E`: a flip starts `E` again at 0 in the next generation (`flipped` in "
                     "`failover/flip.rs`), so a record can read the same owner and the same `E` at another `g`",
                     "a shard record the earlier scan did not return",
                     "The two reads cannot tell such a shard from an unrelated restart or takeover",
                     "treat it as a possible committed takeover: take the second case of the Rollback",
                     "escalate to `{escalation_owner}` with both reads",
                     "read the bit again for as long as the process stays stopped"):
            with self.subTest(mark=mark):
                self.assertIn(mark, after)
        with self.subTest("one healthy report is no proof that the bit never turned"):
            self.assertNotIn("had turned the bit false at no time up to that report", after)
        with self.subTest("no comparison asks for an owner that the first read cannot hold"):
            self.assertNotIn("a shard whose owner moved off this host", after)
        with self.subTest("the comparison reads the generation, as the invariant and the Verification row do"):
            self.assertNotIn("owner or `E` differs", after)

    def test_a_committed_slot_runbook_matches_stall_2_only_by_a_bound_an_unpaired_ended_entry_can_free(self):
        # The bullets are tried in order, so the stall 2 bullet names the two bounds an unpaired `Ended` entry
        # frees. Another host's stale entry under another bound leaves the row to the bullets below.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        wait = choose.partition("- `EntryCap` with an `Ended` entry with no pair, or `OwnEntry` with a retained"
                                " `Ended` entry of that host that has no pair")[2].partition(
            "- `OwnEntry` with a retained `Ended` entry of that host whose pair is still recorded")[0]
        self.assertTrue(wait)
        for mark in ("[stall 2](#stall-2-an-ended-entry-waits-for-its-detach)",
                     "frees the judged host by these two bounds alone",
                     "Under `EntryCap` only an entry the record can shed once it is gone counts",
                     "it binds an instance", "or not its host's last event",
                     "is no attach, detach or force-detach",
                     "stays in the record when it is gone",
                     "(`removable_gone` in `failover/records.rs`)", "(`own_entry_closed` in `failover/standbys.rs`)",
                     "is not this row's stall: go on to the bullets below"):
            with self.subTest(mark=mark):
                self.assertIn(mark, wait)
        with self.subTest("no unpaired entry of any host matches under any bound"):
            self.assertNotIn("- an `Ended` entry with no pair, or `OwnEntry`", choose)

    def test_a_committed_slot_runbook_splits_the_deviation_of_step_p1_by_the_owners_label(self):
        # Stall 3 asks for the label `ended-registrant`. A recovered owner that serves and reads no such label
        # keeps the pairs only because its own drop stands behind the gate, so it takes the wait and escalation.
        after = self.step("RB-attach-slots.md", "P1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        labelled, plain = after.partition("Where it does not")[::2]
        self.assertTrue(plain)
        for mark in ("the owner serves and the pairs stay", "reads `ended-registrant`: see stall 3"):
            with self.subTest("a registrant under an ended key", mark=mark):
                self.assertIn(mark, labelled)
        for mark in ("the drop is the owner's own next step", "(`Volume::owner_reclaim`)", rd.TBD,
                     "escalate to `{escalation_owner}`"):
            with self.subTest("no registrant under an ended key", mark=mark):
                self.assertIn(mark, plain)

    def test_a_committed_slot_runbook_waits_for_no_step_that_stands_behind_the_gate_on_this_tree(self):
        # The enrollment of a live attach and the loop's end of an attach take `StandbyGate`, which no process
        # of this tree holds, so step 2 and step P1 mark both waits blocked and give the escalation.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        enroll = choose.partition("Let them enroll before step P1 judges that no host has an enrolled pair")[2].partition(
            "- the same pair count with ended pairs recorded")[0]
        for mark in (f"no process runs it (`{rd.TBD}`)", "do not wait for it",
                     "go on to step P1 with those hosts counted as not enrolled"):
            with self.subTest("the enrollment", mark=mark):
                self.assertIn(mark, enroll)
        end = choose.partition("- `LiveCap`:")[2].partition("- none of them is:")[0]
        for mark in (f"both ends are behind `StandbyGate` (`{rd.TBD}`)", "do not wait for the end",
                     "escalate to `{escalation_owner}` with the record"):
            with self.subTest("the loop's end", mark=mark):
                self.assertIn(mark, end)
        detach = self.step("RB-attach-slots.md", "E1")
        invariant = detach.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in (f"On this tree: `{rd.TBD}`",
                     "which takes `StandbyGate` (`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`)",
                     "no process requests the detach", "do not wait two settle times for it"):
            with self.subTest("the detach, its invariant", mark=mark):
                self.assertIn(mark, invariant)
        timeout = detach.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
        for mark in ("two settle times once the gate opens", "On this tree no wait applies",
                     "escalate to `{escalation_owner}` with the record and the listing"):
            with self.subTest("the detach, its timeout", mark=mark):
                self.assertIn(mark, timeout)
        slots = " ".join((ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8").split())
        with self.subTest("the paragraph on this tree's reach names the three steps"):
            self.assertIn("The expected invariants of steps E1, P1 and K2 hold once the gate opens", slots)
        recover = self.step("RB-attach-slots.md", "P1").partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("once the gate opens, wait for it before judging that no host's pair is enrolled",
                     f"no process runs it (`{rd.TBD}`)", "count such a host as not enrolled"):
            with self.subTest("the recovery", mark=mark):
                self.assertIn(mark, recover)

    def test_a_committed_slot_runbook_sends_a_paired_entry_that_stays_when_gone_to_the_escalation(self):
        # The owner's drop frees entry space only through an entry the record sheds once it is gone, so the
        # `EntryCap` bullet for a recorded pair asks for such an entry, as the stall 2 bullet does.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        branch = choose.rpartition("- `EntryCap` with no gone entry the record can shed, where")[2].partition(
            "- `KeyTaken`, or `EntryCap`")[0]
        for mark in ("only where the record can shed the entry once it is gone",
                     "by the conditions of the stall 2 bullet above (`removable_gone` in `failover/records.rs`)",
                     "An entry that stays in the record when it is gone frees no entry space by the owner's drop",
                     "it matches the bullet below"):
            with self.subTest(mark=mark):
                self.assertIn(mark, branch)
        rest = choose.partition("- `KeyTaken`, or `EntryCap`")[2].partition("- `LiveCap`")[0]
        with self.subTest("the escalation takes the entry that stays"):
            self.assertIn("and no `Ended` entry whose pair is still recorded and that the record can shed once it"
                          " is gone", rest)

    def test_a_committed_slot_runbook_routes_a_closed_row_that_names_no_bound(self):
        # A volume record that admits no census reservation reads `Closed` before `Closed::of` judges a host,
        # so the row's `closed` is null, no stall fits it, and the step gives it an escalation of its own.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        lead = choose.partition("- an `Ended` entry whose pair the record still holds")[0]
        for mark in ("A row whose `closed` reads null judged no host",
                     "its state is neither fresh nor active, or its origin is no longer intact",
                     "(`reservable` in `failover/reconcile.rs`, which `Zone::enroll` reads ahead of `Closed::of`)",
                     "No stall of this runbook fits such a row and no bullet below applies",
                     "escalate to `{escalation_owner}` with the row and the record"):
            with self.subTest(mark=mark):
                self.assertIn(mark, lead)
        name = self.step("RB-attach-slots.md", 1).partition("**Expected invariant:**")[2].partition(
            "- **Timeout:**")[0]
        with self.subTest("step 1 sends the row on to step 2"):
            self.assertIn("a row whose `closed` reads null names no bound: go on to step 2, which routes it", name)
        slots = " ".join((ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8").split())
        code = slots.partition("## What the code does")[2].partition("### Step 1")[0]
        with self.subTest("the code's paragraph names the row with no bound"):
            self.assertIn("reads `Closed` with that blocker and no bound (`reservable` in `failover/reconcile.rs`)",
                          code)

    def test_a_committed_slot_runbook_gives_the_stop_of_step_k2_the_class_of_an_owner_stop(self):
        # The host agent can read the stopped process's silence as a failed host, so the stop takes the class
        # RB-blocker gives the stop of an owner process, in the step and in the header, under two persons.
        stronger = "IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED"
        stop = self.step("RB-attach-slots.md", "K2")
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        rows = {}
        for row in ("Decision authority", "Highest effect and overlays", "Execution ownership"):
            match = re.search(rf"^\| {row} \| (.*) \|$", slots, re.M)
            assert match is not None, row
            rows[row] = match.group(1)
        effect = stop.partition("**Effect:**")[2].partition("- **Precondition:**")[0]
        before = stop.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        with self.subTest("the step's effect"):
            self.assertEqual(effect.strip(), stronger)
        with self.subTest("the step's approver"):
            self.assertIn("`{approver}`, not the requester, agrees", before)
        with self.subTest("the header's effect"):
            self.assertTrue(rows["Highest effect and overlays"].startswith(f"{stronger} (step K2,"),
                            rows["Highest effect and overlays"])
        with self.subTest("the header's authority"):
            self.assertIn("`{oncall}` and `{approver}` for the stop of step K2", rows["Decision authority"])
        with self.subTest("the header's observer"):
            self.assertIn("`{approver}` observes step K2", rows["Execution ownership"])

    def test_a_committed_slot_runbook_classes_its_stop_as_the_stop_of_an_owner_process_and_holds_its_checks(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        strongest = "IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED"
        stop = self.step("RB-attach-slots.md", "K2")
        self.assertEqual(stop.partition("**Effect:**")[2].partition("- **Precondition:**")[0].strip(), strongest)
        highest = re.search(r"^\| Highest effect and overlays \| (.*) \|$", slots, re.M)
        authority = re.search(r"^\| Decision authority \|.*$", slots, re.M)
        assert highest is not None and authority is not None
        self.assertTrue(highest.group(1).startswith(f"{strongest} (step K2"), highest.group(1))
        self.assertIn("`{approver}` for the stop of step K2", authority.group())
        self.assertIn("`{approver}`, not the requester, agrees",
                      stop.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        proof = stop.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("a read of the volume's shard record", "read the role the shard record names the host in",
                     "List the other shards the host owns whose records name a standby on another host",
                     "HOST-HEALTH in `host/agent.rs`", "which the stop does not interrupt once it runs",
                     "the owner's planned transfer while the process is stopped",
                     "Treat every stop of this step as one that can reach it",
                     "more than `{stall_stop_max}` shards", "a shard whose standby is not live",
                     "This step is stricter and admits no listed shard",
                     "so both bounds hold at every stop it admits",
                     "do not stop; escalate to `{escalation_owner}`"):
            self.assertIn(mark, proof)
        self.assertIn("do not repeat the stop on another host",
                      stop.partition("**Retry or reconcile:**")[2].partition("- **Rollback or roll-forward:**")[0])
        back = stop.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        self.assertIn("None for a takeover the stop started", back)
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        self.assertNotIn("pauses the role", find)
        # The stop ends whatever the process does under the new entry: a wait at its next read of the stop flag,
        # and for a host the record names owner a serving tenure at the end of its turn.
        for mark in ("it ends what the host's process does under its new entry",
                     "the wait of a host that the shard record names standby or in no role, at the process's next "
                     "read of the stop flag",
                     "the serving tenure of a host that the record names owner, at the end of its turn (`wait_with` "
                     "and `serve` in `host/serve.rs`)"):
            with self.subTest("the stop on a host that attached again", mark=mark):
                self.assertIn(mark, find)
        with self.subTest("the stop is not said to end a wait alone"):
            self.assertNotIn("it ends the wait the host's process holds under its new entry", find)
        # The health rule judges only a role whose record names the host owner beside a standby on another host,
        # so a false bit reaches those shards and is not said to reach every shard the host owns.
        whole = " ".join(stop.split())
        for mark in ("which can move every shard the host owns whose record names a standby on another host, and "
                     "with none it ends the owner",
                     "In both cases the false bit can move every shard the host owns whose record names a standby "
                     "on another host (`healthy` in `host/agent.rs`)"):
            with self.subTest("the reach of the health bit", mark=mark):
                self.assertIn(mark, whole)
        for wide in ("which can move every shard the host owns, and with none",
                     "it can move every shard the host owns: run the roll-forward"):
            with self.subTest("the bit is not said to move every shard", wide=wide):
                self.assertNotIn(wide, whole)

    def test_a_committed_slot_runbook_starts_the_stopped_process_again_where_the_record_names_its_host_owner(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        stop = self.step("RB-attach-slots.md", "K2")
        seen = stop.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("A read of the volume's shard record after the stop names the host in the role",
                     "A `healthy` reading does not show that", "`consumed` in `failover/flip.rs`",
                     "while the shard's owner process is stopped"):
            self.assertIn(mark, seen)
        missed = stop.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("The shard record read after the stop names the host owner of this volume, with or without a "
                     "standby", "No process serves the shard.",
                     "With no standby named, no host takes it over, and the bit falls at the next designation",
                     "the sync that names a standby on another host turns it false in the agent's turn that takes "
                     "that sync",
                     "With a standby on another host already named, the bit falls as soon as that status is older "
                     "than the grace, with no further write",
                     "run the roll-forward below at once", "do not wait for the key or for the grace"):
            self.assertIn(mark, missed)
        self.assertNotIn("names the host owner with no standby, on this volume", missed)
        forward = stop.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        for mark in ("Roll forward by the role the shard record read after the stop names the host in",
                     "Owner: start the process again at once: `TBD - BLOCKS EXECUTION`",
                     "`classify` and `recover` in `host/recover.rs`", "`receive` in `host/agent.rs`",
                     "What that restart ends in goes by the host's latest entry on the volume record",
                     "Where it reads `Ended`, as step K1 read it, the restart refuses `Local::Ended`",
                     "the incarnation ends `Exit::Refused` and parks",
                     "`Restart::run` and `disposition` in `failover/restart.rs`",
                     "`restart_exit` in `host/recover.rs`",
                     "no report reads the volume's entry `serving`, and no wait brings it",
                     "Another host's takeover recovers the shard: that of a standby the record names with its pair "
                     "enrolled on a live attach",
                     "that of a host the loop attaches fresh to the retained volume and designates, which "
                     "`need-fresh` counts",
                     "`owner-attach-ended` counts the shard in both cases",
                     "[a transfer to an ended target](RB-handoff.md#a-transfer-to-an-ended-target)",
                     "Where the host holds a live attach again under a new entry, the restart can serve",
                     "reads the volume's entry `entries.phase` `serving`",
                     "an entry in another phase, or no entry of the volume, past `{recovery_wait}`",
                     "Standby: start the process again at once: `TBD - BLOCKS EXECUTION`, and do not wait for the "
                     "owner to drop the pair",
                     "NAMED-PAIR-KEPT, `droppable` in `host/duties.rs`",
                     "that drop cannot come while this branch applies",
                     "ENROLL-BEFORE-REGISTER in `host/recover.rs`",
                     "Where it reads `Ended`, the process publishes `entries.role` `unrecorded` and starts no takeover",
                     "`standing` and `stand_by` in `host/recover.rs`",
                     "the shard has no standby that can take it over",
                     "`need_of` in `failover/standbys.rs`",
                     "the owner drops the pair only after a designation names another host",
                     "the process takes a nomination once its `standby` status is fresh",
                     "start no planned transfer of the shard to this host",
                     "a planned transfer names the host owner while its process is stopped"):
            self.assertIn(mark, forward)
        self.assertNotIn("once the owner dropped the pair", forward)
        self.assertNotIn("an entry in another phase past `{recovery_wait}`", forward)
        self.assertIn("the shard record read after the stop",
                      stop.partition("**Evidence:**")[2])
        verified = re.search(r"^\| Verification \|.*$", slots, re.M)
        assert verified is not None
        self.assertIn("a shard record read after the stop that names the host owner", verified.group())
        self.assertIn("where the host holds a live attach again under a new entry, a host report issued after step "
                      "K2's roll-forward reads the volume's entry `entries.phase` `serving`", verified.group())
        self.assertIn("where the host's latest entry reads `Ended`, no report reads the entry `serving`",
                      verified.group())
        self.assertIn("for one that names the host standby, a host report issued after the roll-forward reads the "
                      "volume's entry `entries.role` `standby` where the host holds a live attach again under a new "
                      "entry, and `unrecorded` where its latest entry reads `Ended`", verified.group())

    def test_a_committed_slot_runbook_reads_a_standby_named_behind_the_stop_as_a_late_designation_too(self):
        stop = self.step("RB-attach-slots.md", "K2")
        missed = stop.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("No write names this step's host owner of the volume behind a target proof that held, while the "
                     "host's latest entry reads `Ended`",
                     "and neither commits for such a host",
                     "Its own process starts no takeover without its enrolled pair on a live attach (`stand_by` in "
                     "`host/recover.rs`)",
                     "the owner's transfer reads the volume record behind the shard read its write conditions on and "
                     "refuses a target with none (ENDED-GRANTS-NOTHING in `host/lane.rs`)",
                     "A read after the stop that names the host standby is one of two",
                     "a target proof that did not hold, or a designation computed before the end of the host's "
                     "attach that committed behind a proof that held",
                     "A designation tests the host's enrolled pair on a volume record it reads ahead of its shard "
                     "read",
                     "writes by a compare-and-swap on the shard record alone (`Reconciler::designate` in "
                     "`failover/reconcile.rs`)",
                     "the end of an attach writes the volume record alone (`Reconciler::end_attach`)",
                     "fails no condition of its write",
                     "Roll forward by that role in both",
                     "record in the evidence the `ver` of the shard record's item",
                     "an equal `ver` shows a proof read wrong",
                     "a changed one a write that committed behind the read"):
            self.assertIn(mark, missed)
        for withdrawn in ("host owner or standby of the volume behind a target proof that held",
                          "failed the target proof the same way",
                          "a designation needs the host's enrolled pair on a live attach"):
            with self.subTest(withdrawn=withdrawn):
                self.assertNotIn(withdrawn, missed)

    def test_a_committed_slot_runbook_stops_no_host_its_record_names_in_a_role_and_compares_two_scans(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        stop = self.step("RB-attach-slots.md", "K2")
        proof = stop.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("Abort when the shard record names the host owner of the volume, with or without a standby",
                     "or names it standby", "and when one of the other records read again names the host owner",
                     "this step stops no owner process by plan", "It stops no named standby either",
                     "under its own target proofs (steps T2 and V2)"):
            self.assertIn(mark, proof)
        self.assertNotIn("start no takeover", proof)
        seen = stop.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("a second scan of every shard record",
                     "names for each shard the owner and the `(g, E)` the first scan named",
                     "returns no shard record the first did not",
                     "One `health` read does not show that", "the bit reads `healthy` again"):
            self.assertIn(mark, seen)
        missed = stop.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("can be such a shard, whatever `health` reads by then", missed)
        self.assertIn("the shard records of the scan before the stop and of the scan after it",
                      stop.partition("**Evidence:**")[2])
        verified = re.search(r"^\| Verification \|.*$", slots, re.M)
        assert verified is not None
        self.assertIn("names for each shard the owner and the `(g, E)` the scan before the stop named",
                      verified.group())
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        self.assertNotIn("or the tenure", find)
        self.assertNotIn("Go on to step K2", find)

    def test_a_committed_create_in_flight_is_retried_only_for_a_pending_receipt(self):
        # The loop's replace step takes a receipt only while its request's generation is above its shard record's,
        # and `create_attempt` refuses any other before the provider call. So no sentence promises the retry of a
        # create in flight to every receipt: the scope of RB-volume-unnamed and the stop of RB-orphan-cleanup
        # step 2 name the pending receipt, and say that the call which settles another receipt's token has no
        # production command.
        strand = (ROOT / rd.RUNBOOKS / "RB-volume-unnamed.md").read_text(encoding="utf-8")
        scope = re.search(r"^\| Applies to / excludes \|.*$", strand, re.M)
        assert scope is not None
        for mark in ("The loop's retry of that create records the volume only where the receipt is pending, its "
                     "request's generation one above the shard record's (`replace` in "
                     "`failover/zone_loop/replace.rs`, `pending` in `failover/zone_loop/plan.rs`)",
                     "a receipt at or below its shard record's generation gets no retry",
                     "the call that settles its token, `Reconciler::create_replacement`, has no production command "
                     "(step 2's Deviation)"):
            with self.subTest("the scope of the stranded volume", mark=mark):
                self.assertIn(mark, scope.group())
        with self.subTest("the retry is not promised to every receipt"):
            self.assertNotIn("The retry of that create records the volume (`Reconciler::create_replacement`)",
                             scope.group())
        orphan = self.step("RB-orphan-cleanup.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("While EC2 keeps the token, a retry of the create under it gets this volume and records it in "
                     "the receipt (`create_at`)",
                     "The loop runs that retry only for a pending receipt (`replace` in "
                     "`failover/zone_loop/replace.rs`, `pending` in `failover/zone_loop/plan.rs`)",
                     "For a receipt at or below its shard record's generation `Reconciler::create_attempt` refuses "
                     "before the provider call",
                     f"`Reconciler::create_replacement`, has no production command: `{rd.TBD}`",
                     "A pending receipt that also reads `held` gets no retry until its hold is released"):
            with self.subTest("the orphan's stop", mark=mark):
                self.assertIn(mark, orphan)
        with self.subTest("the retry is not promised to every receipt"):
            self.assertNotIn("the retry of the create under it gets this volume", orphan)

    def test_a_committed_orphan_listing_finds_a_volume_left_alone_under_a_token_the_receipt_holds_with_another(self):
        # A dropped token leaves two volumes under one value, and the receipt records the second. Once that one
        # is retired and deleted, the first stands alone under a token equal to the receipt's, which records
        # another volume: the listing takes it as a candidate, and the orphan test reads the receipt the same way.
        listed = self.step("RB-orphan-cleanup.md", 1)
        held = listed.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        with self.subTest("the invariant reads the receipt beside the count"):
            self.assertIn("one volume per token value, which the receipt of the token's shard records wherever that "
                          "receipt reads `Created` at the token's generation and attempt", held)
        found = listed.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("two or more volumes under one token value: a forgotten token",
                     "Once the receipt has recorded one of them, each other one is a candidate",
                     "A volume alone under its token is a candidate as well where the receipt of its token's shard "
                     "reads `Created` at the token's own generation and attempt with another volume",
                     "the volume the receipt records was retired and deleted, and the receipt keeps it",
                     "Step 2 proves it an orphan, or a volume left `Provisioning` when its record reads so"):
            with self.subTest("the listing's candidates", mark=mark):
                self.assertIn(mark, found)
        with self.subTest("a third volume under one token is no less a candidate"):
            self.assertNotIn("two volumes under one token value", found)
        with self.subTest("each unrecorded volume is a candidate, not one of a pair"):
            self.assertNotIn("the other is the candidate", found)
        proved = self.step("RB-orphan-cleanup.md", 2).partition("**Expected invariant:**")[2].partition(
            "- **Timeout:**")[0]
        with self.subTest("the orphan test names the receipt's volume by the token"):
            self.assertIn("or it reads `Created` at the token's generation and attempt with another volume", proved)
        with self.subTest("the orphan test asks for no pair in the listing"):
            self.assertNotIn("the other volume of the token's pair", proved)

    def test_a_committed_orphan_listing_reads_the_receipt_of_each_token_ahead_of_its_candidates(self):
        # The listing shows two or more volumes under one token and nothing else. Every other candidate of the
        # step, and its invariant, compare a token with the receipt of the token's shard, the candidate under a
        # superseded receipt reads the shard record too, and step 2 takes only a candidate this step chose: the
        # Action holds both reads, for a group of one volume too.
        listed = self.step("RB-orphan-cleanup.md", 1)
        action = listed.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("Parse each token value as step 2's Target proof states and read the receipt "
                     "`replacement#<shard>` of its shard, with the receipt's `request`, `attempt` and `phase`, and "
                     "the shard record `shard#<shard>`, with its generation and its active and spare volumes "
                     "([reading a store record](README.md#reading-a-store-record))",
                     "the invariant and each rule of this step's Deviation read that receipt, and the rule of a "
                     "superseded receipt reads the shard record beside it, for a group of one volume as for a "
                     "larger one",
                     "by the listing alone only a token value that two or more volumes carry stands out"):
            with self.subTest("the listing's Action reads the receipts and the shard records", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("the receipt alone does not serve every rule"):
            self.assertNotIn("each rule of this step's Deviation read that receipt, for a group of one", action)
        found = listed.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("the rule that reads the shard record"):
            self.assertIn("that receipt is superseded (its generation is at or below the shard record's; step 2) "
                          "and the shard record names the volume in no role", found)
        with self.subTest("the read stands ahead of the untagged listing"):
            read = action.find("read the receipt `replacement#<shard>` of its shard")
            untagged = action.find("Then run the same command without the tag filter")
            self.assertTrue(-1 < read < untagged, (read, untagged))
        with self.subTest("the step's access holds the store read"):
            row = re.search(r"^\| Required access \|.*$",
                            (ROOT / rd.RUNBOOKS / "RB-orphan-cleanup.md").read_text(encoding="utf-8"), re.M)
            self.assertIn("`{store_read_role}`", row.group(0))
        proof = self.step("RB-orphan-cleanup.md", 2).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        with self.subTest("step 2's Target proof states the parse the listing uses"):
            self.assertIn("the namespace (32 hexadecimal digits), then the shard, generation and attempt", proof)
        candidate = self.step("RB-orphan-cleanup.md", 2).partition("**Precondition:**")[2].partition(
            "- **Target proof:**")[0]
        with self.subTest("step 2 takes only what the listing chose"):
            self.assertIn("a candidate volume from step 1, or a volume whose record reads retired", candidate)

    def test_a_committed_release_of_a_create_in_flight_is_the_release_of_a_pending_receipt(self):
        # RB-correlated-hold releases only a receipt whose request's generation is one above its shard record's,
        # and the loop repeats a token only for such a receipt, so each runbook that sends a held create in
        # flight to that release names the pending receipt and says what an earlier receipt gets.
        strand = self.step("RB-volume-unnamed.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("Where the receipt is pending, its request's generation one above the shard record's",
                     "Where the pending receipt also reads `held`, no retry runs",
                     "The release of a pending receipt is [RB-correlated-hold](RB-correlated-hold.md)'s",
                     "After the release of that pending receipt the retry gets this volume and records it",
                     "A receipt at or below its shard record's generation gets neither a retry nor that release",
                     "the loop's replace step takes a receipt only while it is pending",
                     "`Reconciler::create_attempt` refuses it before the provider call, `Held` under a hold and "
                     "otherwise `Stale` once the shard record holds the receipt's generation",
                     "RB-correlated-hold releases no such receipt (its step 2's Deviation)",
                     f"`Reconciler::create_replacement`, has no production command: `{rd.TBD}`"):
            with self.subTest("the stranded volume's stop", mark=mark):
                self.assertIn(mark, strand)
        with self.subTest("no release is promised to a receipt the hold runbook does not release"):
            self.assertNotIn("The release is [RB-correlated-hold]", strand)
        orphan = self.step("RB-orphan-cleanup.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("[RB-correlated-hold](RB-correlated-hold.md) releases a pending receipt alone",
                     "a held receipt at or below its shard record's generation gets no release there"):
            with self.subTest("the orphan's stop", mark=mark):
                self.assertIn(mark, orphan)
        hold = " ".join((ROOT / rd.RUNBOOKS / "RB-correlated-hold.md").read_text(encoding="utf-8").split())
        with self.subTest("the hold runbook"):
            self.assertIn("the release of that receipt, where it is the pending receipt step 2 admits, does not wait "
                          "for it", hold)

    def test_a_committed_stranded_volume_ties_a_provisioning_record_to_its_tag_under_either_test(self):
        # Both tests of step 2 read the shard the tag names, and a tag can be stale or copied, so a record that
        # reads `Provisioning` needs the tie whichever test admits it; a record with an attach had its create
        # settled, since the loop records an attach only behind a receipt that reads `Created` with the volume.
        held = self.step("RB-volume-unnamed.md", 2).partition("**Expected invariant:**")[2].partition(
            "- **Timeout:**")[0]
        for mark in ("The first test rests on the same tag",
                     "a record that reads `Provisioning` as `provision` wrote it needs the same tie under it",
                     "[RB-orphan-cleanup step 4](RB-orphan-cleanup.md#step-4-retire-a-volume-left-provisioning)",
                     "the receipt of the token's shard records this volume, as a superseded receipt does, or the "
                     "audit record names the tag's token",
                     "A record that holds an attachment event, a pair or a state past `Provisioning` needs neither",
                     "the loop records a replacement's attach only behind a receipt that reads `Created` with that "
                     "volume (`replace` in `failover/zone_loop/replace.rs`)",
                     "no receipt reads `Issued` under its real token"):
            with self.subTest(mark=mark):
                self.assertIn(mark, held)
        with self.subTest("the first test is not exempt for every volume no receipt records"):
            self.assertNotIn("The first test needs no such read where a superseded receipt records the volume", held)

    def test_a_committed_host_drain_gives_a_draining_slot_host_no_standby_role_on_a_later_tick(self):
        # DRAIN-YIELDS: the plan gives a draining host no new standby role. A census entry's host the record names
        # in no role takes no step, the plan ends its live attach, and where that attach takes no end the host
        # yields its slot as a lost host does. So the tick that spans the edit is the one way to a standby role.
        text = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        code = " ".join(text.partition("## What the code does")[2].partition("### Step 1")[0].split())
        with self.subTest("the bullet on directory states"):
            self.assertIn("A later tick gives it no standby role (DRAIN-YIELDS in `failover/zone_loop/plan.rs`)",
                          code)
        drain = self.step("RB-host-replacement.md", 1).partition("**Expected invariant:**")[2].partition(
            "- **Timeout:**")[0]
        for mark in ("the host takes no new role, with two exceptions",
                     "A later tick gives it none (DRAIN-YIELDS in `failover/zone_loop/plan.rs`)",
                     "at `E` above 0, names neither owner nor standby",
                     "takes no attach record, attach request or designation",
                     "the plan ends its live attach of the active volume (`Zone::ends`)",
                     "A draining slot host whose attach takes no end yields its slot",
                     "where the entry binds no instance, or its recorded pair is under a key that is neither the "
                     "entry's own nor a spent one, or where the host holds no live attach",
                     "as a host that reads lost does (`drained` and `Zone::slot_failed`)",
                     "reserves the slot for another host, or for the live named standby alone",
                     "the attach stays live with no end",
                     "At `E = 0` no host is designated: `Reconciler::designate` refuses a record with no attempt",
                     "The draining host the record already names standby keeps that role and its census entry "
                     "while it holds a live attach"):
            with self.subTest("step 1", mark=mark):
                self.assertIn(mark, drain)
        for gone in ("A later tick can", "resumes its enrollment", "Whether the loop reaches that state"):
            with self.subTest("no later designation is left open", gone=gone):
                self.assertNotIn(gone, " ".join(text.split()))

    def test_a_committed_drain_gives_the_draining_host_no_standby_role_on_a_later_tick(self):
        # RB-handoff step 5 is the step RB-host-replacement step 1 follows, so it states the same rule: under
        # DRAIN-YIELDS only the tick that spans the edit can name the draining host standby, and the step marks no
        # later designation as an open question.
        drain = self.step("RB-handoff.md", 5)
        holds = drain.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("A tick later than the one that spans the edit gives the host no standby role (DRAIN-YIELDS in "
                     "`failover/zone_loop/plan.rs`)",
                     "at `E` above 0, names neither owner nor standby takes no attach record, attach request or "
                     "designation",
                     "the plan ends its live attach of the active volume (`Zone::ends`)",
                     "A draining slot host whose attach takes no end yields its slot",
                     "where the entry binds no instance, or its recorded pair is under a key that is neither the "
                     "entry's own nor a spent one, or where the host holds no live attach",
                     "as a host that reads lost does (`drained` and `Zone::slot_failed`)",
                     "reserves the slot for another host, or for the live named standby alone",
                     "At `E = 0` no host is designated: `Reconciler::designate` refuses a record with no attempt",
                     "The draining host the record already names standby keeps that role and its census entry "
                     "while it holds a live attach",
                     "One designation can still land across the edit"):
            with self.subTest("the expected invariant", mark=mark):
                self.assertIn(mark, holds)
        again = drain.partition("**Retry or reconcile:**")[2].partition("- **Rollback or roll-forward:**")[0]
        with self.subTest("a later pass"):
            self.assertIn("allows it only in the tick that spans the edit, and a later tick gives the host none "
                          "(DRAIN-YIELDS), so say in the escalation which read first showed the role", again)
        for gone in ("#2598", "Whether the planner reaches that state", "resumes the entry host's enrollment",
                     "reads a retiring entry host as failed only once it holds no live attach"):
            with self.subTest("no later designation is left open", gone=gone):
                self.assertNotIn(gone, drain)
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        for code in ("retiring(view, host) && (volume.live(host).is_none() || unended)",
                     "|| drained(self.view, records, host)",
                     "let failed = |host| self.slot_failed(records, host) || ends.contains(&host);"):
            with self.subTest("the plan's rule the step is written from", code=code):
                self.assertIn(code, plan)

    def test_a_committed_return_reads_every_owner_entry_before_the_hold_clears(self):
        # `assess` puts the owner's hold on a row only where the enrollment set no blocker of its own, so a
        # `NoCandidate` or `Closed` row, and an `Enrolling` row with its own blocker, hides an owner that came to
        # hold behind its verified batch. The owner entries show it, and the game day's reach keeps the same read.
        clear = self.step("RB-zone-return.md", 5)
        before = clear.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("and the owner entry of every shard of the zone, in a report issued after the last batch is "
                     "verified",
                     "stands at the record's tenure",
                     "reads `entries.recovery.outcome` `completed` and `entries.serving` `serving`, as step 4 reads "
                     "it",
                     "The rows do not give that read",
                     "A `NoCandidate` or `Closed` row carries the enrollment's own blocker",
                     "so does an `Enrolling` row whose enrollment set one",
                     "the plan adds the owner's hold only to a row with no blocker of its own",
                     "An owner entry that does not stand at the record's tenure, or that falls short of a completed "
                     "recovery and `serving`",
                     "whatever its row reads",
                     "on a row that carries no blocker of its own the blocker shows a shard that came to hold"):
            with self.subTest("step 5", mark=mark):
                self.assertIn(mark, before)
        with self.subTest("the rows are not said to show every hold"):
            self.assertNotIn("Every host of the zone has started, so the blocker shows a shard that came to hold",
                             before)
        with self.subTest("the evidence"):
            self.assertIn("the owner entries the precondition read", clear.partition("**Evidence:**")[2])
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        verified = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verified is not None
        with self.subTest("the verification row"):
            self.assertIn("and so does an owner entry that step 5's precondition reads short of `serving` at the "
                          "record's tenure, whatever its row reads", verified.group())
        reach = package(CTX["gamedays"], "GD-5")["oracle"]["reach"]
        for mark in ("the shard records, the owner entries and the host parts of the named standbys that "
                     "RB-zone-return step 5's precondition reads over every shard of the AZ",
                     "every shard's owner entry stands at its record's tenure and reads "
                     "`entries.recovery.outcome` `completed` and `entries.serving` `serving`"):
            with self.subTest("the game day's reach", mark=mark):
                self.assertIn(mark, reach)

    def test_a_committed_return_reads_every_named_standbys_host_part_before_the_hold_clears(self):
        # The host-side blocker is one value: a held restart, then the owner entry's hold, then the named standby's
        # `SelfSuspect`, and `assess` puts it on a row only behind the enrollment's own blocker. So a row with a
        # blocker of its own hides a standby that suspects itself as it hides an owner that holds, and a row with
        # none shows the standby only while its owner reads other than live or unhealthy. The standby's host part
        # shows the dwell itself, and the game day's reach keeps the same read.
        clear = self.step("RB-zone-return.md", 5)
        before = clear.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("and the host part of every host that a shard record of this repetition names standby, in a "
                     "report issued after the last batch is verified, reads `detector.self_suspect_us` 0",
                     "Nor do the rows give the standby's read",
                     "The named standby's `SelfSuspect` is the last part of the same host-side blocker",
                     "where the shard holds no held restart and its owner entry no hold",
                     "(`Zone::host_side` and `assess`)",
                     "a row with a blocker of its own does not show a named standby that suspects itself",
                     "only while the loop reads the owner other than live or the owner's host part reads `health` "
                     "`unhealthy` (`Zone::standby_side`)",
                     "the host part's read takes the standby's dwell itself, whatever the owner reads",
                     "in every row, every owner entry and every named standby's host part",
                     "A named standby whose host part reads `detector.self_suspect_us` above 0: the standby "
                     "suspects itself, whatever its shard's row reads",
                     "[a host that suspects itself](RB-blocker.md#a-host-that-suspects-itself) for that host",
                     "reads the field null, or that has no report issued after the last batch is verified, leaves "
                     "the read open"):
            with self.subTest("step 5", mark=mark):
                self.assertIn(mark, before)
        with self.subTest("the evidence"):
            self.assertIn("the host part of each named standby", clear.partition("**Evidence:**")[2])
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        verified = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verified is not None
        with self.subTest("the verification row"):
            self.assertIn("and a named standby whose host part that precondition reads with "
                          "`detector.self_suspect_us` above 0, whatever its shard's row reads", verified.group())
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        for code in ("owner_side(records, owner).or_else(|| self.standby_side(records))",
                     "blocker: blocker.or(host_side),",
                     "(takes_over && suspecting.is_some_and(|left| left > 0)).then_some(Blocker::SelfSuspect)"):
            with self.subTest("the plan's rule the step is written from", code=code):
                self.assertIn(code, plan)
        reach = package(CTX["gamedays"], "GD-5")["oracle"]["reach"]
        with self.subTest("the game day's reach"):
            self.assertIn("and the host part of every host those records name standby reads "
                          "`detector.self_suspect_us` 0", reach)

    def test_a_committed_store_hold_says_which_held_restart_reaches_a_report(self):
        # A restart held on a store error other than `unknown` that ended `Exit::Held` hands over no final status:
        # `held_status` builds one for the unknown bump alone, `held_load_status` builds one for a bring-up held on
        # a refused warm load alone, and the process has ended. The agent then seals no
        # entry of the shard, so `hold-store`, which reads the entry's recovery part, has nothing to fire on, the
        # producer-missing gauge counts the volume and the shard reads silent. The section says so before step S1,
        # whose precondition reads that entry, and step S1 keeps the read of denied calls GD-6's deny phase rests on.
        text = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        found = re.search(r"^## A restart held on a store error\n.*?(?=^### Step S1: )", text, re.M | re.S)
        assert found is not None
        section = " ".join(found.group().split())
        for mark in ("A hold of this section whose incarnation ended `Exit::Held` leaves the host agent no entry of "
                     "the shard to seal",
                     "the host code builds a held incarnation's final status for a restart held after a bump "
                     "whose reply is unknown (`held_status` in `host/recover.rs`; "
                     "[RB-unknown-write](RB-unknown-write.md)) and for a bring-up held on a refused warm load "
                     "(`held_load_status` there; the row `load-refused` of "
                     "[RB-route-recovery](RB-route-recovery.md)), a hold of this section is neither",
                     "and the process that held has ended",
                     "So `hold-store` fires on such a hold only where the owner binary, which does not ship on this "
                     "tree ([RB-activation](RB-activation.md)), publishes the refused attempt in a status of its own",
                     "Until it does, the host's reports hold no entry of the shard, as for an owner process that "
                     "stopped publishing",
                     "the host part's `producer.missing` counts the volume (`producer-missing`)",
                     "the shard's row reads class `silent` (`shard-silent`), both on the telemetry route",
                     "Step S1's precondition then has no entry to read",
                     "One cause has a source outside the report, the read of the writer principal's denied calls, "
                     "which is `TBD - BLOCKS EXECUTION`"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        check = self.step("RB-blocker.md", "S1")
        for mark in ("**Precondition:** `entries.recovery.store` names a class other than `unknown`.",
                     "the read of that principal's denied calls is `TBD - BLOCKS EXECUTION`"):
            with self.subTest("step S1", mark=mark):
                self.assertIn(mark, check)
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/recover.rs", "entry.held_restart().then(|| Status {"),
                           ("host/recover.rs", "entry.held_load().then(|| Status {"),
                           ("failover/report.rs", "Some(RecoveryNext::Hold),\n                Some(StoreClass::"
                            "Unknown),\n            )\n    }"),
                           ("host/exit.rs", "Self::Stopped | Self::Rerun(_) | Self::Held { .. } | Self::Deposed | "
                            "Self::Fault(_) => {\n                false"),
                           ("host/agent.rs", "fn own_entry(status: &Status) -> Option<VolumeEntry> {\n        let "
                            "entry = status.entry?;"),
                           ("host/agent.rs", "producer_missing(owned.iter().map(|&(shard, volume)| {\n"
                            "                (entries.iter()).any(|entry| {"),
                           ("failover/report/status/build.rs", "entry.map_or(Class::Silent, |(_, entry)| "
                            "entry_class(entry))")):
            with self.subTest("the code the section is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))
        rows = {row["id"]: row for row in json.loads((ROOT / ALARMS).read_text(encoding="utf-8"))["rows"]}
        page = rows["hold-store"]
        with self.subTest("the page reads the entry's recovery part"):
            self.assertEqual((page["source"], page["signal"], page["where"]),
                             ("report", "entries.recovery.store", [{"field": "entries.recovery.next", "in": ["hold"]}]))
            self.assertTrue({"refused", "unavailable"} <= set(page["condition"]["values"]))
            self.assertNotIn("unknown", page["condition"]["values"])
        for name, signal in (("producer-missing", "producer.missing"), ("shard-silent", "zones.classes.silent")):
            with self.subTest("the rows that show the hold", row=name):
                self.assertEqual((rows[name]["signal"], rows[name]["route"]), (signal, "telemetry"))

    def test_a_committed_store_hold_says_when_an_entry_the_agent_took_before_the_hold_leaves_the_reports(self):
        # The agent keeps one status a volume, whichever incarnation published it, and seals an entry for each fresh
        # kept status that carries one. So an entry the agent took before a hold that ended `Exit::Held` stays in the
        # reports until a later status of the volume replaces the kept one, or until the kept status is `STALE_US`
        # past its arrival. An incarnation's `Starting` status holds no entry: the held incarnation's replaces an
        # earlier incarnation's status, and the rerun's replaces one the held incarnation published behind its own.
        # While the entry seals, the producer-missing gauge leaves the volume uncounted and the shard's row reads
        # the owner's entry. The section says so before step S1, so an operator does not read the two telemetry
        # rows' delay as a deviation.
        text = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        found = re.search(r"^## A restart held on a store error\n.*?(?=^### Step S1: )", text, re.M | re.S)
        assert found is not None
        section = " ".join(found.group().split())
        for mark in ("An entry of the shard that the agent took before the hold leaves the reports first",
                     "The agent keeps the last status it took of a volume, whichever incarnation published it, and "
                     "seals that status's entry until a later status of the volume replaces it (`receive` in "
                     "`host/agent.rs`) or until the status is `STALE_US`, three status periods, past its arrival "
                     "(`fresh_at`)",
                     "An incarnation's `Starting` status, which its starter publishes before the recovery runs "
                     "(`recover` in `host/recover.rs`), holds no entry for the agent to seal (`Status::idle`; "
                     "`own_entry`)",
                     "the held incarnation's replaces an earlier incarnation's status, and the rerun's replaces a "
                     "status the held incarnation published behind its own",
                     "While the agent seals the entry, `producer.missing` leaves the volume uncounted unless the "
                     "entry's phase is `Standby` (`seal`)",
                     "the shard's row reads the class of the owner's entry at the record's tenure (`class` in "
                     "`failover/report/status/build.rs`)",
                     "so both rows show the hold only once that entry has left"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        with self.subTest("the section narrows the entry to no one incarnation"):
            self.assertNotIn("An entry of the shard that an earlier incarnation published", section)
        with self.subTest("the entry's leaving stands between the two rows and step S1's read"):
            self.assertEqual(lacking(section, ("both on the telemetry route", "leaves the reports first",
                                               "Step S1's precondition then has no entry to read")), [])
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/agent.rs", "Some(kept) => *kept = received,"),
                           ("host/agent.rs", "let older = newest.is_some_and(|at| status.incarnation < "
                            "self.newest[at].1);"),
                           ("host/agent.rs", "pub const STALE_US: u64 = 3 * STATUS_US;"),
                           ("host/agent.rs", "fn fresh_at(&self, now: u64) -> bool {\n        "
                            "now.saturating_sub(self.at) <= STALE_US"),
                           ("host/agent.rs", "(self.fresh(now).filter(|status| !Self::final_held(status)))"),
                           ("host/agent.rs", "fn own_entry(status: &Status) -> Option<VolumeEntry> {\n        let "
                            "entry = status.entry?;"),
                           ("host/agent.rs", "&& entry.phase != Some(Phase::Standby)\n                        "
                            "&& !entry.held_restart()"),
                           ("host/recover.rs", "/// The caller publishes the incarnation's `Starting` status before "
                            "this call (STARTING-ORDER in [`super`])."),
                           ("host/link.rs", "pub fn idle(shard: Shard, volume: VolumeId, (pid, incarnation): Run, "
                            "phase: Phase) -> Self {"),
                           ("host/link.rs", "            pending: 0,\n            entry: None,\n            ended: "
                            "None,\n        }\n    }\n\n    /// `parked` preserves"),
                           ("failover/report/status/build.rs", "let entry = records.entries.iter().find(|(host, _)| "
                            "*host == owner);")):
            with self.subTest("the code the sentences are written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_a_committed_store_hold_names_a_source_outside_the_report_for_a_denied_write_alone(self):
        # A hold of the section that ended `Exit::Held` has no entry, so no report names its class. The read of the
        # writer principal's denied calls shows a write of the restart that the store denied, which is class
        # `refused`, and step S1 admits the hold by that call. A denied read shows there too and is no evidence of
        # a refused write: the client reads every failed read `unavailable`. The store route's rows do not show the
        # restart's attempt either: its report rows read an entry of the shard, and its status rows read the
        # reconciler's own client and survey. So the section gives the denied write its source and sends every
        # other entryless hold to the telemetry guide.
        text = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        found = re.search(r"^## A restart held on a store error\n.*?(?=^### Step S1: )", text, re.M | re.S)
        assert found is not None
        section = " ".join(found.group().split())
        for mark in ("Step S1's precondition then has no entry to read, and no report names the hold's class",
                     "One cause has a source outside the report, the read of the writer principal's denied calls, "
                     "which is `TBD - BLOCKS EXECUTION`",
                     "It shows a write of the restart that the store denied, for a bump a denied write under the "
                     "shard record's key `shard#<shard>` (`text` in `storage/store/dynamo.rs`), and that write's "
                     "class is `refused` (`Refusal::Denied`; `classify`)",
                     "step S1 admits the hold by that call",
                     "A denied read shows in the same read and is no evidence of a refused write: the client reads "
                     "every failed read `unavailable`, denied or not (`read`)",
                     "A hold with no denied write of its restart has no source for its class",
                     "The store route's rows do not show it: its report rows read an entry of the shard, and its "
                     "status rows read the reconciler's own store reads (`store-unread`)",
                     "For such a hold the two telemetry rows are the only signal: follow "
                     "[RB-route-telemetry](RB-route-telemetry.md) from them, and take no class on a guess"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        for gone in ("the operator takes the class from outside the report",
                     "step S1 then goes on at `refused`",
                     "as a read that returned no value, leaves no denied call"):
            with self.subTest("the section holds no sentence the code does not bear", gone=gone):
                self.assertNotIn(gone, section)
        check = self.step("RB-blocker.md", "S1")
        for mark in ("**Precondition:** `entries.recovery.store` names a class other than `unknown`. A hold with no "
                     "entry meets it by a denied write of its restart in the read of the writer principal's denied "
                     "calls, which is `TBD - BLOCKS EXECUTION`: the class is then `refused`.",
                     "**Target proof:** the class and the shard; for a hold with no entry, the denied call's key, "
                     "which names the shard.",
                     "Escalate to `{escalation_store}` with the record, the class and, for a hold with no entry, "
                     "the denied call.",
                     "**Evidence:** the store class and its source, the entry or, for a hold with no entry, the "
                     "denied call with its key and time; the store route's rows.",
                     "`unavailable` (a read returned no value)",
                     "`refused` (a write did not commit): the label covers a condition that did not hold, a rejected "
                     "request and a denied principal"):
            with self.subTest("step S1 admits the denied write and keeps its classes", mark=mark):
                self.assertIn(mark, check)
        rows = json.loads((ROOT / ALARMS).read_text(encoding="utf-8"))["rows"]
        store = {row["id"]: (row["source"], row["signal"]) for row in rows if row["route"] == "store"}
        with self.subTest("the store route's report rows read an entry and its status rows the reconciler"):
            self.assertEqual(sorted(name for name, (source, _) in store.items() if source == "report"),
                             ["coverage-saturated", "hold-store", "mutation-backlog-full", "store-instance-change",
                              "store-regression", "store-unknown-rate"])
            self.assertEqual({source for source, _ in store.values()}, {"report", "status"})
            for name, (source, signal) in store.items():
                if source == "report":
                    self.assertTrue(signal.startswith("entries."), (name, signal))
            # Every status row of the catalog reads `zones.`, the rows the loop builds from host entries among them
            # (`shard-silent`, `shard-blocked`), so the four signals are compared whole: the blocker the survey
            # raises on its own failed read, and the reconciler's own client's alarm and outcomes.
            self.assertEqual({name: signal for name, (source, signal) in store.items() if source == "status"},
                             {"store-unread": "zones.blockers.store-unavailable",
                              "store-regression-reconciler": "zones.store.alarm",
                              "store-instance-change-reconciler": "zones.store.alarm",
                              "store-unknown-rate-reconciler": "zones.store.outcomes.unknown"})
        with self.subTest("the two telemetry rows name the telemetry guide"):
            self.assertEqual({row["runbook"] for row in rows if row["id"] in ("producer-missing", "shard-silent")},
                             {"RB-route-telemetry"})
        host = ROOT / "crates/kestrike/src"
        for path, code in (("storage/store/dynamo.rs", '"AccessDeniedException" => Outcome::NotCommitted('
                            "Refusal::Denied),"),
                           ("storage/store/dynamo.rs", "_ => Outcome::Unknown,"),
                           ("storage/store/dynamo.rs", "self.0.get(&text(key)).map_err(|_| Unavailable)"),
                           ("storage/store/dynamo.rs", "Err(Fault::Error(code)) => classify(&code),"),
                           ("storage/store/dynamo.rs", 'Key::Shard(shard) => format!("shard#{}", shard.get()),')):
            with self.subTest("the code the sentence is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_a_committed_hold_store_page_carries_the_store_holds_limit_wherever_a_held_exit_reaches_it(self):
        # `hold-store` reads a report entry's recovery part. A refused restart whose split ends `Exit::Held` ends the
        # process, and the host code hands over a final status for the unknown bump alone, so the page fires on such
        # a hold only as the store hold's section says. Three more sentences name the page for a hold that can end
        # `Exit::Held`: a failed restart bump (RB-store-degraded), a failed reread of the lineage arm and a coverage
        # refusal with a store error (RB-blocker). Each carries the limit and links the section, and none states
        # the page without it.
        def flat(name):
            return " ".join((ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8").split())
        limit = ("pages `hold-store` only where its entry reaches a report: a hold that ended `Exit::Held` leaves the "
                 "host's reports none")
        link = "([the store hold](%s#a-restart-held-on-a-store-error))"
        for name, mark in (("RB-store-degraded.md", "A bump whose reply is unknown pages `unknown-recovery-write`; "
                            "a bump the store refused " + limit + " " + link % "RB-blocker.md" + "."),
                           ("RB-blocker.md", "a failed reread of the arm " + limit + " " + link % "" + ". Each "
                            "refusal of the arm consumed one `E`"),
                           ("RB-blocker.md", "A coverage refusal that carries a store error " + limit + " " +
                            link % "" + ".")):
            with self.subTest("the sentence carries the limit", name=name, mark=mark[:48]):
                self.assertIn(mark, flat(name))
        for name, bare in (("RB-store-degraded.md", "holds (`hold-store` or `unknown-recovery-write`)"),
                           ("RB-blocker.md", "a failed reread of the arm pages `hold-store`. "),
                           ("RB-blocker.md", "carries a store error pages `hold-store`: ")):
            with self.subTest("no sentence states the page without the limit", name=name, bare=bare):
                self.assertNotIn(bare, flat(name))
        # Step 3 of RB-store-degraded reads a restart that holds again from its entry and from the owners' counters.
        # One that ended `Exit::Held` on a class other than `unknown` has neither, so the step's Deviation says
        # where it shows.
        again = self.step("RB-store-degraded.md", 3).partition("- **Deviation:**")[2].partition("- **Retry")[0]
        with self.subTest("step 3 of RB-store-degraded names a restart that holds again with no entry"):
            self.assertIn("A restart still holds on any other store class: open [RB-blocker]"
                          "(RB-blocker.md#a-restart-held-on-a-store-error), whose section excludes `unknown`. A "
                          "restart that holds again on such a class and ended `Exit::Held` leaves the host's "
                          "reports no entry, so neither that field nor this step's counters show it: its signals "
                          "are `producer-missing` and `shard-silent` for its volume, or a denied write of its "
                          "restart, as [the store hold](RB-blocker.md#a-restart-held-on-a-store-error) says.",
                          again)
        with self.subTest("the section the three link"):
            self.assertIn("\n## A restart held on a store error\n",
                          (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8"))
            self.assertIn("RB-store-degraded", package(LIVE["gamedays"], "GD-6")["runbooks"])
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/recover.rs", "(None, Some(recovery)) => Exit::Held { recovery },"),
                           ("host/recover.rs", "Coverage::Sequence => split(refused),\n        },\n        _ => "
                            "split(refused),"),
                           ("host/recover.rs", "FenceRefused::Fence(Withdraw::Store(_) | Withdraw::NoPage { .. } | "
                            "Withdraw::Unpaired)"),
                           ("failover/restart.rs", ".map_err(|error| Check::Lineage(Lineage::Reread(error)))?"),
                           ("host/exit.rs", "Self::Stopped | Self::Rerun(_) | Self::Held { .. } | Self::Deposed | "
                            "Self::Fault(_) => {\n                false"),
                           ("host/recover.rs", "entry.held_restart().then(|| Status {")):
            with self.subTest("the code the limit is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_a_committed_outcome_covers_every_end_its_steps_allow(self):
        def rows(name):
            text = (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8")
            found = []
            for row in ("Outcome", "Verification"):
                match = re.search(rf"^\| {row} \|.*$", text, re.M)
                assert match is not None, (name, row)
                found.append(match.group())
            return found
        outcome, verification = rows("RB-rollback.md")
        self.assertIn("step 1's comparison fails", outcome)
        self.assertIn("no rollback command was sent", verification)
        ran = ("list of the builds that ran against `{store_table}` shows a build that declares writes of volume "
               "format 4 while the earlier artifact")
        self.assertIn(ran, outcome)
        self.assertIn(ran, verification)
        # A create this build began can wait under an earlier artifact that names no shard: step 1 records the
        # row, and the code the sentence is written from refuses the named record and waits.
        waits = self.step("RB-rollback.md", 1).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("reads volume format 4 and names no shard passes this step",
                     "reads `Replacing` with `phase` `Issued`, record the row", "roll forward"):
            self.assertIn(mark, " ".join(waits.split()))
        failover = ROOT / "crates/kestrike/src/failover"
        for path, code in (("reconcile.rs", "if *held.value() != unnamed {\n                    "
                            "return Err(ReconcileError::Conflict);"),
                           ("zone_loop/actuate.rs", "| ReconcileError::Conflict => Verdict::Wait(Reason::Moved),")):
            with self.subTest("the code the wait is written from", path=path, code=code):
                self.assertIn(code, (failover / path).read_text(encoding="utf-8"))
        outcome, verification = rows("RB-host-replacement.md")
        self.assertIn("is eligible capacity of the zone", outcome)
        self.assertNotIn("its replacement takes roles", outcome)
        self.assertIn("where enrollment gave it a role", verification)
        zone = ("`live` under `verdicts` equals the number of hosts of this zone that `{directory_file}` lists short "
                "of `retired`")
        for mark in ("reads `active` in `{directory_file}`", "its instance reads running", zone,
                     "at or above `MIN_ERA`"):
            self.assertIn(mark, verification)
        self.assertNotIn("`conflict` and `unknown` at 0", verification)
        capacity = self.capacity()
        for mark in (zone, "a count of `conflict` and `unknown` at 0 does not show it",
                     "the loop's fresh window (`report_period_us` times `fresh_periods` of `{config}`"):
            self.assertIn(mark, capacity)
        outcome, verification = rows("RB-handoff.md")
        self.assertIn("restarted once on its own tenure", outcome)
        for mark in ("at a higher attempt counter", "restarted once on its own tenure"):
            self.assertIn(mark, verification)
        compare = self.step("RB-zone-return.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("Before the first batch", "In the repetition before a later batch"):
            self.assertIn(mark, compare)

    def test_a_committed_handoff_releases_a_moved_shard_on_its_targets_lineage_recovery_read_at_its_own_bump(self):
        # The gate tells a completed transfer from a takeover by the target after the owner restarted on its own
        # tenure by one reading alone: the target's completed lineage recovery at exactly `E + 2`. The step lists it
        # as a release condition that fails closed, and reads the kind by the restart sequence's lineage arm.
        text = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verification is not None
        for mark in ("one tick of the gate read the record at exactly `E + 2` with the target's entry at that "
                     "tenure reporting `entries.recovery.kind` `lineage` and `entries.recovery.outcome` `completed`",
                     "an action that missed the report of the exit or the reading at `E + 2` is released by an "
                     "approved `Abandon` alone, whose target proof reads `TBD - BLOCKS EXECUTION` while the former "
                     "owner's host is live ([RB-wave](RB-wave.md) step 7)"):
            with self.subTest("the verification row", mark=mark):
                self.assertIn(mark, verification.group())
        verify = self.step("RB-handoff.md", 4)
        action = verify.partition("- **Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("At `E + 2` a completed transfer's target reads `lineage`",
                     "(the lineage arm, steps 5 to 9 of `failover/restart.rs`)",
                     "`restart` at `E + 2` says the target's own pair already held the device at `E + 1`, which a "
                     "transfer's write does not leave it"):
            with self.subTest("the action", mark=mark):
                self.assertIn(mark, action)
        holds = verify.partition("- **Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("6. on that tick or an earlier one, the gate read the shard record at the admitted generation "
                     "and at exactly `E + 2`, naming the target owner, with a fresh report of the target that held "
                     "its entry for the shard and its active volume at that tenure with `entries.recovery.kind` "
                     "`lineage` and `entries.recovery.outcome` `completed` (`recovered` in "
                     "`failover/rollout/grade.rs`)",
                     "The gate keeps this reading and the one of condition 2 once a tick made them (`Latched` in "
                     "`failover/rollout/gate.rs`)",
                     "Condition 6 fails closed",
                     "a target's entry that reports no `entries.recovery.kind`, one that reads `restart` at "
                     "`E + 2`, and a record the gate first read above `E + 2`",
                     "each leave the action unreleased whatever else holds",
                     "So does a target whose lineage arm held after its bump, on a gate that read every tick",
                     "a bump of unknown outcome may commit after its attempt held (DEVICE-FAILURE-HOLD in "
                     "`failover/restart.rs`)",
                     "the target's first completed lineage recovery stands at `E + 3` or above and the record "
                     "passed `E + 2` with no reading of condition 6 to make",
                     "A Register, a preempt or a Report #2 of the arm that did not complete pages "
                     "`hold-recorded-holder` ([RB-hold-device](RB-hold-device.md#the-lineage-arm-refused))",
                     "A bump of unknown outcome pages `unknown-recovery-write` under check `bump` "
                     "([RB-unknown-write](RB-unknown-write.md))",
                     "A Report #2 that refused on what it shows fires no row and reads as the blocker "
                     "`RecordedHolderHold` ([RB-blocker](RB-blocker.md#a-recorded-holder-hold))",
                     "A failed reread of the arm is a store hold "
                     "([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)): the client reads every failed "
                     "read `unavailable`",
                     "A gate rebuilt from the controller's log holds neither kept reading for an action it "
                     "restores (`Gate::rebuild` in `failover/rollout/gate.rs`)",
                     "The action then ends by an approved `Abandon` ([RB-wave](RB-wave.md) step 7)",
                     "While the former owner's host is live, none of the proofs of RB-wave step 7 holds for this "
                     "action and the target proof of that `Abandon` reads `TBD - BLOCKS EXECUTION`: escalate to "
                     "`{escalation_owner}`"):
            with self.subTest("the expected invariant", mark=mark):
                self.assertIn(mark, holds)
        short = verify.partition("- **Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("reports `restart` or `lineage`, halts nothing",
                     "It is not released either: none of these entries gives condition 6's reading",):
            with self.subTest("the deviation", mark=mark):
                self.assertIn(mark, short)
        self.assertNotIn("is released as a completed transfer's target is", verify)
        watch = self.step("RB-handoff.md", 3).partition("- **Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("step 3's deviation"):
            self.assertIn("an owner that restarted on its own tenure holds `E + 1` itself, so the target completes "
                          "no lineage recovery at `E + 2`, and the action never reads verified (`recovered` in "
                          "`failover/rollout/grade.rs`)", watch)
        source = ROOT / "crates/kestrike/src/failover/rollout"
        grade = (source / "grade.rs").read_text(encoding="utf-8")
        read = grade.partition("fn recovered(")[2].partition("\n}\n")[0]
        for code in ("record.owner == target",
                     "&& (record.generation, Some(record.attempts)) == (generation, attempts.checked_add(2))",
                     "&& at_record(entry, record)",
                     "&& entry.recovery.kind == Some(RecoveryKind::Lineage)",
                     "&& entry.recovery.outcome == Some(RecoveryOutcome::Completed)"):
            with self.subTest("the reading condition 6 is written from", code=code):
                self.assertEqual(read.count(code), 1)
        # The grade reads the target's fresh report and its entry once a tick, and that reading serves the fact.
        for code in ("let (Some(record), Some(report)) = (fact.record, observation.report(serving)) else {",
                     "let Some(entry) = entry_of(report, record) else {",
                     "let lineage = recovered(action, record, entry);"):
            with self.subTest("the grade's reading that the fact takes", code=code):
                self.assertEqual(grade.count(code), 1)
        gate_rs = (source / "gate.rs").read_text(encoding="utf-8")
        for code in ("let handled = matches!(self, Self::Handled | Self::Both) || handled(action, observation);",
                     "let (grade, lineage) = graded(action, observation, bounds);",
                     "let recovered = matches!(self, Self::Recovered | Self::Both) || lineage;",
                     "(true, true) => Self::Both,",
                     "false => (admitted.latched).read(&admitted.action, observation, &self.bounds),",
                     "&& (restart || admitted.latched == Latched::Both)"):
            with self.subTest("the gate keeps both readings and releases on both", code=code):
                self.assertEqual(gate_rs.count(code), 1)
        with self.subTest("a restored row and an admitted one start with neither reading"):
            self.assertEqual(gate_rs.count("latched: Latched::Neither,"), 2)
        # A target whose lineage arm held after its bump completes one attempt higher, by the restart sequence's
        # own statement of what a hold consumed, and the runbook of that hold sends a handoff's target back here.
        restart_rs = (ROOT / "crates/kestrike/src/failover/restart.rs").read_text(encoding="utf-8")
        for code in ("A [`Check::Lineage`] refusal after the arm's bump consumed one `E`, and its rerun",
                     "a bump of unknown outcome issued before the hold may still commit (SERIAL-ISSUE)"):
            with self.subTest("the hold that leaves condition 6 no reading", code=code):
                self.assertEqual(restart_rs.count(code), 1)
        held = (ROOT / rd.RUNBOOKS / "RB-hold-device.md").read_text(encoding="utf-8")
        arm = held.partition("## The lineage arm refused")[2].partition("### Step L1")[0]
        with self.subTest("the hold's runbook names the handoff's step"):
            self.assertIn("[RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4, condition 6", arm)
        # An unknown bump holds under check `bump` and is no hold of the arm: its alarm leads to RB-unknown-write,
        # whose step 4 sends a handoff's target back as well.
        recovery_rs = (ROOT / "crates/kestrike/src/failover/report/recovery.rs").read_text(encoding="utf-8")
        device = recovery_rs.partition("fn lineage_device(")[2].partition("\n}\n")[0]
        check = recovery_rs.partition("fn restart_check(")[2].partition("\n}\n")[0]
        with self.subTest("an unknown bump is no hold of the lineage arm"):
            self.assertEqual(check.count("C::Bump(error) => (R::Bump, Some(error)),"), 1)
            self.assertNotIn("Bump", device)
        # The arm's other two holds behind its bump are no device hold either: a Report #2 refused on what it
        # shows and a failed reread. Each of their sections of RB-blocker sends a handoff's target back.
        restart_rs_run = restart_rs.partition("pub fn run")[2]
        for code in ("return Err(refuse(confirm(Check::RecordedHolder)));",
                     ".map_err(|refusal| refuse(confirm(Check::NotSole(refusal))))?;"):
            with self.subTest("a Report #2 that refuses on what it shows", code=code):
                self.assertEqual(restart_rs_run.count(code), 1)
        with self.subTest("the arm's two rereads"):
            self.assertEqual(restart_rs.count(".map_err(|error| Check::Lineage(Lineage::Reread(error)))?"), 2)
        with self.subTest("an observed refusal and a reread are no device hold of the arm"):
            self.assertEqual(device.count("Check::Lineage(Lineage::Register(_) | Lineage::Preempt(_) | "
                                          "Lineage::Full) => true,"), 1)
            self.assertEqual(device.count("Check::SecondReport(_) | Check::NotSole(NotSole::Unreadable)"), 1)
        # A read's reply is never unknown: the client reads every store read error unavailable, and the unknown
        # class comes from a write alone.
        client_rs = (ROOT / "crates/kestrike/src/storage/store/client.rs").read_text(encoding="utf-8")
        read_store = client_rs.partition("fn read_store(")[2].partition("\n    }\n")[0]
        with self.subTest("a failed read is unavailable and never unknown"):
            self.assertEqual(read_store.count("StoreError::Unavailable"), 1)
            self.assertNotIn("Unknown", read_store)
            self.assertEqual(client_rs.count("return Err(StoreError::Unknown);"), 1)
        self.assertNotIn("RB-unknown-write's where its store class", holds)
        # The abandon that ends such an action has four target proofs, and none is of a live former owner.
        abandon = self.step("RB-wave.md", 7).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        with self.subTest("RB-wave step 7 holds four proofs and escalates where none holds"):
            self.assertEqual([number for number in range(1, 7) if f" {number}. " in abandon], [1, 2, 3, 4])
            self.assertIn("1. The host's instance reads terminated, or stopped with hibernation ruled out", abandon)
            self.assertIn("Where no proof holds, do not abandon: escalate", abandon)
        blocker = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        back = "go to [RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4, condition 6"
        for title in ("## A restart held on a store error", "## A recorded-holder hold"):
            with self.subTest("the blocker's section names the handoff's step", title=title):
                self.assertIn(back, " ".join(blocker.partition(title)[2].partition("\n## ")[0].split()))
        with self.subTest("the unknown write's runbook names the handoff's step"):
            self.assertIn("after this procedure go to [RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) "
                          "step 4, condition 6", self.step("RB-unknown-write.md", 4))

    def test_a_committed_return_accepts_only_a_takeover_that_serves_and_a_cap_raise_names_a_masked_blocker(self):
        start = self.step("RB-zone-return.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("`entries.recovery.outcome` `completed`", "`entries.serving` `serving`",
                     "is no accepted takeover", "[RB-blocker](RB-blocker.md)"):
            self.assertIn(mark, start)
        verify = self.step("RB-zone-return.md", 4)
        holds = verify.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("every owner entry of the batch reads `entries.recovery.outcome` `completed`",
                     "`entries.serving` `serving`", "carries its load time `entries.times.loaded_us`"):
            self.assertIn(mark, holds)
        short = verify.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("An owner entry short of a completed recovery and `serving`", short)
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        rows = {}
        for row in ("Outcome", "Verification", "Required access"):
            match = re.search(rf"^\| {row} \|.*$", census, re.M)
            assert match is not None, row
            rows[row] = match.group()
        self.assertIn("another blocker that the full census had masked", rows["Verification"])
        self.assertIn("reads that blocker", rows["Outcome"])
        for mark in ("each command's decision", "the gate's unreleased actions", rd.TBD):
            self.assertIn(mark, rows["Required access"])
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("names `CensusFull` before it tries a candidate", "the raise is irreversible"):
            self.assertIn(mark, raised)

    def test_a_committed_impaired_volume_clears_only_on_a_status_ok_in_a_state_the_loop_reads_available(self):
        # The loop reads a volume available only for status `ok` in state `in-use` or `available`. Status `ok` in
        # any other state, `error` short of the loss run included, reads impaired and keeps the row
        # `VolumeImpaired`. Step V1's last Deviation rereads and ends at the owner's escalation, so it matches a
        # volume that reads `ok` in those two states alone, and every other one goes on to the provider case of
        # step V3.
        check = self.step("RB-hold-device.md", "V1")
        short = check.partition("- **Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("`describe-volume-status` reads `ok` and `describe-volumes` the state `in-use`",
                     "The row no longer reads `VolumeImpaired`, or the volume reads `ok` in state `in-use` or "
                     "`available`, another of these conditions stays short and no branch above matches: read again "
                     "on later ticks for at most `{recovery_wait}`, then escalate to `{escalation_owner}` with the "
                     "row, the EC2 replies and the owner entry, and stop.",
                     "A volume that reads `ok` in state `creating`, `deleting` or `deleted`, or in state `error` on "
                     "fewer than `loss_ticks` complete observations in a row, has not cleared",
                     "the loop reads a volume available only for status `ok` in state `in-use` or `available`, and "
                     "impaired for status `ok` in each of those other states (`volume_health` in "
                     "`failover/zone_loop/evidence.rs`)",
                     "Neither this branch nor the two above it, which read a volume that cleared, match such a "
                     "volume, and steps V2 and V3 run for it where no earlier branch matches."):
            with self.subTest("step V1's deviation", mark=mark):
                self.assertIn(mark, short)
        with self.subTest("no branch matches on the status alone"):
            self.assertNotIn("or the volume reads `ok`, another", short)
        # The two branches above the last read a cleared volume, by the state `in-use` the first of them names, and
        # a branch that reads the row's state or the record can still match a volume that reads impaired.
        with self.subTest("the two branches above the last read a volume that cleared"):
            order = [short.find(mark) for mark in ("`RetirementRequested`: the owner's entry holds a retirement "
                                                   "request",
                                                   "The impairment cleared, at this step or on a later pass",
                                                   "Every one of these but the last holds",
                                                   "The row no longer reads `VolumeImpaired`, or the volume")]
            self.assertEqual(order, sorted(order))
            self.assertNotIn(-1, order)
            self.assertNotIn("matches no branch of this Deviation", short)
        # The steps such a volume goes on to: step V2 follows step V1, and step V3 opens the provider's case.
        for number, mark in (("V2", "- **Precondition:** step V1. "),
                             ("V3", "- **Precondition:** step V1 shows the impairment. "),
                             ("V3", "- **Action:** open a case with `{escalation_provider}` naming the volume id")):
            with self.subTest("the steps an impaired volume goes on to", step=number, mark=mark):
                self.assertIn(mark, self.step("RB-hold-device.md", number))
        crates = ROOT / "crates"
        evidence = (crates / "kestrike/src/failover/zone_loop/evidence.rs").read_text(encoding="utf-8")
        health = evidence.partition("pub fn volume_health(")[2].partition("\n}\n")[0]
        for code in ("let ok = status_ok(condition.status)?;",
                     "ListedVolumeState::Error if errors >= loss_run(loss_ticks) => Health::Lost,",
                     "ListedVolumeState::Available | ListedVolumeState::InUse if ok => Health::Available,",
                     "| ListedVolumeState::Error\n",
                     "| ListedVolumeState::Creating\n",
                     "| ListedVolumeState::Deleting\n",
                     "| ListedVolumeState::Deleted => Health::Impaired,"):
            with self.subTest("the reading the deviation is written from", code=code):
                self.assertEqual(health.count(code), 1)
        with self.subTest("one arm alone reads a volume available"):
            self.assertEqual(health.count("Health::Available"), 1)
        with self.subTest("status ok is the one status that reads true"):
            self.assertEqual(evidence.partition("fn status_ok(")[2].partition("\n}\n")[0].count("Some(true)"), 1)
            self.assertEqual(evidence.count("VolumeStatus::Ok => Some(true),"), 1)
        # The names the EC2 replies print for the arm's states and for the status, as the listing parses them.
        listing = (crates / "kestrike-aws/src/ec2/volumes.rs").read_text(encoding="utf-8")
        for code in ('"available" => ListedVolumeState::Available,', '"in-use" => ListedVolumeState::InUse,',
                     '"creating" => ListedVolumeState::Creating,', '"deleting" => ListedVolumeState::Deleting,',
                     '"deleted" => ListedVolumeState::Deleted,', '"error" => ListedVolumeState::Error,',
                     '"ok" => VolumeStatus::Ok,'):
            with self.subTest("the names of the EC2 replies", code=code):
                self.assertEqual(listing.count(code), 1)
        # An impaired reading prints the row the step's precondition reads.
        plan = (crates / "kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        with self.subTest("an impaired volume's row"):
            self.assertEqual(plan.count("Some(Health::Impaired) => {\n                return done(ShardState::"
                                        "VolumeImpaired, Some(Blocker::VolumeImpaired));"), 1)

    def test_a_committed_device_hold_on_another_host_routes_an_owner_entry_that_reads_withdrawn_or_parked(self):
        # The row prints another host's `DeviceFailureHold` ahead of the owner's side. An owner whose tenure withdrew
        # on a recorded holder, on nobody holding or on an unverified registrant stays withdrawn and polling, and a
        # restart refused `unheld` or on a coverage page parks: neither entry reads phase held, the first raises
        # `RecordedHolderHold` behind the row's blocker and the others raise none. Step D1 sends each to the rows of
        # RB-blocker step 3 and ends at the other host's escalation only for an owner with no such entry.
        read = self.step("RB-hold-device.md", "D1")
        action = read.partition("- **Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("That Deviation's reads and its stop are that host's alone. Where the owner's entry also reads "
                     "`entries.phase` held, go on with the owner's entry by the routes below.",
                     "Where it reads `entries.phase` withdrawn or parked, the owner stays out of service on a cause "
                     "of its own that the row does not print, and the routes below, a held entry's, do not apply to "
                     "it",
                     "a withdrawal on a recorded holder raises `RecordedHolderHold` whatever the phase reads "
                     "(`recorded_holder` in `failover/zone_loop/plan.rs`), which the other host's blocker prints "
                     "ahead of, and an `unheld` or `unverified` withdrawal and a parked restart's entry raise none",
                     "The reads above are the holding host's and give none of that entry's fields. Read the owner's "
                     "entry as [RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields) does, then "
                     "route it by [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check), whose "
                     "rows match on each of step 2's fields and take the first that matches:",
                     "a withdrawal label alone names no row, since the rows of an `unheld`, `conflict` or "
                     "`preempt-aborted` withdrawal match only beside `entries.flip` false, and a check alone names "
                     "none either, since its rows match `entries.recovery.next`, `.store` or `.kind` beside it.",
                     "An entry that reads `entries.flip` true requests the volume's retirement, which the planner "
                     "reads ahead of every hold (`requests_retirement`, the first return of `assess` in "
                     "`failover/zone_loop/plan.rs`): a row the planner assesses with that entry reads state "
                     "`RetirementRequested` and not this blocker, and the Deviation of "
                     "[RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard) routes that state.",
                     "Step D2 does not run for that entry."):
            with self.subTest("step D1's action", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("the route reads the owner's fields ahead of the rows that match on them"):
            self.assertNotIn("Route that entry by [RB-blocker step 3]", action)
            self.assertNotIn("whose rows match its `entries.withdrawal` label or its `entries.recovery.check`", action)
        with self.subTest("the action goes on for more than a held entry"):
            self.assertNotIn("that host's alone: where the owner's entry also reads `entries.phase` held, go on",
                             action)
        short = read.partition("- **Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("an owner's entry that holds, at a device step or on another cause such as a recorded holder, "
                     "keeps the Action's route for it, whether it reads `entries.phase` held, withdrawn or parked.",
                     "That stop ends the procedure where the owner has no entry that reads `entries.phase` held, "
                     "withdrawn or parked; an owner's entry that reads one of them goes on by the Action's route "
                     "for it, beside these reads and past this escalation."):
            with self.subTest("step D1's deviation", mark=mark):
                self.assertIn(mark, short)
        with self.subTest("the stop ends the procedure for no owner that reads withdrawn or parked"):
            self.assertNotIn("the owner has no entry that reads `entries.phase` held;", short)
        # The rows the route opens, and the steps behind them that name these entries.
        blocker = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        for anchor in ("step-1-find-the-blocked-shard", "step-2-read-the-owners-recovery-fields",
                       "step-3-open-the-section-of-the-check"):
            with self.subTest("the steps of RB-blocker the route opens", anchor=anchor):
                self.assertIn(anchor, rd.anchors(blocker))
        # Step 2 reads the fields step 3's rows match on, and step 1 routes the state a flip request gives the row.
        for number, mark in ((1, "state `RetirementRequested`: read the owner entry as step 2 does."),
                             (2, "**Target proof:** the owner host and active volume the shard record names"),
                             (2, "`entries.flip`, `entries.metadata` and `entries.load_refusal` ([reading a host "
                              "report](README.md#reading-a-host-report)); step 3's rows match on each of them."),
                             (3, "**Precondition:** step 2's fields."),
                             (3, "Read the rows in order and take the first that matches:")):
            with self.subTest("the reads ahead of the rows", step=number, mark=mark):
                self.assertIn(mark, self.step("RB-blocker.md", number))
        table = self.step("RB-blocker.md", 3)
        for mark in ("| none, with `entries.withdrawal` `unheld` and `entries.flip` false | | "
                     "[Nobody holds](#a-restart-that-finds-nobody-holding) |",
                     "| none, with `entries.withdrawal` `conflict` or `preempt-aborted` and `entries.flip` false | | "
                     "[Withdrawn with no flip request](#a-tenure-withdrawn-with-no-flip-request-and-no-hold)",
                     "| any, with `entries.recovery.store` set and not `unknown` | `hold` | "
                     "[Store error](#a-restart-held-on-a-store-error) |",
                     "| `recorded-holder`, kind `restart` | `hold` | [Recorded holder](#a-recorded-holder-hold) |",
                     "| any | `flip` | [RB-retirement](RB-retirement.md) |",
                     "| none, with `entries.withdrawal` `recorded-holder` | | "
                     "[Recorded holder](#a-recorded-holder-hold) |",
                     "| none, with `entries.withdrawal` `unverified` | | "
                     "[Unverified registrant](#a-tenure-withdrawn-on-an-unverified-registrant) |",
                     "| `unheld` | `hold` | [Nobody holds](#a-restart-that-finds-nobody-holding) |",
                     "| `coverage` | `hold` | [Coverage fencing](#a-coverage-fencing-refusal) |",
                     "- **Deviation:** a check not in the table: escalate to `{escalation_owner}` with the report "
                     "entry."):
            with self.subTest("RB-blocker step 3", mark=mark):
                self.assertIn(mark, table)
        for number, mark in (("R1", "the owner entry reads `entries.withdrawal` `recorded-holder` with "
                              "`entries.flip` false and no recovery check (a tenure that withdrew while serving)"),
                             ("U1", "**Precondition:** `entries.recovery.check` reads `unheld` (a parked restart), "
                              "or the owner entry reads `entries.withdrawal` `unheld` with `entries.flip` false"),
                             ("L1", "**Precondition:** the owner's entry reads `entries.withdrawal` `unverified` "
                              "with `entries.flip` false."),
                             ("H1", "**Precondition:** the owner entry reads `entries.phase` held or "
                              "`entries.ended` `held`.")):
            with self.subTest("the step a row opens, and the held owner's step", step=number):
                self.assertIn(mark, self.step("RB-blocker.md", number))
        host = ROOT / "crates/kestrike/src"
        plan = (host / "failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        holder = plan.partition("fn recorded_holder(")[2].partition("\n}\n")[0]
        with self.subTest("a recorded holder's withdrawal is read ahead of the phase"):
            self.assertEqual(holder.count("withdrawn(entry.withdrawal) == Withdrawn::RecordedHolder\n"
                                          "        || (entry.phase == Some(OwnerPhase::Held)"), 1)
            self.assertEqual(holder.count("entry.phase"), 1)
        # A flip request on the owner's entry is the planner's first return, ahead of every hold it reads.
        request = plan.partition("fn requests_retirement(")[2].partition("\n}\n")[0]
        with self.subTest("a flip request on the owner's entry requests the retirement"):
            self.assertEqual(request.count("entry.flip || (stands && entry.metadata == "
                                           "Some(Metadata::ForeignFormat))"), 1)
        assess = plan.partition("    fn assess(")[2].partition("\n    }\n")[0]
        first, found, _ = assess.partition("if owner.is_some_and(requests_retirement) {\n"
                                           "            return done(\n"
                                           "                ShardState::RetirementRequested,\n"
                                           "                Some(Blocker::RetirementRequested),\n"
                                           "            );")
        with self.subTest("the request is the first return of the planner's assessment"):
            self.assertTrue(found)
            self.assertEqual(first.count("return"), 0)
            self.assertEqual(first.count("let owner = Self::owner_entry(records);"), 1)
            self.assertEqual(assess.count("let host_side = self.host_side(records, owner);"), 1)
            self.assertEqual(assess.count("requests_retirement"), 1)
        device = plan.partition("fn device_hold(")[2].partition("\n}\n")[0]
        for code in ("let unheld = withdrawn(entry.withdrawal) == Withdrawn::Records\n"
                     "        || entry.recovery.check == Some(RecoveryCheck::Unheld);",
                     "entry.phase == Some(OwnerPhase::Held)\n        && !recorded_holder(entry)\n        && !unheld"):
            with self.subTest("a device hold reads phase held", code=code):
                self.assertEqual(device.count(code), 1)
        for code in ("Some(W::RecordedHolder) => Withdrawn::RecordedHolder,",
                     "Some(W::Unheld | W::Unverified) => Withdrawn::Records,",
                     "if recorded_holder(entry) {\n        Some(Blocker::RecordedHolderHold)",
                     "blocker: blocker.or(host_side),"):
            with self.subTest("the owner's side, behind another host's blocker", code=code):
                self.assertEqual(plan.count(code), 1)
        # The two phases, as the host code gives them: a withdrawn tenure that stays polling and a parked restart.
        serve = (host / "host/serve.rs").read_text(encoding="utf-8")
        stays = serve.partition("\nfn withdrawn<")[2].partition("\n}\n")[0]
        exits = (host / "host/recover.rs").read_text(encoding="utf-8").partition("fn restart_exit(")[2]
        exits = exits.partition("\n}\n")[0]
        for name, text, code in (
                ("host/duties_status.rs", None, "State::Withdrawn => Phase::Withdrawn,"),
                ("host/serve.rs", stays, "Some(Cause::Unheld | Cause::RecordedHolder) if open => None,"),
                ("host/serve.rs", stays, "Some(Cause::Unverified) if open && !owner.lapse_verified() => None,"),
                ("host/recover.rs", exits, "let parked = |check: &Check| Exit::Refused(Refusal::Restart("
                 "check.clone()));"),
                ("host/recover.rs", exits, "check @ Check::Unheld => parked(check),"),
                ("host/recover.rs", exits, "Coverage::Parks => parked(check),"),
                ("host/exit.rs", None, "Self::Retire(_) | Self::Refused(_) | Self::Retired => true,"),
                ("host/link.rs", None, "..Self::idle(self.shard, self.volume, self.run(), Phase::Parked)")):
            with self.subTest("the phases the route reads", source=name, code=code):
                text = (host / name).read_text(encoding="utf-8") if text is None else text
                self.assertEqual(text.count(code), 1)
        # Neither phase turns the host's health bit false, so no takeover of step D2 ends such an owner's wait.
        agent = (host / "host/agent.rs").read_text(encoding="utf-8")
        bit = agent.partition("pub fn healthy(")[2].partition("\n    }\n")[0]
        for code in ("let held = status.phase == Phase::Held\n"
                     "                || (status.ended == Some(Ended::Held) && status.phase != Phase::Serving);",
                     "&& !matches!(status.phase, Phase::Parked | Phase::Closing);"):
            with self.subTest("the health bit reads a held process and a silent one", code=code):
                self.assertEqual(bit.count(code), 1)
