#!/usr/bin/env python3
"""Check that quint/check.py refuses runs short of a case's declared outcome and cases it cannot dispatch.

The simulation tests feed the outcome parser a log in the form Quint prints and
check that it accepts the declared outcome and refuses a run that explored fewer
traces or shorter ones than the case requests. The violation tests check that a
violation whose trace holds another number of states than the case declares is
refused, that a recipe mutant that declares no length must violate at its
recipe's last action while an unmutated recipe case may violate earlier, that a
trace with a state header in non-ASCII digits or another malformed label is
refused, that each early
length a recipe mutant declares names a state inside its recipe, that every
standbys recipe case and initial-state reach case declares its trace length,
and that a non-ASCII duplicate state header is refused. A case that
declares both an invariant and a temporal property, a TLC case without one
property named by an identifier and a session case with a recipe refuse, and
a family command that drops a case's recipe is refused. The standbys run tests check that a run's turn
check enters its case and a turn outside the recipe refuses, and that a run's reached case refuses a trace one
state short of the whole recipe. The standbys instance tests check that a search, run or recipe case's instance
holds what its case names and what that reaches, that the typecheck keeps the whole model, and that a repeated item, a
module-level line that opens no item or a trailing doc comment refuses by case. The dispatch tests check that every dispatcher refuses an undeclared
family, and that a mutation target that is absent, repeated or removed by an
earlier replacement refuses. The projection tests check that a join case's
exhaustive check short of its bound is refused, that a join violation inside
its prefix, past `BOUND + 1` states or with state labels other than 1 to N in
order is refused, and that every declared projection's command steps under its
scheduler, whose generated action pins each prefix action to its turn and
starts the scheduler at the prefix's end; a family command that drops the step
is refused. A projection declaration whose bound leaves no step after its
prefix, whose mutant names an undeclared witness or whose two mutants share a
property and a mutation list refuses, and so does a case that sets a depth on
a violation or a trace length on a passing check. No join mutant carries the
mutation list of a registered mutant of any family, every reduction and
mutation target occurs once in its file, and the floor rule of the
prefix-saturation projection is the prefix model's shrink condition. The
binder's release-scope mutant keeps the devices a release's raw record decodes
to and hands the release both devices, so its violation is a restore write
outside the record. Each binder invariant that a passing case defines in its
instance module has a mutant case that must violate it. The replayed-run test checks that each
run of the checkers its table lists (escrow, gate, marklog, grace, lookup, reclaim, register, burst, settle
and watchdog) is the recipe its committed replay trace records, and for escrow the trace's volume. It passes
over settle-run-rowless-settle by name, which no trace records, and fails where a trace of that name stands.

The standbys slicer tests check that a definition keeps its dependencies, that
a name defined twice, a mutation that changes no item of its case's instance, a
mutation that a later mutation needs and a line outside every item's body,
a line after an item's closing brace and a closing brace of an item that holds
no open brace included, refuse, that a line that closes a brace its item does not hold open and an item that
ends with a brace open refuse, a brace inside a string or a comment counting as none, that a string or a block
comment that has no end or that continues onto a nonblank line not indented past two spaces refuses, that a case that
names its step enters the model by that step and not the free scheduler, and that the tenure typecheck reads the
whole model.

The tenure slicer tests check that a definition keeps its dependencies when a
type shares its name, that a name two types or two items of the value namespace
define refuses, and that a line outside every item's body refuses, a
line after an item's closing brace and a closing brace of an item that holds
no open brace included, and that a line that closes a brace its item does not hold open and an item that ends
with a brace open refuse, a brace inside a string or a comment counting as none, and that a string or a block
comment that has no end or that continues onto a nonblank line not indented past two spaces refuses.
"""

import collections
import dataclasses
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("quint_check", ROOT / "quint/check.py")
assert spec is not None and spec.loader is not None
check = importlib.util.module_from_spec(spec)
# `dataclass` resolves the module's annotations through `sys.modules`.
sys.modules[spec.name] = check
spec.loader.exec_module(check)
CASES = {case.name: case for case in check.cases()}


def simulation(traces=int(check.SAMPLES), shortest=int(check.STEPS) + 1, longest=int(check.STEPS) + 1):
    """A simulation log with `traces` traces whose state counts run from `shortest` to `longest`."""
    witnessed = "".join(f"{name} was witnessed in {traces} trace(s) out of {traces} explored (100.00%)\n"
                        for name in check.WITNESSES)
    return (f"[ok] No violation found (10ms at 28 traces/second).\n"
            f"Trace length statistics: max={longest}, min={shortest}, average={(longest + shortest) / 2:.2f}\n"
            f"Witnesses:\n{witnessed}")


class Simulation(unittest.TestCase):
    def test_the_declared_traces_at_full_length_pass(self):
        facts = check.judge(CASES["simulation"], simulation(), 0)
        self.assertEqual(facts["traces"], int(check.SAMPLES))
        self.assertEqual(facts["lengths"]["min"], int(check.STEPS) + 1)

    def test_fewer_traces_than_declared_are_refused(self):
        with self.assertRaisesRegex(RuntimeError, "traces"):
            check.judge(CASES["simulation"], simulation(traces=3), 0)

    def test_a_trace_that_ends_early_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, "steps"):
            check.judge(CASES["simulation"], simulation(shortest=12), 0)

    def test_traces_without_a_step_are_refused(self):
        with self.assertRaisesRegex(RuntimeError, "steps"):
            check.judge(CASES["simulation"], simulation(shortest=0, longest=0), 0)


def labelled(labels):
    """A TLC log of an invariant violation whose trace states carry `labels` in order."""
    return ("10 states generated, 7 distinct states found, 0 states left on queue\n"
            "Error: Invariant q_inv is violated.\n[violation] Found an issue\n"
            + "".join(f"State {label}: fixture\n" for label in labels))


def violation(states):
    """A TLC log of an invariant violation whose trace holds `states` states."""
    return labelled(range(1, states + 1))


class Violation(unittest.TestCase):
    def test_a_violation_at_another_step_than_declared_is_refused(self):
        case = CASES["preserve-mutant-partition-overlap"]
        self.assertEqual(check.judge(case, violation(case.trace), 1)["trace"], case.trace)
        for states in (case.trace - 1, case.trace + 1):
            with self.subTest(states=states), self.assertRaisesRegex(
                    RuntimeError, rf"^{re.escape(case.name)}: the violation's trace holds {states} states, not states 1 "
                                  rf"to {case.trace} in order$"):
                check.judge(case, violation(states), 1)

    def test_a_recipe_mutant_short_of_its_recipes_last_action_is_refused_until_it_declares_that_length(self):
        case = CASES["capture-mutant-LoadGuardNeverFires"]
        self.assertGreaterEqual(len(case.recipe), 2)
        self.assertEqual((case.trace, bool(case.mutations)), (None, True))
        last = len(case.recipe) + 1
        self.assertEqual(check.judge(case, violation(last), 1)["trace"], last)
        for states in (last - 1, last + 1):
            with self.subTest(states=states), self.assertRaisesRegex(
                    RuntimeError, rf"^{re.escape(case.name)}: the violation's trace holds {states} states, not states 1 "
                                  rf"to {last} in order, which end at its recipe's last action$"):
                check.judge(case, violation(states), 1)
        declared = dataclasses.replace(case, trace=last - 1)
        self.assertEqual(check.judge(declared, violation(last - 1), 1)["trace"], last - 1)

    def test_a_recipe_mutant_trace_with_an_extra_malformed_state_header_is_refused(self):
        case = CASES["capture-mutant-LoadGuardNeverFires"]
        last = len(case.recipe) + 1
        self.assertEqual(check.judge(case, violation(last), 1)["trace"], last)
        for header in ("State \u0662: fixture\n", f"State +{last + 1}: fixture\n"):
            with self.subTest(header=header), self.assertRaisesRegex(
                    RuntimeError, rf"^{re.escape(case.name)}: .*not states 1 to N in order$"):
                check.judge(case, violation(last) + header, 1)

    def test_a_recipe_case_without_a_mutation_may_violate_before_its_recipes_last_action(self):
        case = CASES["capture-overflow-reachable"]
        self.assertEqual((case.trace, case.mutations), (None, []))
        self.assertEqual(check.judge(case, violation(len(case.recipe)), 1)["trace"], len(case.recipe))

    def test_each_recipe_mutant_that_declares_an_earlier_trace_declares_a_state_inside_its_recipe(self):
        early = {case.name: case.trace for case in CASES.values()
                 if case.mutations and case.recipe and case.trace is not None and case.trace != len(case.recipe) + 1}
        self.assertTrue(all(2 <= trace <= len(CASES[name].recipe) for name, trace in early.items()), early)
        self.assertLessEqual({"prefix-mutant-shrink-frees-slot", "capture-mutant-CaptureConsistent",
                              "capture-mutant-UnitsExclusive", "capture-mutant-LedgerConserved",
                              "capture-mutant-CaptureConsistent-cursor", "watchdog-mutant-DeadlineFromOwnArm",
                              "watermark-run-restart-keeps-the-mark-from-empty-mark", "parked-mutant-OnlyOwedVisited"},
                             set(early))

    def test_a_trace_whose_states_are_not_numbered_one_to_n_in_order_is_refused(self):
        case = CASES["preserve-mutant-partition-overlap"]
        head = violation(0)
        for labels in ((1, 2, 4, 5), (2, 1, 3, 4), (1, 1, 2, 3, 4), (1, 2, 3, "04")):
            log = head + "".join(f"State {label}: fixture\n" for label in labels)
            with self.subTest(labels=labels), self.assertRaisesRegex(
                    RuntimeError, rf"^{re.escape(case.name)}: the violation's trace holds \d+ states labelled .*, "
                                  rf"not states 1 to N in order$"):
                check.judge(case, log, 1)

    def test_a_standbys_violation_outside_its_declared_length_is_refused(self):
        for name, (_, recipe, _, *_) in check.standbys_checks.MUTANTS.items():
            with self.subTest(name=name):
                self.assertEqual(CASES[f"standbys-mutant-{name}"].trace, len(recipe) + 1)
        for witness in check.standbys_checks.WITNESSES:
            with self.subTest(witness=witness):
                self.assertEqual(CASES[f"standbys-reach-{witness}"].after, 1)
        mutant, reach = CASES["standbys-mutant-admit-ignores-cap"], CASES["standbys-reach-witnessCensusCreated"]
        limit = int(check.standbys_checks.CONSTANTS["BOUND"]) + 1
        self.assertEqual(check.judge(reach, violation(limit), 1)["trace"], limit)
        for case, states in ((mutant, mutant.trace - 1), (mutant, mutant.trace + 1), (reach, limit + 1)):
            with self.subTest(case=case.name, states=states), self.assertRaisesRegex(RuntimeError, "trace holds"):
                check.judge(case, violation(states), 1)
        for name, (recipe, *_) in check.standbys_checks.RECIPES.items():
            with self.subTest(name=name):
                self.assertEqual(CASES[f"standbys-recipe-{name}"].trace, len(recipe) + 1)

    def test_a_non_ascii_duplicate_state_header_is_refused(self):
        for case, states in ((CASES["standbys-mutant-admit-ignores-cap"], 9),
                             (CASES["standbys-reach-witnessCensusCreated"], 8)):
            log = violation(states) + "State \u0663: fixture\n"
            with self.subTest(case=case.name), self.assertRaisesRegex(RuntimeError, "trace holds"):
                check.judge(case, log, 1)


class PreserveRuns(unittest.TestCase):
    def test_a_run_check_outside_its_recipe_refuses(self):
        runs = check.preserve_checks.RUNS
        recipe = ["fill(0)", "capture"]
        try:
            for at in (1, len(recipe)):
                runs["stray"] = (recipe, "true", {at: "true"})
                self.assertIn("preserve-run-stray", [case.name for case in check.preserve_checks.cases(check.Case)])
            for at in (0, -1, len(recipe) + 1):
                runs["stray"] = (recipe, "true", {at: "true"})
                with self.subTest(at=at), self.assertRaisesRegex(ValueError, "outside its recipe"):
                    list(check.preserve_checks.cases(check.Case))
        finally:
            runs.pop("stray", None)


class MintRuns(unittest.TestCase):
    def test_a_reached_run_trace_holds_the_whole_recipe_and_a_witness_trace_stays_inside_the_bound(self):
        for name, (recipe, *_) in check.mint_checks.RUNS.items():
            case = CASES[f"{name}-reached"]
            with self.subTest(run=name):
                self.assertEqual(check.judge(case, violation(len(recipe) + 1), 1)["trace"], len(recipe) + 1)
                with self.assertRaisesRegex(RuntimeError, "trace holds"):
                    check.judge(case, violation(len(recipe)), 1)
        limit = int(check.mint_checks.CONSTANTS["BOUND"]) + 1
        for witness in check.mint_checks.WITNESSES:
            case = CASES[f"mint-reach-{witness}"]
            with self.subTest(witness=witness):
                self.assertEqual(check.judge(case, violation(limit), 1)["trace"], limit)
                with self.assertRaisesRegex(RuntimeError, "trace holds"):
                    check.judge(case, violation(limit + 1), 1)

    def test_a_mutant_row_outside_its_form_refuses_by_name(self):
        rows, bound = check.mint_checks.MUTANTS, int(check.mint_checks.CONSTANTS["BOUND"])
        free, directed = rows["mint-mutant-write-skips-a-version"], rows["mint-mutant-write-moves-the-binding"]
        self.assertTrue("after" in free and "recipe" in directed)
        stray = [{**directed, "recipe": []}, {**directed, "recipe": "write"}, {**directed, "recipe": ["write", 1]},
                 {**directed, "start": 2}, {**directed, "start": True}, {**directed, "after": 1},
                 {**free, "after": None}, {**free, "after": True}, {**free, "after": 0}, {**free, "after": bound + 1},
                 {**free, "settings": {"STARTS": "Set(1)"}}, {**free, "start": 1}]
        for row in stray:
            try:
                rows["mint-mutant-stray"] = row
                with self.subTest(row=row), self.assertRaisesRegex(ValueError, "^mint-mutant-stray: "):
                    list(check.mint_checks.cases(check.Case))
            finally:
                rows.pop("mint-mutant-stray", None)


class StandbysRuns(unittest.TestCase):
    def test_a_run_check_lands_in_its_case_and_a_check_outside_its_recipe_refuses(self):
        runs = check.standbys_checks.RUNS
        recipe = ['begin(0, "reserve", 1, 2)', "request(0)"]
        try:
            for at in (1, len(recipe)):
                runs["stray"] = (recipe, "true", {at: 'st.ev.res == "full"'})
                cases = {case.name: case for case in check.standbys_checks.cases(check.Case)}
                self.assertIn(f'(turn == {at} implies (st.ev.res == "full"))', cases["standbys-run-stray"].extra)
            for at in (0, -1, len(recipe) + 1):
                runs["stray"] = (recipe, "true", {at: "true"})
                with self.subTest(at=at), self.assertRaisesRegex(ValueError, "outside its recipe"):
                    list(check.standbys_checks.cases(check.Case))
        finally:
            runs.pop("stray", None)

    def test_a_row_with_a_second_instance_refuses(self):
        recipe = ['begin(0, "reserve", 1, 2)', "request(0)"]
        for table, row in ((check.standbys_checks.RUNS, (recipe, "true", {}, {}, {})),
                           (check.standbys_checks.MUTANTS, ("safety", recipe, [], {}, {}))):
            try:
                table["stray"] = row
                with self.assertRaisesRegex(ValueError, "more than one instance"):
                    list(check.standbys_checks.cases(check.Case))
            finally:
                table.pop("stray", None)

    def test_a_reached_run_trace_holds_the_whole_recipe(self):
        for name, (recipe, _, _, *_) in check.standbys_checks.RUNS.items():
            case = CASES[f"standbys-run-{name}-reached"]
            with self.subTest(run=name):
                self.assertEqual(check.judge(case, violation(len(recipe) + 1), 1)["trace"], len(recipe) + 1)
                with self.assertRaisesRegex(RuntimeError, "trace holds"):
                    check.judge(case, violation(len(recipe)), 1)

    def test_a_standbys_instance_holds_what_its_case_names_and_what_that_reaches(self):
        text = (ROOT / "quint/standbys.qnt").read_text()
        prune = check.standbys_checks.prune
        kept = prune(text, {"safety"}, "stray")
        self.assertIn("\n  val safety = ", kept)
        for dropped in ("  action init = ", "  action step = ", "  action takeover(", "  val witnessCensusCreated = "):
            with self.subTest(dropped=dropped):
                self.assertIn(dropped, text)
                self.assertNotIn(dropped, kept)
        for stays in ("  pure val EMAX = 3", "  var st: State", "  type State = ", "  const BOUND: int"):
            with self.subTest(stays=stays):
                self.assertIn(stays, kept)
        reached = prune(text, {"step"}, "stray")
        for name in ("step", "tenureStep", "takeover", "bump", "flip", "endStep"):
            with self.subTest(reached=name):
                self.assertRegex(reached, rf"\n  action {name}\b")
        head, found, tail = check.standbys_checks.items(text, "stray")
        self.assertEqual("\n".join(head + [line for _, _, block in found for line in block] + tail), text)
        every = {name for kind, name, _ in found if kind in check.standbys_checks.PRUNABLE}
        self.assertEqual(prune(text, every, "stray"), text)

    def test_a_standbys_case_enters_by_its_instance_text_recipe_invariant_and_step(self):
        entries = check.standbys_checks.entries
        recipe = check.Case("stray", command="tlc", invariant="runSafety", family="standbys",
                            recipe=["takeover(1)"], extra="  val runSafety = safety and turn < 3\n")
        self.assertLessEqual({"takeover", "safety", "turn", "runSafety", "init"}, entries(recipe))
        self.assertNotIn("step", entries(recipe))
        search = check.Case("stray", command="tlc", invariant="safety", family="standbys")
        self.assertLessEqual({"safety", "init", "step"}, entries(search))
        rooted = CASES["standbys-designated-safety"]
        self.assertEqual(rooted.step, "component")
        self.assertLessEqual({"component", "safety", "init", "step"}, entries(rooted))
        texts = check.inputs(CASES["standbys-run-capRefusesSecond"], ROOT / "quint")
        self.assertNotIn("  action step = ", texts["standbys.qnt"])
        typecheck = check.inputs(CASES["standbys-typecheck"], ROOT / "quint")
        self.assertEqual(typecheck["standbys.qnt"], (ROOT / "quint/standbys.qnt").read_text())

    def test_a_standbys_model_with_a_repeated_item_or_an_unknown_module_level_line_refuses_by_case(self):
        text = (ROOT / "quint/standbys.qnt").read_text()
        close = text.rindex("\n}")
        repeated = text[:close] + "\n  val safety = true" + text[close:]
        stray = text[:close] + "\n  nondet h = HOSTS.oneOf()" + text[close:]
        dangling = text[:close] + "\n  /// A comment that no item follows." + text[close:]
        for name, model, message in (("repeated", repeated, r"defines \['safety'\] more than once"),
                                     ("stray", stray, "module-level line that opens no item"),
                                     ("dangling", dangling, "doc comment that no item follows")):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, f"stray: .*{message}"):
                check.standbys_checks.prune(model, {"step"}, "stray")


