"""Record one trace per replayable detect reach recipe, and an exhausted-then-observed one, for the witness replay.

Each trace runs one legal recipe of `detect_route_check.recipes('detect')`, or the exhausted-then-observed
recipe below, through `quint run --mbt` exactly as `detect_route_check.generate` records the core fixtures:
TypeScript simulator, seed 0x1169, one sample, `BOUND` one above the recipe's length. The trace records its
recipe and the model's digest under `#meta.cores`, which the Rust replay checks before it runs an action.
The `NotSuspect` recipe stays with its reach case: its nomination is issued while the peer reads alive, and
`arbiter::nominate` takes a suspicion, which the Rust replay takes from a preceding dead reading.
"""

import importlib.util
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("detect_route_checks", SOURCE / "detect_route_check.py")
detect_route_checks = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(detect_route_checks)

FIXTURES = 'crates/kestrike/src/failover/detect_witness_fixtures'
EXHAUSTED = 'closeWindow(true, true)'


def witness_recipes():
    """Return each replayed recipe by its fixture name."""
    rows = {name: actions for name, actions in detect_route_checks.recipes('detect').items() if name != 'NotSuspect'}
    # Three exhausted windows read Unknown while their counters advance, so the next observed window reads Silent.
    rows['ExhaustedThenSilent'] = [EXHAUSTED] * 3 + [detect_route_checks.WINDOW]
    return rows


def fixtures():
    """Each committed trace: its model and the recipe it records under `#meta.cores`."""
    return {name: ('detect.qnt', {'recipe': actions}) for name, actions in witness_recipes().items()}
