# 2027-01-02. A process of the cell's rig that may have a live controller does not end by itself

A process of the rig under `crates/kestrike/src/storage/device/spdk/hardware_tests/` that may still have a live
controller stands at its end, with its pages and its owner lock. The guard is one gate at the end of the
process, and no guard at a single stop.

**What the tree holds.**

- `cell/gate.rs` holds one count of the process: the controllers it may have attached and has not seen stopped.
  Five lines of the cell raise it ahead of their attach, in a process whose gate is armed: `start_by` of
  `cell/device.rs`, `connected` of `gated/owner.rs`, the connect and the withheld attach of `cell/shipped.rs`, and the whole drive's attach of
  `cell/lent.rs`. It falls at the proof of a stop, and where an attach answered an error and the registration's
  own count of devices stands where it stood. A held drive counts once, for its controller, and the proof of a
  range, which shows the range's own commands drained, takes nothing back.
- `started` of `cell/device.rs` arms the gate behind the library's start and ahead of the first attach: an exit
  function and a handler of `SIGABRT`. With the count raised both stand for good. With the count at zero both
  return. The same handler takes `SIGTERM`, `SIGINT`, `SIGHUP` and `SIGQUIT` where their default action
  stands, ahead of the owner's own handler of the stop request, whose drop puts it back: with the count raised
  it stands, and otherwise it sets the default action again and raises the signal.
- Five lines that let go of the environment, the arena or the product's storage ask the count first, beside the
  bit of their own rig: `tenure_stopped_by` of `cell/commands.rs`, `driven` of `cell/measure.rs` and of
  `cell/shipped.rs`, and `unbound` and `finish_by` of `cell/device.rs`. With the count raised they forget what
  they hold.
- One thread, made ahead of the library's start and so ahead of the seat that the start gives its caller on
  the owner's processor, which the thread leaves out of its own (it may wake once a second on another that a
  run names), acts behind a stand and behind a stop that is
  half of the unit's stop bound old: it asks the unit's manager for more time, lays the stop mark
  `cell-unstopped` by `mark_written` until it stands, and writes `cell-parked` beside it. A cycle whose owner
  asked for more time ends as a cut.
- `start`, `check` and `stop` end as a cut where `cell-parked` names the running boot, ahead of anything else.
- The cell's stop loops, their patience, their cuts and the rig's own mark stay as they were.

**Reason.** A stop that was not shown ended the cycle with status 1, and the process then gave its pages back to
the kernel while the controller could still write them. A controller is asked to stop from many frames, several
of them inside the library, and a guard at each of them misses the next one. What the rule is about is the end
of the process, and every way to it that the process takes itself passes one of two places: `exit`, and an
abort. So the gate stands there and asks one question. A step that fails behind the proof of a stop ends as it
did, since its controller is shown stopped.

The count begins at the gate's arming. The cases of one test program share a process, and a case over a
scripted driver that ends unproven would leave a count of the process raised for the cases beside it. Every
start of an environment by the cell's own `started` arms the gate ahead of its first attach. Two roads build the
cell's rig over an environment that the hardware cases' own `started` made, the warm cycle's three hardware
cases and the bootstrap deadline's case: they arm no gate, count nothing and end as they did.

The count is a word of the process and not the registration's own count, because the gate runs where every frame
is gone or forgotten and no registration is in reach. The registration's count decides each taking back at an
attach.

The mark is laid by the function that laid it before, with its checks and its retries, so a start with no early
mark leaves what it left behind an unproven stop: a directory that the next start turns down. `cell-parked` is a
second file because the mark also stands while an early-marked owner serves, so the mark beside a held lock does
not tell an owner that stands from one that serves. No command takes a yes from it.

**What it does not hold.** An end from outside: `SIGKILL`, the unit's manager at its stop bound, the kernel for
want of memory, a fault of memory, and `SIGPIPE`, `SIGXFSZ` and each other signal that the kernel acts on by
ending the process and that no handler holds. The cell's guide, `cell/shipped-guide.md`, names them and says
what to do with the host.

**Two places stay open in the product,** `crates/kestrike/src/storage/device/spdk/connect.rs`, and this change
touches neither:

- `attach_or_hold` makes the text of its park by `format!` ahead of `hold` (line 476, and `or_hold` at line 453).
  A call for memory that is turned down there aborts. In a process of the cell the gate's handler then stands; a
  process of the product has no such handler.
- `stop` arms its watch behind its disable (line 566, `unregistered(registration, teardown_watchdog)`), so no
  watch runs while `disabled` and `proven` (lines 571 to 617) ask the controller. A call into the library that
  does not return there stands with no line.

This replaces no entry.