class LossCases(unittest.TestCase):
    """The loss family declares a mutant for each statement of each invariant `safety` conjoins, witnesses that reach
    the states each statement constrains, a reach case for each witness the model defines, and rooted cases that pin
    each prefix action to its turn before the free steps."""

    @classmethod
    def setUpClass(cls):
        cls.MODEL = (ROOT / "quint/loss.qnt").read_text()

    def test_safety_conjoins_the_invariants_and_each_invariant_its_statements(self):
        loss = check.loss_checks
        found = re.search(r"(?ms)^  val safety = (.*?)\n\n", self.MODEL)
        self.assertIsNotNone(found)
        conjunction = " ".join(found[1].split()) if found else ""
        self.assertEqual(conjunction, " and ".join(loss.INVARIANTS))
        for invariant, clauses in loss.CLAUSES.items():
            with self.subTest(invariant=invariant):
                if clauses:
                    self.assertIn(f"\n  val {invariant} = {' and '.join(clauses)}\n", self.MODEL)
                for clause in clauses:
                    self.assertEqual(len(re.findall(rf"(?m)^  val {clause} =", self.MODEL)), 1)
        self.assertEqual(len(set(loss.STATEMENTS)), len(loss.STATEMENTS))

    def test_every_statement_has_a_mutant_that_must_violate_it_and_a_witness_the_runner_reaches(self):
        loss = check.loss_checks
        named = [statement for statement, _, _ in loss.MUTANTS.values()]
        named += [statement for statement, _, _ in loss.RUN_MUTANTS.values()]
        self.assertEqual(set(named), set(loss.STATEMENTS))
        self.assertEqual(set(loss.MUTANTS) & set(loss.RUN_MUTANTS), set())
        self.assertEqual(list(loss.REACHED_BY), list(loss.STATEMENTS))
        for statement in loss.STATEMENTS:
            with self.subTest(statement=statement):
                self.assertTrue(any(case.family == "loss" and case.expected == "violation" and case.mutations
                                    and case.invariant == statement for case in CASES.values()))
                self.assertTrue(loss.REACHED_BY[statement])
                for witness in loss.REACHED_BY[statement]:
                    self.assertIn(f"loss-reach-{witness}", CASES)

    def test_the_model_defines_exactly_the_declared_witnesses(self):
        defined = re.findall(r"(?m)^  val (witness\w+) =", self.MODEL)
        self.assertEqual(sorted(defined), sorted(check.loss_checks.WITNESSES))

    def test_every_mutation_target_occurs_once_in_the_model(self):
        loss = check.loss_checks
        declared = {name: row[2] for name, row in {**loss.MUTANTS, **loss.RUN_MUTANTS}.items()}
        declared |= {f"guard {name}": row[2] for name, row in {**loss.GUARDS, **loss.GUARD_RUNS}.items()}
        declared |= {f"block {name}": row[2] for name, row in loss.BLOCKS.items()}
        self.assertEqual(len(declared), len(loss.MUTANTS) + len(loss.RUN_MUTANTS) + len(loss.GUARDS)
                         + len(loss.GUARD_RUNS) + len(loss.BLOCKS))
        for name, mutations in declared.items():
            self.assertTrue(mutations, name)
            for old, _ in mutations:
                with self.subTest(mutant=name, target=old):
                    self.assertEqual(self.MODEL.count(old), 1)

    def test_each_guarded_case_keeps_its_statement_under_mutations_a_violating_mutant_extends(self):
        """A guarded case completes under its mutations with its statement kept, from a root or a recipe whose state
        it checks, and reaches the refusal or the ending it names; a mutant that must violate the same statement from
        the same root or recipe makes those replacements and one more, so the guard differs from it by one
        judgment."""
        loss = check.loss_checks
        self.assertEqual(set(loss.GUARDS) & set(loss.GUARD_RUNS), set())
        for name, (statement, root, mutations, refusal) in loss.GUARDS.items():
            with self.subTest(guard=name):
                prefix, free = loss.ROOTS[root]
                kept, reached = CASES[f"loss-guard-{name}"], CASES[f"loss-guard-{name}-reached"]
                self.assertIn(statement, loss.STATEMENTS)
                self.assertEqual((kept.expected, kept.depth, kept.mutations, kept.invariant),
                                 ("ok", len(prefix) + free + 1, mutations, "guarded"))
                self.assertEqual((reached.expected, reached.after, reached.mutations),
                                 ("violation", len(prefix) + 1, mutations))
                rendered = check.inputs(kept, ROOT / "quint")
                self.assertIn(f"\n  val guarded = {statement} and (turn == {len(prefix)} implies "
                              f"({loss.STANDS[root]}))\n", rendered["case.qnt"])
                self.assertIn(f"all {{ turn >= {len(prefix)}, step }}", rendered["case.qnt"])
                self.assertNotEqual(rendered["loss.qnt"], self.MODEL)
                self.assertIn(f"\n  val unreached = not({refusal})\n", check.inputs(reached, ROOT / "quint")["case.qnt"])
                self.assertTrue(any(kind == statement and at == root and set(mutations) < set(more)
                                    for kind, at, more in loss.MUTANTS.values()))
        for name, (statement, recipe, mutations, outcome) in loss.GUARD_RUNS.items():
            with self.subTest(guard=name):
                kept, reached = CASES[f"loss-guard-{name}"], CASES[f"loss-guard-{name}-reached"]
                self.assertIn(statement, loss.STATEMENTS)
                self.assertEqual((kept.expected, kept.recipe, kept.mutations), ("ok", recipe, mutations))
                self.assertEqual((reached.expected, reached.recipe, reached.mutations), ("violation", recipe, mutations))
                rendered = check.inputs(kept, ROOT / "quint")
                self.assertIn(f"\n  val guarded = {statement} and (turn == {len(recipe)} implies ({outcome}))\n",
                              rendered["case.qnt"])
                self.assertNotEqual(rendered["loss.qnt"], self.MODEL)
                self.assertIn(f"\n  val unreached = not(turn == {len(recipe)} and ({outcome}))\n",
                              check.inputs(reached, ROOT / "quint")["case.qnt"])
                self.assertTrue(any(kind == statement and steps == recipe and set(mutations) < set(more)
                                    for kind, steps, more in loss.RUN_MUTANTS.values()))

    def test_each_blocked_case_leaves_unreached_a_witness_the_unchanged_model_reaches_from_the_same_root(self):
        loss = check.loss_checks
        for name, (witness, root, mutations) in loss.BLOCKS.items():
            with self.subTest(block=name):
                prefix, free = loss.ROOTS[root]
                case = CASES[f"loss-block-{name}"]
                self.assertEqual(loss.WITNESSES[witness], root)
                self.assertEqual((case.expected, case.depth, case.mutations, case.invariant),
                                 ("ok", len(prefix) + free + 1, mutations, "blocked"))
                rendered = check.inputs(case, ROOT / "quint")
                self.assertIn(f"\n  val blocked = not({witness}) and (turn == {len(prefix)} implies "
                              f"({loss.STANDS[root]}))\n", rendered["case.qnt"])
                self.assertIn(f"all {{ turn >= {len(prefix)}, step }}", rendered["case.qnt"])
                self.assertNotEqual(rendered["loss.qnt"], self.MODEL)

    def test_every_rooted_case_pins_its_root_prefix_and_steps_under_the_rooted_scheduler(self):
        loss = check.loss_checks
        expected = {f"loss-safety-{root}": (root, "safety", "rootSafety") for root in loss.ROOTS}
        expected |= {f"loss-reach-{witness}": (root, "reach", "unreached") for witness, root in loss.WITNESSES.items()}
        expected |= {f"loss-mutant-{name}": (root, "mutant", statement)
                     for name, (statement, root, _) in loss.MUTANTS.items()}
        for name, (root, kind, invariant) in expected.items():
            with self.subTest(case=name):
                case = CASES[name]
                prefix, free = loss.ROOTS[root]
                rendered = check.inputs(case, ROOT / "quint")
                instance = rendered["case.qnt"]
                self.assertIn(f"import loss(BOUND = {len(prefix) + free}).*", instance)
                pinned = re.findall(r"all \{ turn == (\d+), (.*?) \},", instance)
                stand = loss.STANDS.get(root)
                gated = kind == "mutant" and stand is not None
                fixed = pinned[:-1] if gated else pinned
                self.assertEqual(fixed, [(str(at), action) for at, action in enumerate(prefix)])
                if gated:
                    self.assertEqual(pinned[-1], (str(len(prefix)), f"{stand}, step"))
                    self.assertIn(f"all {{ turn > {len(prefix)}, step }}", instance)
                else:
                    self.assertIn(f"all {{ turn >= {len(prefix)}, step }}", instance)
                argv = check.command(case, "quint", Path("/evidence"), 1)
                self.assertEqual(argv[argv.index("--step") + 1], "rooted")
                self.assertEqual(argv[argv.index("--invariant") + 1], invariant)
                if kind == "safety":
                    self.assertEqual((case.depth, case.after, case.expected), (len(prefix) + free + 1, None, "ok"))
                    conjunct = f" and (turn == {len(prefix)} implies ({stand}))" if prefix else ""
                    self.assertIn(f"\n  val rootSafety = safety{conjunct}\n", instance)
                else:
                    self.assertEqual((case.depth, case.after, case.expected), (None, len(prefix) + 1, "violation"))
                if kind == "mutant":
                    model = self.MODEL
                    for old, new in loss.MUTANTS[name.removeprefix("loss-mutant-")][2]:
                        model = model.replace(old, new)
                    self.assertEqual(rendered["loss.qnt"], model)
                    self.assertNotEqual(rendered["loss.qnt"], self.MODEL)
                else:
                    self.assertEqual(rendered["loss.qnt"], self.MODEL)

    def test_a_root_with_no_free_action_after_its_prefix_is_refused(self):
        loss = check.loss_checks
        saved = loss.ROOTS["opened"]
        try:
            for free in (0, -1):
                loss.ROOTS["opened"] = (saved[0], free)
                with self.subTest(free=free), self.assertRaises(ValueError):
                    list(loss.cases(check.Case))
        finally:
            loss.ROOTS["opened"] = saved

    def test_a_checkpoint_outside_its_run_or_its_recipe_is_refused(self):
        loss = check.loss_checks
        saved = dict(loss.CHECKPOINTS)
        name = "loss-run-host-loss"
        length = len(loss.RUNS[name][0])
        try:
            for points in ({"loss-run-nowhere": [(1, "true")]}, {name: [(0, "true")]}, {name: [(-1, "true")]},
                           {name: [(length + 1, "true")]}):
                loss.CHECKPOINTS.clear()
                loss.CHECKPOINTS.update(points)
                with self.subTest(points=points), self.assertRaises(ValueError):
                    list(loss.cases(check.Case))
            loss.CHECKPOINTS.clear()
            loss.CHECKPOINTS.update({name: [(1, "true"), (length, "true")]})
            list(loss.cases(check.Case))
        finally:
            loss.CHECKPOINTS.clear()
            loss.CHECKPOINTS.update(saved)

    def test_each_directed_run_pins_its_recipe_and_checks_its_checkpoints_and_final_state(self):
        loss = check.loss_checks
        for name, (recipe, outcome) in loss.RUNS.items():
            checks = "".join(f" and (turn == {at} implies ({state}))" for at, state in loss.CHECKPOINTS.get(name, []))
            definitions = {
                name: ("runSafety", f"\n  val runSafety = safety{checks} and (turn == {len(recipe)} implies ({outcome}))\n"),
                f"{name}-reached": ("runWitness", f"\n  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n"),
            }
            for case_name, (invariant, definition) in definitions.items():
                with self.subTest(case=case_name):
                    case = CASES[case_name]
                    instance = check.inputs(case, ROOT / "quint")["case.qnt"]
                    self.assertIn(f"import loss(BOUND = {len(recipe)}).*", instance)
                    pinned = re.findall(r"all \{ turn == (\d+), (.*?) \},", instance)
                    self.assertEqual(pinned, [(str(at), action) for at, action in enumerate(recipe)])
                    self.assertIn(definition, instance)
                    argv = check.command(case, "quint", Path("/evidence"), 1)
                    self.assertEqual(argv[argv.index("--step") + 1], "recipe")
                    self.assertEqual(argv[argv.index("--invariant") + 1], invariant)

    def test_each_recipe_mutant_pins_its_recipe_and_must_violate_its_statement_at_the_last_action(self):
        loss = check.loss_checks
        for name, (statement, recipe, mutations) in loss.RUN_MUTANTS.items():
            with self.subTest(mutant=name):
                case = CASES[f"loss-mutant-{name}"]
                rendered = check.inputs(case, ROOT / "quint")
                self.assertIn(f"import loss(BOUND = {len(recipe)}).*", rendered["case.qnt"])
                pinned = re.findall(r"all \{ turn == (\d+), (.*?) \},", rendered["case.qnt"])
                self.assertEqual(pinned, [(str(at), action) for at, action in enumerate(recipe)])
                model = self.MODEL
                for old, new in mutations:
                    model = model.replace(old, new)
                self.assertEqual(rendered["loss.qnt"], model)
                self.assertNotEqual(rendered["loss.qnt"], self.MODEL)
                argv = check.command(case, "quint", Path("/evidence"), 1)
                self.assertEqual(argv[argv.index("--step") + 1], "recipe")
                self.assertEqual(argv[argv.index("--invariant") + 1], statement)
                self.assertEqual((case.expected, case.trace, case.after, case.recipe), ("violation", None, None, recipe))
                log = "".join(f"State {n}: x\n" for n in range(1, len(recipe) + 1))
                log += "[violation] Found an issue\nError: Invariant q_inv is violated.\n"
                log += "5 states generated, 5 distinct states found, 0 states left on queue.\n"
                with self.assertRaisesRegex(RuntimeError, "which end at its recipe's last action"):
                    check.judge(case, log, 1)


class OverlapRoster(unittest.TestCase):
    """The overlap family's roster scan reads the model text as Quint does, the family's obligation record names
    each of its cases once, and the cases hold what the record claims of them."""

    MODEL = (ROOT / "quint/overlap.qnt").read_text()
    WITNESS = '  val witnessAck = s.nPhase == "acked"\n'
    RECORD = "overlap-former-owner-window-bounds-admission-model"
    CELLS = (("L", "noH1", "H1"), ("D", "noH1", "H1"), ("U", "noH1", "H1"), ("D", "noH2", "H2"), ("U", "noH2", "H2"))
    SUPPORTING = (("endBounded", 32, "H1"), ("withinBound", 33, "every"))

    def record(self):
        """Return the family's record as `read_catalog` of the receipts verifier decodes the catalog. The catalog
        holds the record once, in the shape `check_shape` admits."""
        spec = importlib.util.spec_from_file_location("verify_receipts", ROOT / "scripts/verify-receipts.py")
        verify = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = verify
        spec.loader.exec_module(verify)
        found = [entry for entry in verify.read_catalog()["records"]
                 if isinstance(entry, dict) and entry.get("id") == self.RECORD]
        self.assertEqual([verify.check_shape(entry) for entry in found], [None], f"the catalog's {self.RECORD}")
        return found[0]

    @staticmethod
    def checked(case):
        """Return the predicate a TLC case checks: its invariant's name with the case's own definitions, so that two
        cases that define one name differently check two predicates. Only a TLC case checks a predicate; any other
        case returns None."""
        return (case.invariant, case.extra) if case.command == "tlc" else None

    @staticmethod
    def instance(case):
        """Return the constant bindings of the instance module the runner renders for `case`."""
        return re.search(r"import overlap\((.*?)\)\.\*", check.inputs(case, ROOT / "quint")["case.qnt"])[1]

    @classmethod
    def misnamed(cls, record, cases):
        """Return the sorted names on which `record` and the overlap cases of `cases` disagree: a case of the family
        that the record's tests and controls leave out or hold more than once, a name they hold that is no case of
        the family, and a case on the wrong list. The controls are the cases that must violate a predicate that an
        unmutated case of the family must hold; every other case is a test."""
        family = {case.name: case for case in cases if case.family == "overlap"}
        controls = [control["test"] for control in record["controls"]]
        named = collections.Counter(record["tests"] + controls)
        held = {cls.checked(case) for case in family.values() if case.expected == "ok" and not case.mutations} - {None}
        owed = {name for name, case in family.items() if case.expected == "violation" and cls.checked(case) in held}
        return sorted((set(family) ^ set(named)) | {name for name, count in named.items() if count > 1}
                      | (owed ^ set(controls)))

    @classmethod
    def gaps(cls, record, cases):
        """Return, sorted, each requirement of the record's claim that the overlap TLC cases of `cases` leave unmet.
        The unmutated passing cases are counted by invariant and rendered instance, each with no definitions of its
        own. Exactly one searches every cell of `CELLS` at `BOUND` 32, and those five are the only target searches.
        Exactly one checks every invariant of `SUPPORTING` at its `BOUND` and `WATCH` in each of the configurations
        `L`, `D` and `U`. Each target search has a mutant control of the record that violates its predicate in the
        same instance. A control of the record violates every predicate that an unmutated passing case holds, except
        `withinBound`, whose searches are held by the depth each bound case declares."""
        family = {case.name: case for case in cases if case.family == "overlap" and case.command == "tlc"}
        controls = [family[control["test"]] for control in record["controls"] if control["test"] in family]
        violated = [case for case in controls if case.expected == "violation"]
        passing = [case for case in family.values() if case.expected == "ok" and not case.mutations]
        searches = [case for case in passing if cls.checked(case) in (("noH1", ""), ("noH2", ""))]
        stated = {f'{invariant} at BOUND = 32, CONFIG = "{config}", WATCH = "{watch}"': "target search"
                  for config, invariant, watch in cls.CELLS}
        stated.update({f'{invariant} at BOUND = {bound}, CONFIG = "{config}", WATCH = "{watch}"': "supporting check"
                       for invariant, bound, watch in cls.SUPPORTING for config in "LDU"})
        counted = collections.Counter(f"{case.invariant} at {cls.instance(case)}" for case in passing if not case.extra)
        searched = {f"{case.invariant} at {cls.instance(case)}" for case in searches}
        lacking = [f"{cell}: no {kind}" for cell, kind in stated.items() if counted[cell] == 0]
        lacking += [f"{cell}: more than one {kind}" for cell, kind in stated.items() if counted[cell] > 1]
        lacking += [f"{cell}: a target search outside the record's five" for cell in searched - set(stated)]
        lacking += [f"{case.name}: no mutant control in its instance" for case in searches
                    if not any(control.mutations and cls.checked(control) == cls.checked(case)
                               and cls.instance(control) == cls.instance(case) for control in violated)]
        held = {cls.checked(case) for case in passing} - {("withinBound", "")}
        lacking += [f"{invariant}: no control" for invariant, _ in held - {cls.checked(case) for case in violated}]
        lacking += [f"{case.name}: no declared depth" for case in passing
                    if case.invariant == "withinBound" and case.depth is None]
        return sorted(lacking)

    def test_the_obligation_record_names_every_case_of_the_family_once_as_a_test_or_a_control(self):
        record, cases = self.record(), list(check.cases())
        tests, controls = record["tests"], record["controls"]
        self.assertEqual(self.misnamed(record, cases), [])
        self.assertEqual(len(tests) + len(controls), sum(case.family == "overlap" for case in cases))
        added = dataclasses.replace(CASES["overlap-L-H1"], name="overlap-L-H9")
        moved, reach = controls[0]["test"], {"test": "overlap-D-H3", "violation": "violation noH3"}
        # `never` passes under its own definition of `unreached`, so the reach cases stay tests. `stray` violates a
        # predicate outside the set that unmutated passing cases hold, so it is a test.
        never = dataclasses.replace(CASES["overlap-L-reach-witnessHitInWindow"], name="overlap-L-never",
                                    expected="ok", extra="  val unreached = true\n", after=None)
        stray = dataclasses.replace(CASES["overlap-D-H3"], name="overlap-D-H9", invariant="noH9")
        for wrong, edited, among in (
                (["overlap-L-H9"], record, [*cases, added]),
                ([tests[0]], {**record, "tests": tests[1:]}, cases),
                ([tests[0]], {**record, "tests": [*tests, tests[0]]}, cases),
                (["typecheck"], {**record, "tests": [*tests, "typecheck"]}, cases),
                ([moved], {**record, "tests": [*tests, moved], "controls": controls[1:]}, cases),
                ([reach["test"]], {**record, "tests": [name for name in tests if name != reach["test"]],
                                   "controls": [*controls, reach]}, cases),
                ([], {**record, "tests": [*tests, never.name]}, [*cases, never]),
                ([], {**record, "tests": [*tests, stray.name]}, [*cases, stray])):
            with self.subTest(wrong=wrong, tests=len(edited["tests"]), controls=len(edited["controls"])):
                self.assertEqual(self.misnamed(edited, among), wrong)

    def test_the_record_s_five_target_searches_stand_and_each_held_invariant_has_a_control(self):
        record, cases = self.record(), list(check.cases())
        self.assertEqual(self.gaps(record, cases), [])

        def swapped(case, **changes):
            return [dataclasses.replace(case, **changes) if entry.name == case.name else entry for entry in cases]

        def without(*names):
            return ({**record, "tests": [name for name in record["tests"] if name not in names],
                     "controls": [control for control in record["controls"] if control["test"] not in names]},
                    [case for case in cases if case.name not in names])

        h1, h2 = CASES["overlap-L-H1"], 'noH2 at BOUND = 32, CONFIG = "U", WATCH = "H2"'
        control = CASES["overlap-U-mutant-anyRecord-H2"]
        h2_controls = [entry["test"] for entry in record["controls"] if entry["violation"] == "violation noH2"]
        again = dataclasses.replace(h1, name="overlap-L-H1-again")
        for lacking, (edited, among) in (
                (['noH1 at BOUND = 32, CONFIG = "L", WATCH = "H1": no target search',
                  'noH1 at BOUND = 32, CONFIG = "L", WATCH = "witnessPastNaming": a target search outside the '
                  "record's five", "overlap-L-H1: no mutant control in its instance"],
                 (record, swapped(h1, settings={**h1.settings, "WATCH": '"witnessPastNaming"'}))),
                ([f"{h2}: no target search"], without("overlap-U-H2")),
                (['noH1 at BOUND = 32, CONFIG = "L", WATCH = "H1": more than one target search'],
                 ({**record, "tests": [*record["tests"], again.name]}, [*cases, again])),
                (['withinBound at BOUND = 33, CONFIG = "L", WATCH = "every": no supporting check'],
                 without("overlap-L-bound")),
                (['endBounded at BOUND = 32, CONFIG = "L", WATCH = "H1": no supporting check'],
                 (record, swapped(CASES["overlap-L-end"], invariant="lockExcludes"))),
                (["noH2: no control", "overlap-D-H2: no mutant control in its instance",
                  "overlap-U-H2: no mutant control in its instance"], without(*h2_controls)),
                (["overlap-U-H2: no mutant control in its instance"],
                 (record, swapped(control, settings={**control.settings, "WATCH": '"witnessPastCommit"'}))),
                (["overlap-L-bound: no declared depth"], (record, swapped(CASES["overlap-L-bound"], depth=None)))):
            with self.subTest(lacking=lacking):
                self.assertEqual(self.gaps(edited, among), lacking)

    def scan(self, *edits):
        text = self.MODEL
        for old, new in edits:
            self.assertEqual(text.count(old), 1)
            text = text.replace(old, new)
        check.overlap_checks.check_model(text)

    def test_a_string_that_holds_a_backslash_ends_at_its_next_double_quote(self):
        with self.assertRaisesRegex(ValueError, r"records no \['H1'\]"):
            self.scan(('rec("H1")', 'WATCH == "H1"'),
                      ("  pure val NONE = -1\n", '  pure val NONE = -1\n  pure val slash = "\\"  // rec("H1")\n'))
        self.scan((self.WITNESS, '  pure val sep = "\\"\n  pure val marker = "/*"\n' + self.WITNESS + "  // */\n"))

    def test_blanks_or_a_comment_between_the_tokens_of_a_recorder_and_behind_val_are_read(self):
        self.scan(('rec("H1")', 'rec /* note */ ( "H1" )'))
        with self.assertRaisesRegex(ValueError, "witnessExtra"):
            self.scan((self.WITNESS, "  val /* note */ witnessExtra = true\n" + self.WITNESS))

    def test_a_witness_with_a_type_annotation_stands_in_the_roster(self):
        with self.assertRaisesRegex(ValueError, "witnessExtra"):
            self.scan((self.WITNESS, "  val witnessExtra: bool = true\n" + self.WITNESS))

    def test_a_witness_stands_in_the_roster_wherever_its_line_holds_it_and_as_a_def(self):
        for extra in ("   val witnessExtra = true\n", "  val other = true val witnessExtra = true\n",
                      "  pure def witnessExtra = true\n", "val witnessExtra = true\n", "    val witnessExtra = true\n",
                      "\tval witnessExtra = true\n", "  /* note */ val witnessExtra = true\n",
                      "  def witnessExtra = true\n", "  def witnessExtra: bool = true\n",
                      "  pure val witnessExtra = true\n", "  action witnessExtra = true\n",
                      "  temporal witnessExtra = always(true)\n", "  run witnessExtra = init\n",
                      "  nondet witnessExtra = Set(true).oneOf()\n", "  var witnessExtra: bool\n",
                      "  const witnessExtra: bool\n"):
            with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, "witnessExtra"):
                self.scan((self.WITNESS, extra + self.WITNESS))

    def test_a_string_is_inert_and_a_recorder_or_a_witness_keeps_its_place_in_another_form(self):
        inert = '  pure val text = "\n  val witnessExtra = true\n  val witnessOther: bool = true\n"\n'
        first = "/// The overlap of"
        for old, new in ((self.WITNESS, inert + self.WITNESS), ('rec("H1")', '"H1".rec()'),
                         ('rec("H1")', 'rec ("H1", /* trailing comma */ )'), (first, '#!/usr/bin/env quint "\n' + first),
                         (self.WITNESS, "\t" + self.WITNESS.strip() + " val other = true\n"),
                         (self.WITNESS, self.WITNESS.replace("witnessAck =", "witnessAck: bool =")),
                         (self.WITNESS, self.WITNESS + "  val both = witnessAck and witnessLiveStall\n")):
            with self.subTest(new=new):
                self.scan((old, new))

    def test_a_recorder_outside_the_code_or_in_a_form_the_scan_cannot_read_is_refused(self):
        first, gone = "/// The overlap of", ('rec("H1")', 'WATCH == "H1"')
        own = "  pure def rec(name: str): bool = WATCH == name\n"
        spare = own + '  pure def spare::rec(name: str): bool = name == "unused"\n'
        module = "module spare {\n  pure def rec(name: str): bool = false\n}\n"
        last = "  val withinBound = turn <= BOUND - 1\n}\n"
        nested = '  pure val other = {\n    pure def rec(name: str): bool = false\n    rec("H1")\n  }\n'
        for reason, *edits in ((r"records no \['H1'\]", gone, (first, '#!/usr/bin/env quint rec("H1")\n' + first)),
                               (r"line \d+: a use of rec", ('rec("H1")', 'Decoy::rec ("H1")')),
                               (r"line \d+: a use of rec", (own, spare), ('rec("H1")', 'spare::rec ("H1")')),
                               (r"line \d+: a use of rec", ('rec("H1")', 'spare.rec("H1")')),
                               (r"line \d+: a use of rec", ('rec("H1")', "rec(WATCH)")),
                               (r"line \d+: a second definition of rec", gone, (self.WITNESS, nested + self.WITNESS)),
                               (r"line \d+: a second definition of rec", (first, module + first)),
                               (r"line \d+: a second definition of rec", (last, last + module)),
                               ("'witnessExtra'.*'witnessOther'", (self.WITNESS, self.WITNESS.replace(
                                   "witnessAck", "(witnessExtra, witnessOther)") + self.WITNESS)),
                               (r"line \d+: an unclosed", (self.WITNESS, "  /* " + self.WITNESS))):
            with self.subTest(edits=edits), self.assertRaisesRegex(ValueError, reason):
                self.scan(*edits)


class Dispatch(unittest.TestCase):
    def test_every_dispatcher_refuses_an_undeclared_family(self):
        source = ROOT / "quint"
        for command in ("typecheck", "replay", "simulate", "tlc"):
            case = check.Case("stray", command=command, invariant="safety", family="nope")
            for name, call, args in [("inputs", check.inputs, (case, source)),
                                     ("command", check.command, (case, "quint", ROOT, 41234)),
                                     ("constants", check.constants, (case,)),
                                     ("judge", check.judge, (case, "", 0))]:
                with self.subTest(command=command, dispatcher=name), \
                        self.assertRaisesRegex(ValueError, "unknown family nope"):
                    call(*args)

    def test_only_the_session_family_takes_a_session_replay_or_simulation_verdict(self):
        per_action = ",".join(f"{name}:1" for name in check.REPLAY_ACTIONS)
        replay = (f"q1 connect replay: traces={check.REPLAY_TRACES} actions={check.REPLAY_TRACES + 1} longest=3 "
                  f"per_action={per_action} agreement=all\ntest result: ok. 1 passed;")
        session = check.Case("connect-replay", command="replay")
        self.assertEqual(check.judge(session, replay, 0)["traces"], check.REPLAY_TRACES)
        self.assertEqual(check.judge(CASES["simulation"], simulation(), 0)["traces"], int(check.SAMPLES))
        # The tenure family declares a replay and no simulation; the prefix family declares neither.
        for command, log, family in (("replay", replay, "prefix"), ("simulate", simulation(), "prefix"),
                                     ("simulate", simulation(), "tenure")):
            case = check.Case("stray", command=command, invariant="safety", family=family)
            with self.subTest(command=command, family=family), self.assertRaisesRegex(ValueError, "has no"):
                check.judge(case, log, 0)

    def test_a_mutation_target_absent_or_repeated_refuses(self):
        for text in ("", "a a"):
            case = check.Case("stray", command="tlc", invariant="safety", mutations=(("a", "b"),))
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, "mutation target count"):
                check.apply_mutations(case, text)

    def test_a_tenure_mutation_chain_refuses_a_target_the_first_replacement_removed(self):
        first = ("val admitted = h == rec.owner", "val admitted = true")
        alone = check.Case("stray", command="tlc", invariant="safety", family="tenure", mutations=(first,))
        self.assertIn("val admitted = true", check.inputs(alone, ROOT / "quint")["tenure.qnt"])
        case = check.Case("stray", command="tlc", invariant="safety", family="tenure",
                          mutations=(first, ("val admitted = h == rec.owner", "val admitted = false")))
        with self.assertRaisesRegex(ValueError, "mutation target is not unique"):
            check.inputs(case, ROOT / "quint")

    def test_a_tenure_instance_keeps_the_schedules_its_recipe_names_and_drops_the_others(self):
        case = check.Case("stray", command="tlc", invariant="safety", family="tenure", recipe=["takeoverStep"])
        texts = check.inputs(case, ROOT / "quint")
        self.assertIn("recipe = any {\n    all { Set(0).contains(turn), takeoverStep },", texts["case.qnt"])
        self.assertIn("  action takeoverStep = any {\n", texts["tenure.qnt"])
        for dropped in ("step", "restartStep", "reclaimStep", "handoffStep"):
            with self.subTest(dropped=dropped):
                self.assertNotIn(f"  action {dropped} = any {{\n", texts["tenure.qnt"])

    def test_a_tenure_instance_holds_what_its_case_names_and_what_that_reaches(self):
        text = (ROOT / "quint/tenure.qnt").read_text()
        prune = check.tenure_checks.prune
        self.assertEqual(prune(text, {"reclaimStep", "safety", "reclaimInit"}, "stray").count("\n  action reclaimStep ="), 1)
        kept = prune(text, {"OwnBumpBeforeFB"}, "stray")
        self.assertIn("\n  val OwnBumpBeforeFB = ", kept)
        for dropped in ("  val safety = ", "  action init = ", "  action restartReport2(", "  val witnessFlip = "):
            with self.subTest(dropped=dropped):
                self.assertIn(dropped, text)
                self.assertNotIn(dropped, kept)
        for stays in ("  pure val EMAX = 3", "  var rec: Shard", "  type Proc = ", "  const BOUND: int"):
            with self.subTest(stays=stays):
                self.assertIn(stays, kept)
        reached = prune(text, {"restartReport2"}, "stray")
        for name in ("restartReport2", "restartDevice", "deviceStep", "advance", "unchangedRecords", "liveKey"):
            with self.subTest(reached=name):
                self.assertRegex(reached, rf"\n  (action|def) {name}\b")
        head, found, tail = check.tenure_checks.items(text, "stray")
        self.assertEqual("\n".join(head + [line for _, _, block in found for line in block] + tail), text)
        every = {name for kind, name, _ in found if kind in check.tenure_checks.PRUNABLE}
        self.assertEqual(prune(text, every, "stray"), text)

    def test_a_tenure_case_enters_by_its_instance_text_recipe_invariant_and_step(self):
        entries = check.tenure_checks.entries
        recipe = check.Case("stray", command="tlc", invariant="runSafety", family="tenure", recipe=['start("h1")'],
                            extra="  val runSafety = safety and turn < 3\n")
        self.assertLessEqual({"start", "safety", "turn", "runSafety", "init"}, entries(recipe))
        self.assertNotIn("step", entries(recipe))
        search = check.Case("stray", command="tlc", invariant="NoEpochReuse", family="tenure")
        self.assertLessEqual({"NoEpochReuse", "init", "step"}, entries(search))
        rooted = check.Case("stray", command="tlc", invariant="safety", family="tenure", step="prefixed",
                            extra="  action caseInit = reclaimInit\n  action prefixed = reclaimStep\n")
        self.assertLessEqual({"safety", "reclaimInit", "reclaimStep"}, entries(rooted))
        self.assertFalse({"init", "step"} & entries(rooted))

    def test_a_tenure_model_with_a_repeated_item_or_an_unknown_module_level_line_refuses_by_case(self):
        text = (ROOT / "quint/tenure.qnt").read_text()
        close = text.rindex("\n}")
        repeated = text[:close] + "\n  val safety = true" + text[close:]
        stray = text[:close] + "\n  nondet h = HOSTS.oneOf()" + text[close:]
        dangling = text[:close] + "\n  /// A comment that no item follows." + text[close:]
        for name, model, message in (("repeated", repeated, r"defines \['safety'\] more than once"),
                                     ("stray", stray, "module-level line that opens no item"),
                                     ("dangling", dangling, "doc comment that no item follows")):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, f"stray: .*{message}"):
                check.tenure_checks.prune(model, {"step"}, "stray")

    def test_a_preserve_mutation_target_absent_repeated_or_removed_refuses(self):
        first = ("pure val END = true", "pure val END = false")
        alone = check.Case("stray", command="tlc", invariant="safety", family="preserve", mutations=(first,))
        self.assertIn("pure val END = false", check.inputs(alone, ROOT / "quint")["preserve.qnt"])
        for mutations in ((("no such text", "x"),), (("st.srv", "x"),), (first, first)):
            case = check.Case("stray", command="tlc", invariant="safety", family="preserve", mutations=mutations)
            with self.subTest(mutations=mutations), self.assertRaisesRegex(ValueError, "mutation target is not unique"):
                check.inputs(case, ROOT / "quint")

    def test_a_setting_that_names_no_constant_of_its_family_refuses(self):
        for family in ("session", "detect", "route", "tenure", "prefix", "coverage", "capture", "preserve", "suffix", "saturation", "keyops", "binder", "creation"):
            case = check.Case("stray", command="tlc", invariant="safety", family=family, settings={"BOUNDS": "9"})
            with self.subTest(family=family), self.assertRaisesRegex(ValueError, f"name no {family} constant"):
                check.inputs(case, ROOT / "quint")

    def test_the_binder_release_scope_mutant_widens_the_restored_devices_and_keeps_the_decoded_names(self):
        model = check.inputs(CASES["binder-mutant-release-ignores-record"], ROOT / "quint")["binder.qnt"]
        self.assertIn("releasedNames: st.releasedNames.replaceAt(a, rawNames(st.rawRecords.nth(a)))", model)
        self.assertNotIn("requests: st.requests.replaceAt(a, st.records.nth(a))", model)

    def test_each_binder_invariant_stated_beside_the_model_has_a_mutant_that_must_violate_it(self):
        """A passing case shows that the model satisfies an invariant its instance module defines. A mutant case
        that changes the model's copy and checks the same definitions shows that the invariant can fail."""
        binder = [case for case in CASES.values() if case.family == "binder" and case.extra and not case.recipe]
        held = {case.invariant: case.extra for case in binder if case.expected == "ok"}
        broken = {case.invariant for case in binder
                  if case.expected == "violation" and case.mutations and case.extra == held.get(case.invariant)}
        self.assertLessEqual({"RollbackOnlyMoved", "UnlinkOnlyAfterRestores"}, set(held))
        self.assertEqual(set(held) - broken, set())

    def test_a_setting_on_a_typecheck_or_replay_refuses(self):
        for command, family in (("typecheck", "coverage"), ("replay", "session")):
            case = check.Case("stray", command=command, family=family, settings={"BOUND": "9"} if family == "coverage"
                              else {next(iter(check.CONSTANTS)): "1"})
            with self.subTest(command=command), self.assertRaisesRegex(ValueError, "applies no settings"):
                check.inputs(case, ROOT / "quint")


def passing(depth):
    """A TLC log of a completed check without violation whose search reached `depth`."""
    return ("[ok] No violation found\nModel checking completed. No error has been found.\n"
            "10 states generated, 7 distinct states found, 0 states left on queue\n"
            f"The depth of the complete state graph search is {depth}.\n")


# A synthetic projection of two prefix actions at BOUND 3, whose declared values the tests state as literals.
SYNTHETIC = {"prefix": ["fill(0)", "capture"], "step": "step", "settings": {"BOUND": "3"},
             "witnesses": ["witnessWarm"], "mutants": {}}
JOIN = check.join_checks.PROJECTIONS


def projection_case_names(name, projection):
    base = f"join-{name}"
    return [f"{base}-safety"] + [f"{base}-reach-{w}" for w in projection["witnesses"]] + \
        [f"{base}-mutant-{m}" for m in projection["mutants"]]


class Projections(unittest.TestCase):
    def test_a_join_check_short_of_its_bound_is_refused(self):
        case = CASES["join-capture-suffix-safety"]
        self.assertEqual(check.judge(case, passing(case.depth), 0)["depth"], case.depth)
        for depth in (case.depth - 1, case.depth + 1):
            with self.subTest(depth=depth), self.assertRaisesRegex(RuntimeError, "reached depth"):
                check.judge(case, passing(depth), 0)

    def test_a_handoff_root_short_of_its_bound_or_a_witness_inside_its_prefix_is_refused(self):
        handoff = check.tenure_checks.HANDOFF_ROOTS
        self.assertEqual(sorted(handoff), ["draining", "issued", "serving", "targetBumped", "transferred"])
        roots = [case for name, case in CASES.items() if name.startswith("tenure-handoff-") and case.expected == "ok"]
        reaches = [case for name, case in CASES.items() if name.startswith("tenure-handoff-reach-")]
        self.assertEqual(sorted(case.name for case in roots), sorted(f"tenure-handoff-{root}" for root in handoff))
        prefixes = {f"tenure-handoff-{root}": handoff[root][0] for root in handoff}
        prefixes.update({f"tenure-handoff-reach-{witness}": handoff[root][0]
                         for root, witness in check.tenure_checks.HANDOFF_REACHES})
        self.assertEqual(sorted(case.name for case in roots + reaches), sorted(prefixes))
        for case in roots:
            with self.subTest(case=case.name):
                turns = handoff[case.name.removeprefix("tenure-handoff-")][1]
                self.assertEqual(case.depth, int(case.settings["BOUND"]) + 1)
                self.assertEqual(case.depth, len(prefixes[case.name]) + turns + 1)
                self.assertEqual(check.judge(case, passing(case.depth), 0)["depth"], case.depth)
                for depth in (case.depth - 1, case.depth + 1):
                    with self.subTest(depth=depth), self.assertRaisesRegex(RuntimeError, "reached depth"):
                        check.judge(case, passing(depth), 0)
        for case in reaches:
            limit = int(case.settings["BOUND"]) + 1
            with self.subTest(case=case.name):
                self.assertEqual(case.after, len(prefixes[case.name]) + 1)
                for states in (case.after + 1, limit):
                    self.assertEqual(check.judge(case, violation(states), 1)["trace"], states)
                for states in (case.after, limit + 1):
                    with self.subTest(states=states), self.assertRaisesRegex(RuntimeError, "states 1 to N in order"):
                        check.judge(case, violation(states), 1)
        for case in roots + reaches:
            prefix = prefixes[case.name]
            scheduler = (f"  action prefixed = any {{ prefix, all {{ turn >= {len(prefix)}, handoffStep }} }}\n"
                         if prefix else "  action prefixed = handoffStep\n")
            with self.subTest(case=case.name):
                texts = check.inputs(case, ROOT / "quint")
                self.assertEqual(case.step, "prefixed")
                self.assertIn("  action caseInit = reclaimInit\n", texts["case.qnt"])
                self.assertIn(scheduler, texts["case.qnt"])
                for at, action in enumerate(prefix):
                    self.assertIn(f"    all {{ turn == {at}, {action} }},\n", texts["case.qnt"])
                self.assertIn("  action handoffStep = any {\n", texts["tenure.qnt"])

    def test_the_arm_root_short_of_its_bound_or_a_violation_inside_its_prefix_is_refused(self):
        rooted = {name: case for name, case in CASES.items()
                  if name.startswith("tenure-takeover-afterArmReport1") or name == "tenure-takeover-ArmFbConfirmed"}
        searches = [case for case in rooted.values() if case.expected == "ok"]
        violations = [case for case in rooted.values() if case.expected == "violation"]
        self.assertEqual(len(searches), 2)
        self.assertEqual(len(violations), 6)
        prefix = len(check.tenure_checks.ARM_ROOT)
        for case in searches:
            with self.subTest(case=case.name):
                self.assertEqual(case.depth, int(case.settings["BOUND"]) + 1)
                self.assertEqual(check.judge(case, passing(case.depth), 0)["depth"], case.depth)
                with self.assertRaisesRegex(RuntimeError, "reached depth"):
                    check.judge(case, passing(case.depth - 1), 0)
        for case in violations:
            with self.subTest(case=case.name):
                self.assertEqual(case.after, prefix + 1)
                self.assertEqual(check.judge(case, violation(case.after + 1), 1)["trace"], case.after + 1)
                with self.assertRaisesRegex(RuntimeError, "states 1 to N in order"):
                    check.judge(case, violation(case.after), 1)

    def test_a_join_violation_inside_its_prefix_or_past_its_bound_is_refused(self):
        case = CASES["join-coverage-preserve-mutant-recover-before-page-fence"]
        limit = int(case.settings["BOUND"]) + 1
        for states in (case.after + 1, limit):
            with self.subTest(states=states):
                self.assertEqual(check.judge(case, violation(states), 1)["trace"], states)
        for states in (case.after, limit + 1):
            with self.subTest(states=states), self.assertRaisesRegex(RuntimeError, "states 1 to N in order"):
                check.judge(case, violation(states), 1)

    def test_a_reclaim_reach_violation_inside_its_prefix_or_past_its_bound_is_refused(self):
        roots = check.tenure_checks.RECLAIM_ROOTS
        for name, root in (("tenure-reach-witnessFourthEntry", "takenOver"),
                           ("tenure-reach-witnessFourthAttach", "ended")):
            case, (prefix, turns) = CASES[name], roots[root]
            limit = int(case.settings["BOUND"]) + 1
            with self.subTest(case=name):
                self.assertEqual((case.step, case.after, limit), ("prefixed", len(prefix) + 1, len(prefix) + turns + 1))
                for states in (len(prefix) + 2, limit):
                    self.assertEqual(check.judge(case, violation(states), 1)["trace"], states)
                for states in (len(prefix) + 1, limit + 1):
                    with self.subTest(states=states), self.assertRaisesRegex(RuntimeError, "states 1 to N in order"):
                        check.judge(case, violation(states), 1)

    def test_every_prefixed_violation_declares_the_states_its_trace_may_hold(self):
        unpinned = [name for name, case in CASES.items() if case.step == "prefixed" and case.expected == "violation"
                    and case.after is None and case.trace is None]
        self.assertEqual(unpinned, [])

    def test_a_join_violation_with_malformed_state_labels_is_refused(self):
        case = CASES["join-capture-suffix-mutant-release-ignores-hold"]
        good = [str(n) for n in range(1, 11)]
        self.assertEqual(check.judge(case, labelled(good), 1)["trace"], 10)
        for name, labels in (("missing state 1", good[1:]), ("reordered", good[:2] + [good[3], good[2]] + good[4:]),
                             ("duplicated", good[:3] + ["3"] + good[3:]), ("zero-padded", good[:1] + ["02"] + good[2:]),
                             ("stray", good + ["12"])):
            with self.subTest(name), self.assertRaisesRegex(RuntimeError, "states 1 to N in order"):
                check.judge(case, labelled(labels), 1)

    def test_a_synthetic_projection_pins_its_prefix_scheduler_depth_and_threshold(self):
        safety, reach = check.projection_cases("join", "stray", SYNTHETIC)
        self.assertEqual((safety.depth, safety.after, reach.after, reach.depth), (4, None, 3, None))
        for case in (safety, reach):
            self.assertEqual(case.step, "component")
            self.assertIn("  action component = any {\n    all { turn == 0, fill(0) },\n    all { turn == 1, capture },\n"
                          "    all { turn >= 2, step },\n  }\n", case.extra)

    def test_every_declared_projection_runs_its_scheduler_after_its_prefix(self):
        for name, projection in JOIN.items():
            prefix, bound = projection.get("prefix", []), int(projection["settings"]["BOUND"])
            step = "component" if prefix else projection["step"]
            for case_name in projection_case_names(name, projection):
                case = CASES[case_name]
                with self.subTest(case=case_name):
                    argv = check.command(case, "quint", Path("/evidence"), 1)
                    self.assertEqual(argv[argv.index("--step") + 1], step)
                    text = check.inputs(case, ROOT / "quint")["case.qnt"]
                    self.assertTrue(text.startswith("module joinCase {\n"), text[:80])
                    self.assertIn(f"  pure val BOUND = {bound}\n", text)
                    if prefix:
                        for at, action in enumerate(prefix):
                            self.assertIn(f"    all {{ turn == {at}, {action} }},\n", case.extra)
                        self.assertIn(f"    all {{ turn >= {len(prefix)}, {projection['step']} }},\n", case.extra)
                    else:
                        self.assertNotIn("action component", case.extra)
                    if case_name.endswith("-safety"):
                        self.assertEqual((case.depth, case.after), (bound + 1, None))
                    else:
                        self.assertEqual((case.depth, case.after), (None, len(prefix) + 1))

    def test_a_command_that_drops_a_cases_step_is_refused(self):
        case = CASES["join-capture-suffix-safety"]

        def dropped(case, quint, directory, port):
            return ["quint", "verify", "case.qnt", "--invariant", case.invariant]

        def other(case, quint, directory, port):
            return ["quint", "verify", "case.qnt", "--invariant", case.invariant, "--step", "step"]

        original = check.join_checks.command
        try:
            for stub in (dropped, other):
                check.join_checks.command = stub
                with self.subTest(stub=stub.__name__), self.assertRaisesRegex(ValueError, "drops the case's step"):
                    check.command(case, "quint", Path("/evidence"), 1)
        finally:
            check.join_checks.command = original

    def test_a_command_that_drops_a_cases_recipe_is_refused(self):
        case = CASES["capture-mutant-LoadGuardNeverFires"]
        self.assertEqual(check.command(case, "quint", Path("/evidence"), 1)[-2:], ["--step", "recipe"])
        original = check.capture_checks.command

        def dropped(case, quint, directory, port):
            return original(case, quint, directory, port)[:-2]

        def other(case, quint, directory, port):
            return [*original(case, quint, directory, port)[:-1], "step"]

        try:
            for stub in (dropped, other):
                check.capture_checks.command = stub
                with self.subTest(stub=stub.__name__), self.assertRaisesRegex(
                        ValueError, rf"^{re.escape(case.name)}: the capture command drops the case's recipe$"):
                    check.command(case, "quint", Path("/evidence"), 1)
        finally:
            check.capture_checks.command = original

    def test_a_step_beside_a_recipe_or_on_a_session_case_refuses(self):
        for fields in ({"family": "suffix", "recipe": ["seal"], "step": "step"}, {"step": "step"}):
            with self.subTest(fields=fields), self.assertRaisesRegex(ValueError, "step applies only"):
                check.Case("stray", **fields)

    def test_a_case_that_declares_an_invariant_and_a_temporal_property_refuses(self):
        with self.assertRaisesRegex(ValueError, "^stray: a case checks one property"):
            check.Case("stray", invariant="safety", temporal="progress")

    def test_a_tlc_case_without_one_named_property_refuses(self):
        for fields in ({}, {"invariant": "safety,agreement"}, {"temporal": "progress, liveness"}, {"invariant": "true"}):
            with self.subTest(fields=fields), self.assertRaisesRegex(ValueError, "^stray: a tlc case names one property"):
                check.Case("stray", **fields)
        for fields in ({"command": "typecheck"}, {"command": "replay"}, {"command": "simulate", "invariant": "safety"},
                       {"invariant": "runSafety"}, {"temporal": "progress"}):
            with self.subTest(fields=fields):
                check.Case("stray", **fields)

    def test_a_recipe_on_a_session_case_refuses(self):
        with self.assertRaisesRegex(ValueError, "^stray: a recipe applies only to a family case"):
            check.Case("stray", invariant="safety", expected="violation", recipe=["init"])

    def test_a_passing_check_with_states_left_on_its_queue_is_refused(self):
        case = CASES["join-prefix-saturation-safety"]
        with self.assertRaisesRegex(RuntimeError, "left on its queue"):
            check.judge(case, passing(case.depth).replace("0 states left", "3 states left"), 0)

    def test_a_violation_without_a_declared_length_needs_ordered_labels(self):
        case = CASES["suffix-run-damagedTombReused-reached"]
        self.assertEqual((case.after, case.trace), (None, None))
        self.assertEqual(check.judge(case, violation(5), 1)["trace"], 5)
        for labels in (["1", "2", "2", "3"], ["1", "02", "3"], ["1", "3"], ["1", "\u0662"]):
            with self.subTest(labels=labels), self.assertRaisesRegex(RuntimeError, "states 1 to N in order"):
                check.judge(case, labelled(labels), 1)

    def test_an_after_threshold_without_a_bound_is_a_lower_limit_alone(self):
        case = check.Case("stray", invariant="unreached", expected="violation", after=3)
        self.assertEqual(check.judge(case, violation(9), 1)["trace"], 9)
        with self.assertRaisesRegex(RuntimeError, "states 1 to N in order"):
            check.judge(case, violation(3), 1)

    def test_a_projection_declaration_out_of_its_bounds_or_with_a_repeated_identity_refuses(self):
        self.assertEqual(len(list(check.projection_cases("join", "stray", SYNTHETIC))), 2)
        repeated = {"a": ("Retained", "witnessWarm", [("x", "y")]), "b": ("Retained", "witnessWarm", [("x", "y")])}
        for projection, message in (({**SYNTHETIC, "settings": {"BOUND": "2"}}, "leaves no step"),
                                    ({**SYNTHETIC, "mutants": {"m": ("Retained", "witnessChain", [])}}, "is not a witness"),
                                    ({**SYNTHETIC, "mutants": repeated}, "one property under one mutation list")):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                list(check.projection_cases("join", "stray", projection))

    def test_a_depth_on_a_violation_or_a_trace_length_on_a_passing_check_refuses(self):
        for fields, message in (({"depth": 4, "expected": "violation"}, "depth applies"),
                                ({"after": 3}, "trace length applies"), ({"trace": 5}, "trace length applies")):
            with self.subTest(fields=fields), self.assertRaisesRegex(ValueError, message):
                check.Case("stray", **fields)

    def test_no_join_mutant_repeats_a_registered_mutant(self):
        registered = [list(case.mutations) for case in CASES.values() if case.family != "join" and case.mutations]
        for name, projection in JOIN.items():
            for mutant, (_, _, mutations) in projection["mutants"].items():
                with self.subTest(projection=name, mutant=mutant):
                    self.assertNotIn(list(mutations), registered)

    def test_every_reduction_and_mutation_target_occurs_once_in_its_file(self):
        joins = (ROOT / "quint/joins.qnt").read_text()
        for name, projection in JOIN.items():
            module = check.join_checks.module_text(joins, projection["module"])
            for source, old, _ in projection["reductions"]:
                with self.subTest(projection=name, reduction=old):
                    self.assertEqual((ROOT / "quint" / source).read_text().count(old), 1)
            for mutant, (_, _, mutations) in projection["mutants"].items():
                for old, _ in mutations:
                    with self.subTest(projection=name, mutant=mutant, target=old):
                        self.assertEqual(module.count(old), 1)

    def test_the_floor_rule_is_the_prefix_models_shrink_condition(self):
        prefix = (ROOT / "quint/prefix.qnt").read_text()
        joins = (ROOT / "quint/joins.qnt").read_text()
        self.assertIn("val newest = p.at + 1 >= known\n", prefix)
        self.assertIn("val shrink = newest and submitted.forall(q => q == p.id or succeeded.contains(q) or q < p.id)\n",
                      prefix)
        self.assertIn("    p.at + 1 >= P::known and P::submitted.forall(q => q == p.id or P::succeeded.contains(q) "
                      "or q < p.id)\n", joins)


# The stand-in for `quint run` resolves a relative `--out-itf` path against its working directory.
QUINT_RUN = """#!/bin/sh
while [ $# -gt 0 ]; do
  case "$1" in
    --out-itf) out=$2; shift ;;
    --max-steps) steps=$2; shift ;;
  esac
  shift
done
states='{}'
while [ "$steps" -gt 0 ]; do states="$states,{}"; steps=$((steps - 1)); done
printf '{"#meta":{"format":"ITF"},"states":[%s]}\\n' "$states" > "$out"
"""


# A stub `quint run` whose trace holds `--max-steps` + 1 states, each naming the trace's working directory.
QUINT_NAMED = QUINT_RUN.replace("states='{}'", 'name=$(basename "$PWD"); one="{\\"n\\":\\"$name\\"}"; states=$one').replace(
    'states="$states,{}"', 'states="$states,$one"')


def standbys_fixtures():
    spec = importlib.util.spec_from_file_location("standbys_fixtures", ROOT / "quint/standbys_fixtures.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ReplayedRuns(unittest.TestCase):
    def test_each_checked_run_is_the_recipe_of_its_committed_replay_trace(self):
        storage = ROOT / "crates/kestrike/src/storage"
        for model, checks, fixtures in (("escrow", check.escrow_checks, "builder_tests/escrow_replay_fixtures"),
                                        ("gate", check.gate_checks, "volume/gate_replay_fixtures"),
                                        ("marklog", check.marklog_checks, "marklog_replay_fixtures"),
                                        ("grace", check.grace_checks, "grace_replay_fixtures"),
                                        ("lookup", check.lookup_checks, "lookup_replay_fixtures"),
                                        ("reclaim", check.reclaim_checks, "reclaim_replay_fixtures"),
                                        ("register", check.register_checks, "register_replay_fixtures"),
                                        ("burst", check.burst_checks, "../native/burst_tests/replay_fixtures"),
                                        ("settle", check.settle_checks, "../net/settle_replay_fixtures"),
                                        ("watchdog", check.watchdog_checks, "../native/watchdog_tests/replay_fixtures")):
            self.assertTrue(checks.RUNS, model)
            for name, row in checks.RUNS.items():
                with self.subTest(run=name):
                    prefix = f"{model}-run-"
                    self.assertTrue(name.startswith(prefix))
                    trace = storage / fixtures / (name[len(prefix):].replace("-", "_") + ".itf.json")
                    # The one checked run that no replay trace records.
                    if name == "settle-run-rowless-settle":
                        self.assertFalse(trace.exists())
                        continue
                    meta = json.loads(trace.read_text())["#meta"][model]
                    self.assertEqual(meta["recipe"], row[0])
                    if model == "escrow":
                        self.assertEqual(meta["volume"], int(row[2]))


class StandbysGenerator(unittest.TestCase):
    def stub(self, directory, text):
        quint = Path(directory) / "bin" / "quint"
        quint.parent.mkdir()
        quint.write_text(text)
        quint.chmod(0o755)
        return quint

    def generate(self, directory, text, *args):
        self.stub(directory, text)
        return subprocess.run([sys.executable, str(ROOT / "quint/standbys_fixtures.py"), "--quint", "bin/quint",
                               "--output", "traces", *args], cwd=directory, capture_output=True, text=True,
                              check=False)

    def test_a_relative_quint_path_runs_from_the_callers_directory_and_writes_every_declared_trace(self):
        module = standbys_fixtures()
        with tempfile.TemporaryDirectory() as temporary:
            run = self.generate(temporary, QUINT_NAMED)
            self.assertEqual(run.returncode, 0, run.stderr)
            traces = Path(temporary) / "traces"
            written = {path.name.removesuffix(".itf.json"): path for path in traces.glob("*.itf.json")}
            declared = module.fixtures()
            self.assertEqual(set(written), set(declared))
            self.assertEqual({path.name for path in (ROOT / module.FIXTURES).glob("*.itf.json")},
                             {f"{name}.itf.json" for name in declared})
            for name, path in written.items():
                try:
                    recorded = json.loads(path.read_text())["#meta"]["standbys"]
                except (OSError, ValueError, KeyError) as error:
                    self.fail(f"{name}: the written trace is unreadable: {error}")
                self.assertEqual(recorded, {"model_sha256": recorded["model_sha256"], **declared[name][1]})

    def test_a_run_that_writes_no_trace_is_refused_and_leaves_an_older_fixture(self):
        module = standbys_fixtures()
        declared = module.fixtures()
        with tempfile.TemporaryDirectory() as temporary, \
                mock.patch.object(module, "fixtures", lambda: {"run_enrollOne": declared["run_enrollOne"]}):
            traces = Path(temporary) / "traces"
            traces.mkdir()
            older = traces / "run_enrollOne.itf.json"
            try:
                trace = json.loads((ROOT / module.FIXTURES / older.name).read_text())
            except (OSError, ValueError) as error:
                self.fail(f"{older.name}: the committed trace is unreadable: {error}")
            trace["#meta"]["older"] = True
            older.write_text(json.dumps(trace))
            kept = older.read_bytes()
            quint = self.stub(temporary, "#!/bin/sh\nexit 0\n")
            with self.assertRaisesRegex(ValueError, "run_enrollOne: Quint wrote no readable trace"):
                module.generate(str(quint), traces)
            self.assertEqual(older.read_bytes(), kept)

    def test_a_trace_whose_states_are_no_list_of_objects_is_refused(self):
        for states in ('{"rows":[%s]}', '[[%s]]'):
            text = QUINT_RUN.replace('"states":[%s]', f'"states":{states}')
            self.assertNotEqual(text, QUINT_RUN)
            with self.subTest(states=states), tempfile.TemporaryDirectory() as temporary:
                run = self.generate(temporary, text, "--jobs", "1")
                self.assertNotEqual(run.returncode, 0)
                self.assertIn("the states are not a list of objects", run.stderr)

    def test_traces_with_equal_states_are_refused(self):
        with tempfile.TemporaryDirectory() as temporary:
            run = self.generate(temporary, QUINT_RUN)
            self.assertNotEqual(run.returncode, 0)
            self.assertIn("its states equal those of", run.stderr)

    def test_a_model_copy_that_differs_from_the_recorded_digest_is_refused(self):
        module = standbys_fixtures()
        inputs = module.standbys_check.inputs

        def edited(case, source):
            texts = inputs(case, source)
            return {**texts, "standbys.qnt": texts["standbys.qnt"] + "\n"}

        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module.standbys_check, "inputs", edited):
            quint = self.stub(temporary, QUINT_NAMED)
            with self.assertRaisesRegex(ValueError, "the model copy differs"):
                module.generate(str(quint), Path(temporary) / "traces")

    def test_a_row_that_names_a_second_instance_is_refused_by_the_generator_and_the_checker(self):
        module = standbys_fixtures()
        for table, row in (("RUNS", ([], "true", {}, {}, {})), ("RECIPES", ([], "true", {}, {}))):
            with self.subTest(table=table), mock.patch.dict(getattr(module.standbys_check, table), {"twice": row}):
                with self.assertRaisesRegex(ValueError, "name more than one instance"):
                    module.directed()
                with self.assertRaisesRegex(ValueError, "name more than one instance"):
                    list(module.standbys_check.cases(check.Case))

    def test_a_zero_timeout_leaves_the_bound_to_the_caller(self):
        module = standbys_fixtures()
        bounds = []

        def quint(argv, timeout, **_):
            bounds.append(timeout)
            out = Path(argv[argv.index("--out-itf") + 1])
            states = [{"n": out.parent.name}] * (int(argv[argv.index("--max-steps") + 1]) + 1)
            out.write_text(json.dumps({"#meta": {"format": "ITF"}, "states": states}))

        for timeout, bound in ((None, None), (module.TIMEOUT, module.TIMEOUT)):
            bounds.clear()
            with self.subTest(timeout=timeout), tempfile.TemporaryDirectory() as temporary, \
                    mock.patch.object(module.subprocess, "run", quint):
                module.generate(sys.executable, Path(temporary) / "traces", 4, timeout)
                self.assertEqual(set(bounds), {bound})

    def test_a_directed_trace_steps_its_recipe_and_a_seeded_trace_the_models_step(self):
        module = standbys_fixtures()
        declared = module.fixtures()
        two = {name: declared[name] for name in ("run_enrollOne", "step_5b00")}
        steps = {}

        def quint(argv, cwd, **_):
            steps[Path(cwd).name] = argv[argv.index("--step") + 1] if "--step" in argv else None
            out = Path(argv[argv.index("--out-itf") + 1])
            states = [{"n": out.parent.name}] * (int(argv[argv.index("--max-steps") + 1]) + 1)
            out.write_text(json.dumps({"#meta": {"format": "ITF"}, "states": states}))

        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module, "fixtures", lambda: two), \
                mock.patch.object(module.subprocess, "run", quint):
            module.generate(sys.executable, Path(temporary) / "traces")
        self.assertEqual(steps, {"run_enrollOne": "recipe", "step_5b00": None})

    def test_a_trace_that_stops_before_its_final_action_or_names_no_format_is_refused(self):
        short = QUINT_NAMED.replace('states=$one', 'states=$one; steps=$((steps - 1))')
        formatless = QUINT_NAMED.replace('"format":"ITF"', '"format":1')
        for text, refusal in ((short, "the trace stopped before its final action"),
                              (formatless, "the ITF format is not a string")):
            with self.subTest(refusal=refusal), tempfile.TemporaryDirectory() as temporary:
                run = self.generate(temporary, text, "--jobs", "1")
                self.assertNotEqual(run.returncode, 0)
                self.assertIn(refusal, run.stderr)

    def test_a_quint_path_resolves_from_the_callers_directory_and_an_unknown_name_is_refused(self):
        module = standbys_fixtures()
        declared = module.fixtures()
        with tempfile.TemporaryDirectory() as temporary, \
                mock.patch.object(module, "fixtures", lambda: {"run_enrollOne": declared["run_enrollOne"]}):
            quint = self.stub(temporary, QUINT_NAMED)
            cwd = os.getcwd()
            os.chdir(temporary)
            try:
                self.assertEqual(module.executable("bin/quint"), str(quint.resolve()))
                with self.assertRaisesRegex(ValueError, "no-such-quint: no executable of that name on PATH"):
                    module.generate("no-such-quint", Path(temporary) / "traces")
            finally:
                os.chdir(cwd)


def loss_fixtures():
    spec = importlib.util.spec_from_file_location("loss_fixtures", ROOT / "quint/loss_fixtures.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def loss_state(ev, procs=None, shards=None, vrecs=None):
    """A loss model state as `loss_fixtures.plain` returns it, holding the fields `left_out` reads."""
    idle = {"op": "idle", "pc": "", "vol": 0, "shard": 0, "rc": {"vol": 0}, "dver": 0}
    held = {p: {**idle, **(procs or {}).get(p, {})} for p in (0, 1, 2)}
    rows = {1: {"ver": 1, "spare": 0}, 2: {"ver": 1, "spare": 0}, **(shards or {})}
    volumes = {1: {"state": 1}, 2: {"state": 2}, 3: {"state": 1}, **(vrecs or {})}
    event = {"proc": 0, "act": "", "op": "", "pc": "", "res": "", "shard": 1, **ev}
    return {"lossCase::loss::st": {"ev": event, "procs": held, "shards": rows, "vrecs": volumes}}


class LossGenerator(unittest.TestCase):
    def stub(self, directory, text):
        quint = Path(directory) / "bin" / "quint"
        quint.parent.mkdir()
        quint.write_text(text)
        quint.chmod(0o755)
        return quint

    def test_the_committed_traces_are_the_declared_ones_and_hold_no_left_out_interleaving(self):
        module = loss_fixtures()
        directory = ROOT / module.FIXTURES
        self.assertEqual({path.name for path in directory.glob("*.itf.json")},
                         {f"{name}.itf.json" for name in module.fixtures()})
        for path in sorted(directory.glob("*.itf.json")):
            with self.subTest(trace=path.name):
                states = [module.plain(state) for state in json.loads(path.read_text())["states"]]
                self.assertIsNone(module.left_out(states))

    def test_each_left_out_interleaving_is_named_and_its_neighbour_is_kept(self):
        module = loss_fixtures()
        start = loss_state({})
        abandoning = {2: {"op": "abandon", "vol": 3, "shard": 1, "pc": "retire"}}
        flip_begins = {"proc": 1, "act": "begin", "op": "flip", "pc": "shard"}
        flipping = {1: {"op": "flip", "vol": 3, "shard": 1, "pc": "shard"}}
        recorded = loss_state({"proc": 1, "act": "write", "op": "create", "pc": "record", "res": "record"})
        recording = loss_state({}, procs={1: {"op": "create", "vol": 3, "shard": 1, "pc": "record"}})
        provision_read = {"proc": 2, "act": "read", "op": "create", "pc": "provRead"}
        provisioning = {2: {"op": "create", "vol": 3, "shard": 1, "pc": "provRead"}}
        named = loss_state({"proc": 1, "act": "read", "op": "abandon", "pc": "named"},
                           procs={1: {"op": "abandon", "vol": 3, "shard": 1, "pc": "retire"}})
        naming = loss_state({}, procs={1: {"op": "abandon", "vol": 3, "shard": 1, "pc": "named"}})
        retired = {"proc": 1, "act": "write", "op": "abandon", "pc": "retire", "res": "ok"}
        retiring = {1: {"op": "abandon", "vol": 3, "shard": 1, "pc": "retire"}}
        volume_read = {"proc": 1, "act": "read", "op": "abandon", "pc": "volume"}
        reading = {1: {"op": "abandon", "vol": 3, "shard": 1, "pc": "volume"}}
        spare = {"proc": 2, "act": "write", "op": "flip", "pc": "spare", "res": "ok"}
        retires = loss_state({"proc": 2, "act": "write", "op": "abandon", "pc": "retire", "res": "ok"},
                             procs={2: {**abandoning[2], "pc": "raise"}})
        crashes = loss_state({"proc": 2, "act": "crash", "op": "abandon", "pc": "retire", "res": "crash"})
        refuses = loss_state({"proc": 2, "act": "write", "op": "abandon", "pc": "retire", "res": "condition"})
        lost_reply = {"proc": 2, "act": "unknown", "op": "abandon", "pc": "retire", "res": "unknown"}
        lost = loss_state(lost_reply, vrecs={3: {"state": 3}})
        stale = loss_state(lost_reply)
        named_abandon = {2: {**abandoning[2], "pc": "named"}}
        creating = {1: {"op": "create", "vol": 0, "shard": 1, "pc": "shard", "rc": {"vol": 3}}}
        found = {"proc": 1, "act": "read", "op": "create", "pc": "shard", "res": "created"}
        rereading = {1: {"op": "create", "vol": 3, "shard": 1, "pc": "reread"}}
        reread = {"proc": 1, "act": "read", "op": "create", "pc": "reread", "res": "created"}
        rows = (
            ("precedes the retirement write of process 2",
             [loss_state({}, procs=abandoning), loss_state(flip_begins, procs={**abandoning, **flipping}), retires],
             [loss_state({}, procs=abandoning), loss_state(flip_begins, procs={**abandoning, **flipping}), crashes]),
            ("precedes the retirement write of process 2",
             [loss_state({}, procs=abandoning), loss_state(flip_begins, procs={**abandoning, **flipping}), lost],
             [loss_state({}, procs=abandoning), loss_state(flip_begins, procs={**abandoning, **flipping}), refuses]),
            ("precedes the retirement write of process 2",
             [loss_state({}, procs=abandoning), loss_state(flip_begins, procs={**abandoning, **flipping}), lost],
             [loss_state({}, procs=abandoning), loss_state(flip_begins, procs={**abandoning, **flipping}), stale]),
            ("precedes the retirement write of process 2",
             [loss_state({}, procs=abandoning), loss_state(flip_begins, procs={**abandoning, **flipping}), retires],
             [loss_state({}, procs={2: {**abandoning[2], "pc": "current"}}),
              loss_state(flip_begins, procs={2: {**abandoning[2], "pc": "current"}, **flipping})]),
            ("precedes the retirement write of process 2",
             [loss_state({}, procs={**creating, **named_abandon}), loss_state(found, procs=named_abandon), retires],
             [loss_state({}, procs={**creating, **named_abandon}), loss_state(found, procs=named_abandon), crashes]),
            ("precedes the retirement write of process 2",
             [loss_state({}, procs={**rereading, **abandoning}), loss_state(reread, procs=abandoning), retires],
             [loss_state({}, procs={**rereading, **abandoning}), loss_state(reread, procs=abandoning), crashes]),
            ("a provision read of volume 3",
             [recording, recorded, loss_state({}, procs=provisioning), loss_state(provision_read)],
             [recording, recorded, loss_state({}, procs=provisioning, vrecs={3: {"state": 3}}),
              loss_state(provision_read, vrecs={3: {"state": 3}})]),
            ("a shard write precedes the settling write of process 1",
             [naming, named, loss_state({}, procs=retiring, shards={1: {"ver": 2, "spare": 0}}), loss_state(retired)],
             [naming, named, loss_state({}, procs=retiring), loss_state(retired)]),
            ("clears the spare it retired",
             [loss_state({}, procs=reading, shards={1: {"ver": 2, "spare": 3}}, vrecs={3: {"state": 3}}),
              loss_state(volume_read, vrecs={3: {"state": 3}})],
             [loss_state({}, procs=reading, vrecs={3: {"state": 3}}), loss_state(volume_read, vrecs={3: {"state": 3}})]),
            ("precedes a shard write of process 2",
             [naming, named, loss_state({}, procs={**retiring, 2: {"op": "flip", "vol": 3, "shard": 1, "pc": "spare"}}),
              loss_state(retired, procs={2: {"op": "flip", "vol": 3, "shard": 1, "pc": "spare"}}),
              loss_state(spare, procs={2: {"op": "flip", "vol": 3, "shard": 1, "pc": "reread"}})],
             [naming, named, loss_state({}, procs={**retiring, 2: {"op": "flip", "vol": 3, "shard": 1, "pc": "reread"}}),
              loss_state(retired, procs={2: {"op": "flip", "vol": 3, "shard": 1, "pc": "reread"}}),
              loss_state({"proc": 2, "act": "read", "op": "flip", "pc": "reread"},
                         procs={2: {"op": "flip", "vol": 3, "shard": 1, "pc": "unused"}})]),
        )
        other = {2: {"op": "abandon", "vol": 3, "shard": 1, "pc": "volume"}}
        other_read = {"proc": 2, "act": "read", "op": "abandon", "pc": "volume"}
        rows += (
            ("a shard write precedes the settling write of process 1",
             [naming, named, loss_state({}, procs={**retiring, **other}, vrecs={3: {"state": 3}}),
              loss_state(other_read, procs=retiring, vrecs={3: {"state": 3}}), loss_state(retired)],
             [naming, named, loss_state({}, procs={**retiring, **other}, vrecs={3: {"state": 3}}),
              loss_state({"proc": 2, "act": "crash", "op": "abandon", "pc": "volume"}, procs=retiring,
                         vrecs={3: {"state": 3}}), loss_state(retired)]),
            ("precedes a shard write of process 2",
             [naming, named, loss_state({}, procs={**retiring, 2: {"op": "flip", "vol": 3, "shard": 1, "pc": "volume"}}),
              loss_state(retired, procs={2: {"op": "flip", "vol": 3, "shard": 1, "pc": "volume"}}),
              loss_state({"proc": 2, "act": "write", "op": "flip", "pc": "flip", "res": "flip"})],
             [naming, named, loss_state({}, procs={**retiring, 2: {"op": "flip", "vol": 3, "shard": 1, "pc": "volume"}}),
              loss_state(retired, procs={2: {"op": "flip", "vol": 3, "shard": 1, "pc": "volume"}}),
              loss_state({"proc": 2, "act": "read", "op": "flip", "pc": "reread"},
                         procs={2: {"op": "flip", "vol": 3, "shard": 1, "pc": "unused"}}),
              loss_state({"proc": 2, "act": "write", "op": "flip", "pc": "flip", "res": "flip"})]),
        )
        # The operator's typed flip under shard 2 attaches volume 1, shard 1's first volume, while reconciler 2's flip
        # of shard 1 holds its read of that volume and owes it the naming write.
        typed_begins = {"proc": 0, "act": "typed", "op": "flip", "pc": "shard", "shard": 2}
        typing = {0: {"op": "flip", "vol": 1, "shard": 2, "pc": "shard"}}
        fencing = {2: {"op": "flip", "vol": 3, "shard": 1, "pc": "fence", "dver": 1}}
        displacing = {2: {**fencing[2], "pc": "displace"}}
        attached = [loss_state({}, procs=fencing), loss_state(typed_begins, procs={**fencing, **typing})]
        names = {"proc": 2, "act": "write", "op": "flip", "pc": "displace"}
        named_first = {1: {"state": 2}}
        rows += (
            ("the attach of volume 1 precedes the naming write of process 2",
             [*attached, loss_state({**names, "res": "ok"}, procs={2: {**fencing[2], "pc": "recheck"}}, vrecs=named_first)],
             [*attached, loss_state({**names, "res": "condition"})]),
            ("the attach of volume 1 precedes the naming write of process 2",
             [*attached, loss_state({**names, "act": "unknown", "res": "unknown"}, vrecs=named_first)],
             [*attached, loss_state({**names, "act": "unknown", "res": "unknown"})]),
            ("the attach of volume 1 precedes the naming write of process 2",
             [loss_state({}, procs=displacing), loss_state(typed_begins, procs={**displacing, **typing}),
              loss_state({**names, "res": "ok"}, vrecs=named_first)],
             [loss_state({}, procs=displacing), loss_state(typed_begins, procs={**displacing, **typing}),
              loss_state({"proc": 2, "act": "crash", "op": "flip", "pc": "displace", "res": "crash"})]),
        )
        # The flip owes the volume it displaces no write, or is a flip of the other shard, or the volume's record no
        # longer reads provisioned, so the typed flip writes no attach: each trace is kept.
        unowed = {2: {**fencing[2], "dver": 0}}
        elsewhere = {2: {**fencing[2], "shard": 2}}
        landed = loss_state({**names, "res": "ok"}, vrecs=named_first)
        for kept in (
                [loss_state({}, procs=unowed), loss_state(typed_begins, procs={**unowed, **typing}), landed],
                [loss_state({}, procs=elsewhere), loss_state(typed_begins, procs={**elsewhere, **typing}), landed],
                [loss_state({}, procs=fencing, vrecs=named_first),
                 loss_state(typed_begins, procs={**fencing, **typing}, vrecs=named_first), landed]):
            with self.subTest(kept=kept[0]["lossCase::loss::st"]["procs"][2]):
                self.assertIsNone(module.left_out([start, *kept]))
        for reason, refused, kept in rows:
            with self.subTest(reason=reason):
                self.assertIn(reason, module.left_out([start, *refused]) or "")
                self.assertIsNone(module.left_out([start, *kept]))

    def test_a_relative_quint_path_runs_from_the_callers_directory_and_writes_every_declared_trace(self):
        module = loss_fixtures()
        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module, "left_out", lambda states: None):
            quint = self.stub(temporary, QUINT_NAMED)
            traces = Path(temporary) / "traces"
            cwd = os.getcwd()
            os.chdir(temporary)
            try:
                module.generate("bin/quint", traces, 4)
            finally:
                os.chdir(cwd)
            written = {path.name.removesuffix(".itf.json"): path for path in traces.glob("*.itf.json")}
            declared = module.fixtures()
            self.assertEqual(set(written), set(declared))
            for name, path in written.items():
                recorded = json.loads(path.read_text())["#meta"]["loss"]
                self.assertEqual(recorded, {"model_sha256": recorded["model_sha256"], **declared[name][1]})
            self.assertTrue(quint.exists())

    def test_a_trace_the_replay_leaves_out_is_refused(self):
        module = loss_fixtures()
        declared = module.fixtures()
        with tempfile.TemporaryDirectory() as temporary, \
                mock.patch.object(module, "fixtures", lambda: {"run_retirement": declared["run_retirement"]}), \
                mock.patch.object(module, "left_out", lambda states: "state 1: a reason"):
            quint = self.stub(temporary, QUINT_NAMED)
            with self.assertRaisesRegex(ValueError, "run_retirement: the replay leaves this trace out: state 1"):
                module.generate(str(quint), Path(temporary) / "traces")

    def test_a_trace_that_holds_no_loss_state_is_refused(self):
        module = loss_fixtures()
        declared = module.fixtures()
        with tempfile.TemporaryDirectory() as temporary, \
                mock.patch.object(module, "fixtures", lambda: {"run_retirement": declared["run_retirement"]}):
            quint = self.stub(temporary, QUINT_NAMED)
            with self.assertRaisesRegex(ValueError, "run_retirement: the trace holds no loss state"):
                module.generate(str(quint), Path(temporary) / "traces")

    def test_traces_with_equal_states_are_refused_and_none_is_written(self):
        module = loss_fixtures()
        declared = module.fixtures()
        equal = {name: declared[name] for name in ("step_init_7900", "step_init_7901")}
        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module, "left_out", lambda states: None), \
                mock.patch.object(module, "fixtures", lambda: equal):
            quint = self.stub(temporary, QUINT_RUN)
            traces = Path(temporary) / "traces"
            with self.assertRaisesRegex(ValueError, "its states equal those of"):
                module.generate(str(quint), traces, 4)
            self.assertEqual(list(traces.glob("*.itf.json")), [])

    def written_by(self, directory, states):
        """A Quint stub that writes `states(steps)`, the JSON text of the states of a run of `steps` steps."""
        return self.stub(directory, f"""#!{sys.executable}
import json, sys
steps = int(sys.argv[sys.argv.index("--max-steps") + 1])
with open(sys.argv[sys.argv.index("--out-itf") + 1], "w") as out:
    out.write('{{"#meta": {{"format": "ITF"}}, "states": ' + ({states}) + '}}')
""")

    def assert_refused(self, quint_text, message):
        module = loss_fixtures()
        declared = module.fixtures()
        with tempfile.TemporaryDirectory() as temporary, \
                mock.patch.object(module, "fixtures", lambda: {"run_retirement": declared["run_retirement"]}):
            quint = self.written_by(temporary, quint_text) if quint_text.startswith("json") else \
                self.stub(temporary, quint_text)
            traces = Path(temporary) / "traces"
            with self.assertRaisesRegex(ValueError, f"run_retirement: .*{message}"):
                module.generate(str(quint), traces)
            self.assertEqual(list(traces.glob("*.itf.json")), [])

    def test_a_run_that_writes_no_readable_trace_is_refused(self):
        self.assert_refused("#!/bin/sh\nexit 0\n", "Quint wrote no readable trace")
        self.assert_refused('json.dumps("x" * (steps + 1))', "the states are not a list of objects")
        self.assert_refused('json.dumps([{}] * steps + ["x"])', "the states are not a list of objects")
        self.assert_refused("json.dumps([{}] * steps)", "the trace stopped before its final action")
        self.assert_refused(QUINT_NAMED.replace('"format":"ITF"', '"format":1'), "the ITF format is not a string")

    def test_a_quint_path_resolves_from_the_callers_directory_and_an_unknown_name_is_refused(self):
        module = loss_fixtures()
        with tempfile.TemporaryDirectory() as temporary:
            quint = self.stub(temporary, QUINT_NAMED)
            cwd = os.getcwd()
            os.chdir(temporary)
            try:
                self.assertEqual(module.executable("bin/quint"), str(quint.resolve()))
                with self.assertRaisesRegex(ValueError, "no-such-quint: no executable of that name on PATH"):
                    module.generate("no-such-quint", Path(temporary) / "traces")
            finally:
                os.chdir(cwd)

    def test_a_malformed_integer_or_map_row_is_refused_as_no_loss_state(self):
        for state in ({"x": {"#bigint": "x"}}, {"x": {"#map": [[{"#bigint": "1"}]]}}):
            with self.subTest(state=state):
                self.assert_refused(f"json.dumps([{state!r}] * (steps + 1))", "the trace holds no loss state")

    def test_an_output_directory_that_holds_an_entry_is_refused_before_any_run(self):
        module = loss_fixtures()
        with tempfile.TemporaryDirectory() as temporary:
            ran = Path(temporary) / "ran"
            quint = self.stub(temporary, f"#!/bin/sh\ntouch {ran}\n")
            traces = Path(temporary) / "traces"
            traces.mkdir()
            sentinel = traces / "run_retirement.itf.json"
            sentinel.write_bytes(b"sentinel")
            with self.assertRaisesRegex(ValueError, "the output directory holds entries"):
                module.generate(str(quint), traces)
            self.assertEqual(sentinel.read_bytes(), b"sentinel")
            self.assertEqual([path.name for path in traces.iterdir()], [sentinel.name])
            self.assertFalse(ran.exists())

    def test_a_bare_quint_name_found_through_a_relative_path_entry_runs_in_each_trace_directory(self):
        module = loss_fixtures()
        declared = module.fixtures()
        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module, "left_out", lambda states: None), \
                mock.patch.object(module, "fixtures", lambda: {"run_retirement": declared["run_retirement"]}), \
                mock.patch.dict(os.environ, {"PATH": "bin" + os.pathsep + os.environ.get("PATH", "")}):
            self.stub(temporary, QUINT_NAMED)
            cwd = os.getcwd()
            os.chdir(temporary)
            try:
                module.generate("quint", Path("traces"))
            finally:
                os.chdir(cwd)
            self.assertTrue((Path(temporary) / "traces" / "run_retirement.itf.json").exists())

    def test_the_command_line_passes_a_zero_timeout_as_no_bound_and_writes_a_relative_output(self):
        module = loss_fixtures()
        declared = module.fixtures()
        two = {name: declared[name] for name in ("run_retirement", "step_racing_7900")}
        bounds = []

        def quint(argv, timeout, cwd, **_):
            bounds.append(timeout)
            out = Path(argv[argv.index("--out-itf") + 1])
            states = [{"n": out.parent.name}] * (int(argv[argv.index("--max-steps") + 1]) + 1)
            out.write_text(json.dumps({"#meta": {"format": "ITF"}, "states": states}))

        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module.subprocess, "run", quint), \
                mock.patch.object(module, "left_out", lambda states: None), \
                mock.patch.object(module, "fixtures", lambda: two):
            cwd = os.getcwd()
            os.chdir(temporary)
            try:
                module.main(["--quint", sys.executable, "--output", "traces", "--timeout", "0", "--jobs", "2"])
            finally:
                os.chdir(cwd)
            self.assertEqual(bounds, [None, None])
            self.assertEqual({path.name for path in (Path(temporary) / "traces").glob("*.itf.json")},
                             {f"{name}.itf.json" for name in two})

    def test_a_model_copy_that_differs_from_the_recorded_digest_is_refused(self):
        module = loss_fixtures()
        inputs = module.loss_check.inputs

        def edited(case, source):
            texts = inputs(case, source)
            return {**texts, "loss.qnt": texts["loss.qnt"] + "\n"}

        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module.loss_check, "inputs", edited):
            quint = self.stub(temporary, QUINT_NAMED)
            with self.assertRaisesRegex(ValueError, "the model copy differs"):
                module.generate(str(quint), Path(temporary) / "traces")

    def test_a_seeded_trace_steps_its_root_and_a_zero_timeout_leaves_the_bound_to_the_caller(self):
        module = loss_fixtures()
        calls = []

        def quint(argv, timeout, cwd, **_):
            calls.append((timeout, argv[argv.index("--step") + 1] if "--step" in argv else None,
                          (Path(cwd) / "case.qnt").read_text()))
            out = Path(argv[argv.index("--out-itf") + 1])
            states = [{"n": out.parent.name}] * (int(argv[argv.index("--max-steps") + 1]) + 1)
            out.write_text(json.dumps({"#meta": {"format": "ITF"}, "states": states}))

        for timeout in (None, module.TIMEOUT):
            calls.clear()
            with self.subTest(timeout=timeout), tempfile.TemporaryDirectory() as temporary, \
                    mock.patch.object(module.subprocess, "run", quint), \
                    mock.patch.object(module, "left_out", lambda states: None):
                module.generate(sys.executable, Path(temporary) / "traces", 4, timeout)
                self.assertEqual({bound for bound, _, _ in calls}, {timeout})
                self.assertEqual({step for _, step, _ in calls}, {"recipe", "rooted"})
                self.assertTrue(all("action rooted" in text for _, step, text in calls if step == "rooted"))


class StandbysSlicerChecks(unittest.TestCase):
    """The standbys slicer keeps a definition's dependencies, refuses a name defined twice, whatever the kinds, a
    mutation that changes no item of the case's instance, a mutation that a later mutation needs and a line outside
    every item's body, a line after an item's closing brace and a closing brace of an item that holds no open brace
    included, a line that closes a brace its item does not hold open and an item that ends with a brace open, a brace
    inside a string or a comment counting as none, and a string or a block comment that has no end or that continues
    onto a nonblank line not indented past two spaces; a case that names its step enters by that step alone; and the
    tenure typecheck reads the whole model."""

    @staticmethod
    def model(*lines):
        return "module stray {\n" + "".join(f"{line}\n" for line in lines) + "}\n"

    def test_a_definition_keeps_what_it_names_and_a_type_keeps_no_definition(self):
        text = self.model("  pure def x(): int = helper()", "  type t = int", "  pure def helper(): int = 1",
                          "  pure def unused(): int = 2")
        kept = check.standbys_checks.prune(text, {"x"}, "stray")
        self.assertIn("  pure def helper(): int = 1\n", kept)
        self.assertIn("  type t = int\n", kept)
        self.assertNotIn("unused", kept)

    def test_a_name_defined_twice_refuses(self):
        for name, lines in (("constant and value", ("  const x: int", "  val x = 1")),
                            ("two types", ("  type x = int", "  type x = str")),
                            ("type and definition", ("  type x = int", "  pure def x(): int = 1"))):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, r"stray: .*defines \['x'\] more than once"):
                check.standbys_checks.prune(self.model(*lines, "  val safety = true"), {"safety"}, "stray")

    def test_a_mutation_of_a_definition_that_only_a_type_of_its_name_would_keep_refuses(self):
        model = self.model("  type x = int", "  pure def x(): int = 1", "  val safety = true", "  action init = true",
                           "  action step = true")
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory)
            (source / "standbys.qnt").write_text(model)
            case = check.Case("stray", command="tlc", invariant="safety", family="standbys",
                              mutations=[("def x(): int = 1", "def x(): int = 2")])
            with self.assertRaisesRegex(ValueError, r"stray: .*defines \['x'\] more than once"):
                check.inputs(case, source)

    def test_a_mutation_that_changes_no_item_of_the_instance_refuses(self):
        mutant = CASES["standbys-mutant-admit-ignores-cap"]
        self.assertIn("  pure def admit(", check.inputs(mutant, ROOT / "quint")["standbys.qnt"])
        pruned = ("r.e + 1 < EMAX, targetReady,", "r.e < EMAX, targetReady,")
        self.assertEqual((ROOT / "quint/standbys.qnt").read_text().count(pruned[0]), 1)
        for at, mutations in ((2, [*mutant.mutations, pruned]), (1, [pruned])):
            case = dataclasses.replace(mutant, mutations=mutations)
            with self.subTest(mutations=len(mutations)), \
                    self.assertRaisesRegex(ValueError, f"mutation {at} changes no item of the case's instance"):
                check.inputs(case, ROOT / "quint")

    def test_a_mutation_that_a_later_mutation_needs_refuses(self):
        model = self.model("  const N: int", "  pure def used(): int = 1", "  pure def unused(): int = 1",
                           "  val safety = used() > 0", "  action init = true", "  action step = true")
        restored = [("def used(): int = 1", "def used(): int = 5"), ("def used(): int = 5", "def used(): int = 1")]
        unique = [("pure def unused(): int = 1", "pure def unused(): int = 2"), ("int = 1", "int = 3")]
        chained = [("def used(): int = 1", "def used(): int = 5"), ("int = 5", "int = 6")]
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory)
            (source / "standbys.qnt").write_text(model)
            for name, mutations in (("a value changed and put back", restored),
                                    ("a pruned edit that makes the next target unique", unique),
                                    ("a target the first replacement wrote", chained)):
                case = check.Case("stray", command="tlc", invariant="safety", family="standbys", mutations=mutations)
                with self.subTest(name=name), self.assertRaisesRegex(
                        ValueError, "stray: mutation 1 cannot be left out: a later mutation needs it"):
                    check.inputs(case, source)
            alone = check.Case("stray", command="tlc", invariant="safety", family="standbys", mutations=chained[:1])
            self.assertIn("  pure def used(): int = 5\n", check.inputs(alone, source)["standbys.qnt"])

    def test_a_line_outside_every_items_body_refuses(self):
        for name, lines in (("unindented", ("x = 1",)), ("one space", (" x = 1",)),
                            ("closing brace after a doc comment", ("  /// A note.", "  }")),
                            ("body line after a doc comment", ("  /// A note.", "    + 1"))):
            text = self.model("  const N: int", "  pure def a(): int = 1", *lines, "  pure def b(): int = 2")
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "stray: .*outside every item's body"):
                check.standbys_checks.prune(text, {"b"}, "stray")
        text = self.model("  const N: int", "  pure def a(): int = {", "    1", "  }", "", "  pure def b(): int = 2")
        self.assertIn("    1\n  }\n", check.standbys_checks.prune(text, {"a"}, "stray"))

    def test_a_line_after_an_items_closing_brace_refuses(self):
        for name, lines in (("indented line", ("    bad",)), ("indented line after a blank line", ("", "    bad")),
                            ("second closing brace", ("  }",))):
            text = self.model("  const N: int", "  pure def a(): int = {", "    1", "  }", *lines,
                              "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), \
                        self.assertRaisesRegex(ValueError, "stray: .*outside every item's body"):
                    check.standbys_checks.prune(text, {keep}, "stray")
        text = self.model("  const N: int", "  pure def a(): int = 1", "    + 1", "  pure def b(): int = 2")
        self.assertIn("  pure def a(): int = 1\n    + 1\n", check.standbys_checks.prune(text, {"a"}, "stray"))

    def test_a_closing_brace_refuses_unless_its_item_holds_an_open_brace(self):
        for name, lines in (("unbraced item", ("  pure def a(): int = 1", "  }")),
                            ("braces that close on the opening line", ("  action a = all { true }", "  }")),
                            ("brace that closes on a body line", ("  action a = all {", "    true }", "  }")),
                            ("closed body that holds a second open brace",
                             ("  pure def a(): int = {", "    {", "  }", "  }"))):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), \
                        self.assertRaisesRegex(ValueError, r"stray: .*outside every item's body: '  }'"):
                    check.standbys_checks.prune(text, {keep}, "stray")
        for name, lines, line in (("body line of an unbraced item", ("  pure def a(): int = 1", "    }"), "    }"),
                                  ("closing line that closes two braces", ("  action a = all {", "  }}"), "  }}"),
                                  ("body line that closes a brace and opens one",
                                   ("  pure def a(): int = 1", "    } {", "  }"), "    } {"),
                                  ("opening line", ("  pure def a(): int = 1 }",), "  pure def a(): int = 1 }")):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, "stray: .*closes a brace its item does not hold open: " + re.escape(repr(line))):
                    check.standbys_checks.prune(text, {keep}, "stray")
        for name, lines, item in (("item that the next item follows",
                                   ("  pure def a(): int = {", "    {", "  }", "  pure def d(): int = 3"), "a"),
                                  ("item that a doc comment follows",
                                   ("  pure def a(): int = {", "    1", "  /// A note.", "  }"), "a"),
                                  ("item that an unbraced item and a closing brace follow",
                                   ("  pure def c(): int = {", "    1", "  pure def a(): int = 2", "  }"), "c"),
                                  ("last item", ("  pure def a(): int = {", "    1"), "a")):
            text = self.model("  const N: int", "  pure def b(): int = 2", *lines)
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, f"stray: .*holds an item that ends with a brace open: '{item}'"):
                    check.standbys_checks.prune(text, {keep}, "stray")
        for name, lines in (("brace on the opening line", ("  action a = all {true,", "    true,", "  }")),
                            ("closing brace in a string", ("  pure def a(): str = {", '    "}"', "  }")),
                            ("opening brace in a string", ("  pure def a(): str = {", '    "{"', "  }")),
                            ("closing brace in a comment", ("  pure def a(): int = {", "    // }", "    1", "  }")),
                            ("opening brace in a comment", ("  pure def a(): int = {", "    // {", "    1", "  }")),
                            ("brace in a two-line string", ("  pure def a(): str = {", '    "a', '    }"', "  }")),
                            ("braces in a comment over two lines",
                             ("  pure def a(): int = {", "    /* }", "    } */", "    1", "  }")),
                            ("braces in a comment over a blank line",
                             ("  pure def a(): int = {", "    /* }", "", "    } */", "    1", "  }")),
                            ("brace in a string from the opening line into the body",
                             ('  pure def a(): str = "{', '    }"')),
                            ("brace after a string that holds a comment's opening",
                             ('  pure def a(): str = if (N > 0) "//" else {', '    "/*"', "  }")),
                            ("brace in a string after a comment that holds a quote",
                             ("  pure def a(): str = {", '    // A " mark and {.', '    "}"', "  }"))):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            with self.subTest(name=name):
                self.assertIn("".join(f"{line}\n" for line in lines), check.standbys_checks.prune(text, {"a"}, "stray"))
                self.assertNotIn(lines[1], check.standbys_checks.prune(text, {"b"}, "stray"))

    def test_a_string_or_a_block_comment_refuses_without_an_end_or_across_a_line_outside_a_body(self):
        for name, lines, line in (("block comment with no end", ("  pure def a(): int = {", "    /* open", "  }"),
                                   "    /* open"),
                                  ("string with no end", ("  pure def a(): int = {", '    "open', "  }"),
                                   '    "open')):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, "stray: .*a string or a block comment that has no end: " + re.escape(repr(line))):
                    check.standbys_checks.prune(text, {keep}, "stray")
        for name, lines, line in (("string that ends in the next item's body",
                                   ('  pure def a(): str = "open', "  pure def b(): int = 1", '    } // "'),
                                   "  pure def b(): int = 1"),
                                  ("string that ends on a doc comment",
                                   ('  pure def a(): str = "open', '  /// Note " {', "  pure def b(): int = 2", "  }"),
                                   '  /// Note " {'),
                                  ("block comment that ends in the next item's body",
                                   ("  pure def a(): int = 1 /*", "  pure def b(): int = {", "    */"),
                                   "  pure def b(): int = {"),
                                  ("block comment that ends on a closing line",
                                   ("  pure def a(): int = {", "    1 /* one", "  } */ }", "  pure def b(): int = 2"),
                                   "  } */ }")):
            text = self.model("  const N: int", *lines)
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, "stray: .*a string or a block comment that continues onto a line not indented "
                                    "past two spaces: " + re.escape(repr(line))):
                    check.standbys_checks.prune(text, {keep}, "stray")
        text = "/* A note\nover two lines. */\n" + self.model("  const N: int", "  pure def a(): int = 1")
        with self.assertRaisesRegex(ValueError, "stray: .*a string or a block comment that continues onto a line not "
                                                r"indented past two spaces: 'over two lines\. \*/'"):
            check.standbys_checks.prune(text, {"a"}, "stray")

    def test_a_case_that_names_its_step_enters_by_that_step_alone(self):
        case = check.Case("stray", command="tlc", invariant="safety", family="standbys", step="tenureStep", extra="")
        names = check.standbys_checks.entries(case)
        self.assertLessEqual({"tenureStep", "safety", "init"}, names)
        self.assertNotIn("step", names)
        text = check.inputs(case, ROOT / "quint")["standbys.qnt"]
        self.assertIn("\n  action tenureStep = {\n", text)
        self.assertNotIn("\n  action step = ", text)

    def test_the_tenure_typecheck_reads_the_whole_model(self):
        typecheck = check.inputs(CASES["tenure-typecheck"], ROOT / "quint")
        self.assertEqual(typecheck["tenure.qnt"], (ROOT / "quint/tenure.qnt").read_text())


class TenureSlicerChecks(unittest.TestCase):
    """The tenure slicer keeps a definition's dependencies when a type shares its name, refuses a name that two types
    or two items of the value namespace define, and refuses a line outside every item's body, a line after an item's
    closing brace and a closing brace of an item that holds no open brace included, a line that closes a brace its
    item does not hold open and an item that ends with a brace open, a brace inside a string or a comment counting as
    none, and a string or a block comment that has no end or that continues onto a nonblank line not indented past two
    spaces."""

    @staticmethod
    def model(*lines):
        return "module stray {\n" + "".join(f"{line}\n" for line in lines) + "}\n"

    def test_a_definition_keeps_its_dependencies_when_a_type_shares_its_name(self):
        text = self.model("  pure def x(): int = helper()", "  type x = int", "  pure def helper(): int = 1",
                          "  pure def unused(): int = 2")
        kept = check.tenure_checks.prune(text, {"x"}, "stray")
        self.assertIn("  pure def helper(): int = 1\n", kept)
        self.assertIn("  type x = int\n", kept)
        self.assertNotIn("unused", kept)

    def test_a_name_defined_twice_in_one_namespace_refuses(self):
        for name, lines in (("constant and value", ("  const x: int", "  val x = 1")),
                            ("variable and definition", ("  var x: int", "  pure def x(): int = 1")),
                            ("two types", ("  type x = int", "  type x = str"))):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, r"stray: .*defines \['x'\] more than once"):
                check.tenure_checks.prune(self.model(*lines, "  val safety = true"), {"safety"}, "stray")

    def test_a_line_outside_every_items_body_refuses(self):
        for name, lines in (("unindented", ("x = 1",)), ("one space", (" x = 1",)),
                            ("closing brace after a doc comment", ("  /// A note.", "  }")),
                            ("body line after a doc comment", ("  /// A note.", "    + 1"))):
            text = self.model("  const N: int", "  pure def a(): int = 1", *lines, "  pure def b(): int = 2")
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "stray: .*outside every item's body"):
                check.tenure_checks.prune(text, {"b"}, "stray")
        text = self.model("  const N: int", "  pure def a(): int = {", "    1", "  }", "", "  pure def b(): int = 2")
        self.assertIn("    1\n  }\n", check.tenure_checks.prune(text, {"a"}, "stray"))

    def test_a_line_after_an_items_closing_brace_refuses(self):
        for name, lines in (("indented line", ("    bad",)), ("indented line after a blank line", ("", "    bad")),
                            ("second closing brace", ("  }",))):
            text = self.model("  const N: int", "  pure def a(): int = {", "    1", "  }", *lines,
                              "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), \
                        self.assertRaisesRegex(ValueError, "stray: .*outside every item's body"):
                    check.tenure_checks.prune(text, {keep}, "stray")
        text = self.model("  const N: int", "  pure def a(): int = 1", "    + 1", "  pure def b(): int = 2")
        self.assertIn("  pure def a(): int = 1\n    + 1\n", check.tenure_checks.prune(text, {"a"}, "stray"))

    def test_a_closing_brace_refuses_unless_its_item_holds_an_open_brace(self):
        for name, lines in (("unbraced item", ("  pure def a(): int = 1", "  }")),
                            ("braces that close on the opening line", ("  action a = all { true }", "  }")),
                            ("brace that closes on a body line", ("  action a = all {", "    true }", "  }")),
                            ("closed body that holds a second open brace",
                             ("  pure def a(): int = {", "    {", "  }", "  }"))):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), \
                        self.assertRaisesRegex(ValueError, r"stray: .*outside every item's body: '  }'"):
                    check.tenure_checks.prune(text, {keep}, "stray")
        for name, lines, line in (("body line of an unbraced item", ("  pure def a(): int = 1", "    }"), "    }"),
                                  ("closing line that closes two braces", ("  action a = all {", "  }}"), "  }}"),
                                  ("body line that closes a brace and opens one",
                                   ("  pure def a(): int = 1", "    } {", "  }"), "    } {"),
                                  ("opening line", ("  pure def a(): int = 1 }",), "  pure def a(): int = 1 }")):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, "stray: .*closes a brace its item does not hold open: " + re.escape(repr(line))):
                    check.tenure_checks.prune(text, {keep}, "stray")
        for name, lines, item in (("item that the next item follows",
                                   ("  pure def a(): int = {", "    {", "  }", "  pure def d(): int = 3"), "a"),
                                  ("item that a doc comment follows",
                                   ("  pure def a(): int = {", "    1", "  /// A note.", "  }"), "a"),
                                  ("item that an unbraced item and a closing brace follow",
                                   ("  pure def c(): int = {", "    1", "  pure def a(): int = 2", "  }"), "c"),
                                  ("last item", ("  pure def a(): int = {", "    1"), "a")):
            text = self.model("  const N: int", "  pure def b(): int = 2", *lines)
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, f"stray: .*holds an item that ends with a brace open: '{item}'"):
                    check.tenure_checks.prune(text, {keep}, "stray")
        for name, lines in (("brace on the opening line", ("  action a = all {true,", "    true,", "  }")),
                            ("closing brace in a string", ("  pure def a(): str = {", '    "}"', "  }")),
                            ("opening brace in a string", ("  pure def a(): str = {", '    "{"', "  }")),
                            ("closing brace in a comment", ("  pure def a(): int = {", "    // }", "    1", "  }")),
                            ("opening brace in a comment", ("  pure def a(): int = {", "    // {", "    1", "  }")),
                            ("brace in a two-line string", ("  pure def a(): str = {", '    "a', '    }"', "  }")),
                            ("braces in a comment over two lines",
                             ("  pure def a(): int = {", "    /* }", "    } */", "    1", "  }")),
                            ("braces in a comment over a blank line",
                             ("  pure def a(): int = {", "    /* }", "", "    } */", "    1", "  }")),
                            ("brace in a string from the opening line into the body",
                             ('  pure def a(): str = "{', '    }"')),
                            ("brace after a string that holds a comment's opening",
                             ('  pure def a(): str = if (N > 0) "//" else {', '    "/*"', "  }")),
                            ("brace in a string after a comment that holds a quote",
                             ("  pure def a(): str = {", '    // A " mark and {.', '    "}"', "  }"))):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            with self.subTest(name=name):
                self.assertIn("".join(f"{line}\n" for line in lines), check.tenure_checks.prune(text, {"a"}, "stray"))
                self.assertNotIn(lines[1], check.tenure_checks.prune(text, {"b"}, "stray"))

    def test_a_string_or_a_block_comment_refuses_without_an_end_or_across_a_line_outside_a_body(self):
        for name, lines, line in (("block comment with no end", ("  pure def a(): int = {", "    /* open", "  }"),
                                   "    /* open"),
                                  ("string with no end", ("  pure def a(): int = {", '    "open', "  }"),
                                   '    "open')):
            text = self.model("  const N: int", *lines, "  pure def b(): int = 2")
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, "stray: .*a string or a block comment that has no end: " + re.escape(repr(line))):
                    check.tenure_checks.prune(text, {keep}, "stray")
        for name, lines, line in (("string that ends in the next item's body",
                                   ('  pure def a(): str = "open', "  pure def b(): int = 1", '    } // "'),
                                   "  pure def b(): int = 1"),
                                  ("string that ends on a doc comment",
                                   ('  pure def a(): str = "open', '  /// Note " {', "  pure def b(): int = 2", "  }"),
                                   '  /// Note " {'),
                                  ("block comment that ends in the next item's body",
                                   ("  pure def a(): int = 1 /*", "  pure def b(): int = {", "    */"),
                                   "  pure def b(): int = {"),
                                  ("block comment that ends on a closing line",
                                   ("  pure def a(): int = {", "    1 /* one", "  } */ }", "  pure def b(): int = 2"),
                                   "  } */ }")):
            text = self.model("  const N: int", *lines)
            for keep in ("a", "b"):
                with self.subTest(name=name, keep=keep), self.assertRaisesRegex(
                        ValueError, "stray: .*a string or a block comment that continues onto a line not indented "
                                    "past two spaces: " + re.escape(repr(line))):
                    check.tenure_checks.prune(text, {keep}, "stray")
        text = "/* A note\nover two lines. */\n" + self.model("  const N: int", "  pure def a(): int = 1")
        with self.assertRaisesRegex(ValueError, "stray: .*a string or a block comment that continues onto a line not "
                                                r"indented past two spaces: 'over two lines\. \*/'"):
            check.tenure_checks.prune(text, {"a"}, "stray")

    def test_a_mutation_that_changes_no_item_of_the_instance_refuses(self):
        mutant = CASES["tenure-mutant-reclaim-poll-never-retires"]
        source = ROOT / "quint"
        self.assertIn("  action pollEntries = {", check.inputs(mutant, source)["tenure.qnt"])
        pruned = ('tick("standbyBind", 0)', 'tick("standbyBind", 1)')
        self.assertEqual((source / "tenure.qnt").read_text().count(pruned[0]), 1)
        self.assertNotIn("action standbyBind", check.inputs(mutant, source)["tenure.qnt"])
        root = CASES["tenure-reclaim-serving-h3"]
        identity = (check.tenure_checks.HOSTS_LINE, check.tenure_checks.HOSTS_LINE)
        for name, case, at in (("pruned item", dataclasses.replace(mutant, mutations=[*mutant.mutations, pruned]), 2),
                               ("pruned item alone", dataclasses.replace(mutant, mutations=[pruned]), 1),
                               ("identity", dataclasses.replace(root, mutations=[identity]), 1)):
            with self.subTest(name=name), \
                    self.assertRaisesRegex(ValueError, f"mutation {at} changes no item of the case's instance"):
                check.inputs(case, source)

    def test_a_mutation_that_a_later_mutation_needs_refuses(self):
        root = CASES["tenure-reclaim-serving-h3"]
        hosts, four = check.tenure_checks.hosts(4)
        self.assertEqual(root.mutations, [])
        poll = CASES["tenure-mutant-reclaim-poll-never-retires"].mutations[0]
        once = ("free' = Set(\"v3\", \"v4\"), nextId' = 1", "free' = Set(\"v3\", \"v5\"), nextId' = 1")
        twice = ("free' = Set(\"v3\", \"v4\")", "free' = Set(\"v3\", \"v6\")")
        model = (ROOT / "quint/tenure.qnt").read_text()
        self.assertEqual((model.count(once[0]), model.count(twice[0])), (1, 2))
        for name, mutations, at in (("a change put back", [(hosts, four), (four, hosts)], 1),
                                    ("a change of the changed text", [(hosts, four), ('"h4")', '"h4", "h5")')], 1),
                                    ("after an independent change", [poll, (hosts, four), (four, hosts)], 2),
                                    ("a change that makes the next target unique", [once, twice], 1)):
            with self.subTest(name=name), \
                    self.assertRaisesRegex(ValueError, f"mutation {at} cannot be left out: a later mutation needs it"):
                check.inputs(dataclasses.replace(root, mutations=mutations), ROOT / "quint")


def tenure_fixtures():
    spec = importlib.util.spec_from_file_location("tenure_fixtures", ROOT / "quint/tenure_fixtures.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class TenureGenerator(unittest.TestCase):
    def stub(self, directory, text):
        quint = Path(directory) / "bin" / "quint"
        quint.parent.mkdir()
        quint.write_text(text)
        quint.chmod(0o755)
        return quint

    def test_every_declared_trace_is_written_with_its_root_recipe_seed_and_steps(self):
        module = tenure_fixtures()
        with tempfile.TemporaryDirectory() as temporary:
            quint = self.stub(temporary, QUINT_NAMED)
            traces = Path(temporary) / "traces"
            module.generate(str(quint), traces)
            written = {path.name.removesuffix(".itf.json"): path for path in traces.glob("*.itf.json")}
            declared = module.fixtures()
            self.assertEqual(set(written), set(declared))
            self.assertEqual({path.name for path in (ROOT / module.FIXTURES).glob("*.itf.json")},
                             {f"{name}.itf.json" for name in declared})
            for name, path in written.items():
                recorded = json.loads(path.read_text())["#meta"]["tenure"]
                self.assertEqual(recorded, {"model_sha256": recorded["model_sha256"], **declared[name][1]})
                self.assertEqual(recorded["steps"], len(recorded["recipe"]))
                self.assertIn(recorded["root"], module.ROOTS)

    def test_each_trace_starts_at_its_root_and_steps_its_recipe(self):
        module = tenure_fixtures()
        ran = {}

        def quint(argv, cwd, **_):
            case = (Path(cwd) / "case.qnt").read_text()
            ran[Path(cwd).name] = (argv[argv.index("--init") + 1], argv[argv.index("--step") + 1],
                                   re.search(r"action caseInit = (\w+)", case)[1])
            out = Path(argv[argv.index("--out-itf") + 1])
            states = [{"n": out.parent.name}] * (int(argv[argv.index("--max-steps") + 1]) + 1)
            out.write_text(json.dumps({"#meta": {"format": "ITF"}, "states": states}))

        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module.subprocess, "run", quint):
            module.generate(sys.executable, Path(temporary) / "traces")
        self.assertEqual(ran, {name: ("caseInit", "recipe", module.ROOTS[root])
                               for name, (root, _) in module.RECIPES.items()})

    def test_a_recipe_that_names_an_action_the_replay_maps_to_no_call_is_refused_before_its_run(self):
        module = tenure_fixtures()
        with tempfile.TemporaryDirectory() as temporary, \
                mock.patch.dict(module.RECIPES, {"polled": ("serving", ["reportPoll"])}, clear=True):
            ran = Path(temporary) / "ran"
            quint = self.stub(temporary, f"#!/bin/sh\ntouch {ran}\n")
            with self.assertRaisesRegex(ValueError, r"polled: the recipe names \['reportPoll'\]"):
                module.generate(str(quint), Path(temporary) / "traces")
            self.assertFalse(ran.exists())

    def test_the_recipes_name_every_action_the_generator_admits(self):
        module = tenure_fixtures()
        named = {re.match(r"\w+", action)[0] for _, recipe in module.RECIPES.values() for action in recipe}
        self.assertEqual(named, set(module.ACTIONS))

    def test_traces_with_equal_states_and_a_trace_that_stops_short_are_refused(self):
        module = tenure_fixtures()
        short = QUINT_NAMED.replace('states=$one', 'states=$one; steps=$((steps - 1))')
        for text, refusal in ((QUINT_RUN, "its states equal those of"),
                              (short, "the trace stopped before its final action")):
            with self.subTest(refusal=refusal), tempfile.TemporaryDirectory() as temporary:
                quint = self.stub(temporary, text)
                with self.assertRaisesRegex(ValueError, refusal):
                    module.generate(str(quint), Path(temporary) / "traces")

    def test_an_output_directory_that_holds_an_entry_is_refused_before_any_run(self):
        module = tenure_fixtures()
        with tempfile.TemporaryDirectory() as temporary:
            ran = Path(temporary) / "ran"
            quint = self.stub(temporary, f"#!/bin/sh\ntouch {ran}\n")
            traces = Path(temporary) / "traces"
            traces.mkdir()
            sentinel = traces / "takeover_reaches_fb.itf.json"
            sentinel.write_bytes(b"sentinel")
            with self.assertRaisesRegex(ValueError, "the output directory holds entries"):
                module.generate(str(quint), traces)
            self.assertEqual(sentinel.read_bytes(), b"sentinel")
            self.assertFalse(ran.exists())

    def test_a_model_copy_that_differs_from_the_recorded_digest_is_refused(self):
        module = tenure_fixtures()
        inputs = module.tenure_check.inputs

        def edited(case, source):
            texts = inputs(case, source)
            return {**texts, "tenure.qnt": texts["tenure.qnt"] + "\n"}

        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(module.tenure_check, "inputs", edited):
            quint = self.stub(temporary, QUINT_NAMED)
            with self.assertRaisesRegex(ValueError, "the model copy differs"):
                module.generate(str(quint), Path(temporary) / "traces")


if __name__ == "__main__":
    unittest.main()
