/// Two binders, 0 and 1, bind and release the device at address 0, an NVMe controller, and the device at address 1,
/// an ENI. Each binder owns one state directory with one record. A step is one action of one binder: an owner or
/// device lock, a record consultation, a record write or removal, one sysfs driver write, one group guard or one
/// network command. `crash` kills a binder between steps: its record, the drivers and the network state stay, and
/// its locks and guards are freed. `reboot` ends every call, puts every device back on its kernel driver and keeps
/// each record, which from then on is of an earlier boot; another device may stand at an address behind it.
/// `depart` is a function that leaves its address inside a boot, with another device in its place. `LOCK_GAP`
/// frees a binder's device locks after its consultation, and `COOPERATING` holds each pair `(a, b)` in which
/// binder `a` consults binder `b`'s record.
///
/// `pc` is each binder's next step. A bind runs 1 (preflight), 2 and 3 (device locks), 4 (consultation), 15 (next
/// hops, with the ENI), 5 (record write), `6 + 4 * d` to `9 + 4 * d` for each requested device `d` (second capture,
/// override, unbind, vfio-pci bind) and 14 (return). A release runs 20 (record read), 21 and 22 (device locks), 23
/// (consultation), 24 and 25 (group guards), `26 + 4 * d` to `29 + 4 * d` (unbind, override, bind, original
/// override), 34 (four network commands), 35 (record removal) and 36 (return). A refused second capture or driver
/// write rolls back from `40 + 4 * d` to `43 + 4 * d`, then 48 (network commands), 49 (record removal, or for a
/// bind over the binder's earlier record the write of that record's mark again) and 50 (return). A restore or
/// rollback of a device starts at the write its driver state needs.
///
/// A driver is 0 on the kernel driver, 1 unbound and 2 on vfio-pci. An override is 0 as found, 2 for vfio-pci and 3
/// for the kernel driver's name. A raw record is 0 when absent, 1 naming the controller, 2 the ENI and 3 both.
/// `network` has one bit for each of the ENI's MTU, link state, address and route, restored by the four network
/// commands in that order, and bit 16 for its resolved next hops.
///
/// `serial` is the device that stands at each address, 0 or 1: the controller's serial at address 0 and the ENI's
/// ID at address 1. A record holds in `recorded` the serial it bound at each address it names, and `earlier` says
/// whether it is of an earlier boot. `over` marks a bind that runs over its binder's own earlier record.
module binder {
  const LOCK_GAP: bool
  const COOPERATING: Set[(int, int)]
  type State = {
    pc: List[int], owner: List[bool], requests: List[Set[int]], moved: List[Set[int]], locks: List[int],
    guards: List[int], present: List[bool], records: List[Set[int]], rawRecords: List[int], driver: List[int],
    overrides: List[int], network: int, networkPart: List[int], releasedNames: List[Set[int]],
    releaseWrites: Set[(int, int)], outcome: str, serial: List[int], earlier: List[bool],
    recorded: List[List[int]], over: List[bool]
  }
  /// The last action and its inputs: `device` is -1 and `requested` empty where the action takes none, and
  /// `accept` is true where the action takes no fault input.
  type Last = { act: str, binder: int, device: int, requested: Set[int], accept: bool }
  var st: State
  var last: Last
  var turn: int
  pure val ACTORS = Set(0, 1)
  pure val DEVICES = Set(0, 1)
  pure val NETWORK = 31
  pure def rawRecord(names: Set[int]): int = if (names == Set(0, 1)) 3 else if (names.contains(0)) 1 else 2
  pure def rawNames(code: int): Set[int] =
    if (code == 3) Set(0, 1) else if (code == 1) Set(0) else if (code == 2) Set(1) else Set()
  pure def restoreNetwork(state: int, part: int): int = {
    val bit = if (part == 0) 1 else if (part == 1) 2 else if (part == 2) 4 else 8
    if ((state / bit) % 2 == 0) state + bit else state
  }
  pure def freed(holders: List[int], a: int): List[int] =
    holders.foldl([], (xs, holder) => xs.append(if (holder == a) -1 else holder))
  pure def without(flags: List[bool], a: int): List[bool] = flags.replaceAt(a, false)
  /// The device that stands at each address behind an exchange of the devices at `exchanged`.
  pure def exchange(serial: List[int], exchanged: Set[int]): List[int] =
    [0, 1].foldl([], (xs, d) => xs.append(if (exchanged.contains(d)) 1 - serial.nth(d) else serial.nth(d)))
  /// The serials that a record of the addresses `named` holds: the device that stands at each of them.
  pure def serials(serial: List[int], named: Set[int]): List[int] =
    [0, 1].foldl([], (xs, d) => xs.append(if (named.contains(d)) serial.nth(d) else 0))

  action init = all {
    st' = {
      pc: [0, 0], owner: [false, false], requests: [Set(), Set()], moved: [Set(), Set()], locks: [-1, -1],
      guards: [-1, -1], present: [false, false], records: [Set(), Set()], rawRecords: [0, 0], driver: [0, 0],
      overrides: [0, 0], network: NETWORK, networkPart: [0, 0], releasedNames: [Set(), Set()],
      releaseWrites: Set(), outcome: "", serial: [0, 0], earlier: [false, false], recorded: [[0, 0], [0, 0]],
      over: [false, false]
    },
    last' = { act: "init", binder: -1, device: -1, requested: Set(), accept: true },
    turn' = 0
  }

  /// Whether binder `b`'s record names the device that stands at address `d`: the address and the serial.
  def names(b: int, d: int): bool =
    st.present.nth(b) and st.records.nth(b).contains(d) and st.recorded.nth(b).nth(d) == st.serial.nth(d)
  /// Whether the function that binder `a`'s record names at address `d` left that address.
  def left(a: int, d: int): bool =
    st.records.nth(a).contains(d) and st.recorded.nth(a).nth(d) != st.serial.nth(d)
  /// Whether a record that binder `a` consults refuses its bind: a record of this boot that names a requested
  /// address, or an earlier record that names a requested device by its serial.
  def bindRefused(a: int): bool = ACTORS.exists(b => b != a and COOPERATING.contains((a, b)) and
    st.requests.nth(a).exists(d => if (st.earlier.nth(b)) names(b, d)
      else st.present.nth(b) and st.records.nth(b).contains(d)))
  /// Whether a record that binder `a` consults refuses its release. A release of a record of this boot is refused
  /// by a record of this boot that names an address it restores. The clear of an earlier record is refused by a
  /// record of this boot that names an address of it with the serial it holds there. An earlier record refuses
  /// neither.
  def releaseRefused(a: int): bool = ACTORS.exists(b => b != a and COOPERATING.contains((a, b)) and
    st.present.nth(b) and not(st.earlier.nth(b)) and st.requests.nth(a).exists(d =>
      st.records.nth(b).contains(d) and
        (not(st.earlier.nth(a)) or st.recorded.nth(b).nth(d) == st.recorded.nth(a).nth(d))))
  /// Whether binder `a`'s record is of an earlier boot and names the requested devices, each by the serial that
  /// stands at its address: the record a bind runs over.
  def boundOver(a: int): bool = st.earlier.nth(a) and st.records.nth(a) == st.requests.nth(a) and
    st.requests.nth(a).forall(d => names(a, d))
  /// Binder `a` at step `pc`. `outcome` is the outcome the action reports and is empty unless the action sets one.
  def at(a: int, pc: int): State = { ...st, pc: st.pc.replaceAt(a, pc), outcome: "" }
  /// The binder's call ends: its process holds no lock and no guard, and what the process kept of the call ends
  /// with it: its request, the devices it moved, its count modulo four of network commands, its release's names
  /// and writes, and whether its bind ran over its earlier record.
  def finished(a: int, outcome: str): State = {
    ...at(a, 0), owner: st.owner.replaceAt(a, false), locks: freed(st.locks, a), guards: freed(st.guards, a),
    requests: st.requests.replaceAt(a, Set()), moved: st.moved.replaceAt(a, Set()),
    networkPart: st.networkPart.replaceAt(a, 0), releasedNames: st.releasedNames.replaceAt(a, Set()),
    releaseWrites: st.releaseWrites.filter(pair => pair._1 != a), over: without(st.over, a), outcome: outcome
  }
  def firstDevice(a: int): int = if (st.requests.nth(a).contains(0)) 0 else 1
  def restorePc(d: int, rollback: bool): int = (if (rollback) 40 else 26) + 4 * d +
    (if (st.driver.nth(d) == 2) 0 else if (st.driver.nth(d) == 1) 1 else 3)
  def rollbackPc(moved: Set[int]): int =
    if (moved.contains(0)) restorePc(0, true) else if (moved.contains(1)) restorePc(1, true) else 49
  def guardPc(a: int): int =
    if (st.requests.nth(a).contains(0) and st.driver.nth(0) == 2) 24
    else if (st.requests.nth(a).contains(1) and st.driver.nth(1) == 2) 25
    else if (st.requests.nth(a) == Set()) 35
    else restorePc(firstDevice(a), false)
  def released(a: int, d: int): Set[(int, int)] = st.releaseWrites.union(Set((a, d)))
  /// The release of binder `a` behind its record read `read`, at its first device lock. A release of a record of
  /// this boot passes each recorded device whose function left its address: it takes no lock there, asks no record
  /// about that address and restores nothing at it. A release of an earlier record is the clear: it locks and asks
  /// about each recorded address and restores none.
  def walked(a: int, read: State): State = {
    val stood = read.requests.nth(a).filter(d => st.earlier.nth(a) or not(left(a, d)))
    { ...read, pc: read.pc.replaceAt(a, if (stood.contains(0)) 21 else if (stood.contains(1)) 22 else 23),
      requests: read.requests.replaceAt(a, stood),
      releasedNames: if (st.earlier.nth(a)) read.releasedNames.replaceAt(a, Set()) else read.releasedNames }
  }

  action commit(after: State, act: str, a: int, d: int, requested: Set[int], accept: bool): bool = all {
    st' = after,
    last' = { act: act, binder: a, device: d, requested: requested, accept: accept }
  }
  action bindOwner(a: int, requested: Set[int]): bool = all {
    st.pc.nth(a) == 0, not(st.owner.nth(a)),
    commit({ ...at(a, 1), owner: st.owner.replaceAt(a, true), requests: st.requests.replaceAt(a, requested) },
      "bindOwner", a, -1, requested, true)
  }
  /// The first checks pass with no record in the binder's directory, or for a bind over its own earlier record
  /// with that record, which the bind reads in this step.
  action bindPreflight(a: int, accept: bool): bool = all {
    st.pc.nth(a) == 1,
    commit(if (accept and (not(st.present.nth(a)) or boundOver(a)) and
          st.requests.nth(a).forall(d => st.driver.nth(d) == 0))
        { ...at(a, 2 + firstDevice(a)), over: st.over.replaceAt(a, st.present.nth(a)) }
      else finished(a, "preflight-refused"), "bindPreflight", a, -1, Set(), accept)
  }
  action bindDeviceLock(a: int, d: int): bool = all {
    st.pc.nth(a) == 2 + d, st.requests.nth(a).contains(d),
    commit(if (st.locks.nth(d) == -1)
        { ...at(a, if (d == 0 and st.requests.nth(a).contains(1)) 3 else 4), locks: st.locks.replaceAt(d, a) }
      else finished(a, "contention-refused"), "bindDeviceLock", a, d, Set(), true)
  }
  action consultRecords(a: int): bool = all {
    st.pc.nth(a) == 4,
    commit(if (not(bindRefused(a)))
        { ...at(a, if (st.requests.nth(a).contains(1)) 15 else 5),
          locks: if (LOCK_GAP) freed(st.locks, a) else st.locks }
      else finished(a, "other-owner-refused"), "consultRecords", a, -1, Set(), true)
  }
  action resolveHops(a: int): bool = all {
    st.pc.nth(a) == 15,
    commit({ ...at(a, 5), network: if (st.network < 16) st.network + 16 else st.network },
      "resolveHops", a, -1, Set(), true)
  }
  /// The record write names the requested devices by the serials that stand at their addresses and is of this
  /// boot. A bind over the binder's earlier record writes over that record.
  action publish(a: int): bool = all {
    st.pc.nth(a) == 5,
    commit({ ...at(a, 6 + 4 * firstDevice(a)), present: st.present.replaceAt(a, true),
      records: st.records.replaceAt(a, st.requests.nth(a)),
      rawRecords: st.rawRecords.replaceAt(a, rawRecord(st.requests.nth(a))),
      earlier: st.earlier.replaceAt(a, false),
      recorded: st.recorded.replaceAt(a, serials(st.serial, st.requests.nth(a))), outcome: "published" },
      "publish", a, -1, Set(), true)
  }
  action secondCapture(a: int, d: int, accept: bool): bool = all {
    st.pc.nth(a) == 6 + 4 * d,
    commit(if (accept and st.driver.nth(d) == 0 and st.overrides.nth(d) == 0) at(a, 7 + 4 * d)
      else { ...at(a, rollbackPc(st.moved.nth(a))), outcome: "second-capture-refused" },
      "secondCapture", a, d, Set(), accept)
  }
  /// The override write names the device moved. Under `LOCK_GAP` the write retakes the device lock and is refused
  /// while the other binder holds it.
  action setOverride(a: int, d: int, accept: bool): bool = {
    val moved = st.moved.nth(a).union(Set(d))
    all {
      st.pc.nth(a) == 7 + 4 * d,
      commit(if (not(accept) or (st.locks.nth(d) != a and st.locks.nth(d) != -1))
          { ...at(a, rollbackPc(moved)), moved: st.moved.replaceAt(a, moved), outcome: "driver-refused" }
        else { ...at(a, 8 + 4 * d), moved: st.moved.replaceAt(a, moved), locks: st.locks.replaceAt(d, a),
          overrides: st.overrides.replaceAt(d, 2) }, "setOverride", a, d, Set(), accept)
    }
  }
  action unbind(a: int, d: int, accept: bool): bool = all {
    st.pc.nth(a) == 8 + 4 * d,
    commit(if (not(accept)) { ...at(a, rollbackPc(st.moved.nth(a))), outcome: "driver-refused" }
      else { ...at(a, 9 + 4 * d), driver: st.driver.replaceAt(d, 1), network: if (d == 1) 0 else st.network },
      "unbind", a, d, Set(), accept)
  }
  action vfioBind(a: int, d: int, accept: bool): bool = all {
    st.pc.nth(a) == 9 + 4 * d,
    commit(if (not(accept)) { ...at(a, rollbackPc(st.moved.nth(a))), outcome: "driver-refused" }
      else { ...at(a, if (d == 0 and st.requests.nth(a).contains(1)) 10 else 14), driver: st.driver.replaceAt(d, 2),
        locks: if (LOCK_GAP and st.locks.nth(d) == a) st.locks.replaceAt(d, -1) else st.locks },
      "vfioBind", a, d, Set(), accept)
  }
  action bindReturn(a: int): bool = all {
    st.pc.nth(a) == 14, commit(finished(a, "bound"), "bindReturn", a, -1, Set(), true)
  }
  action crash(a: int): bool = all {
    st.pc.nth(a) != 0,
    commit(finished(a, if (st.present.nth(a) and not(st.earlier.nth(a))) "crash-after-publish"
      else "crash-before-publish"), "crash", a, -1, Set(), true)
  }
  /// A second invocation for an owner whose lock a live invocation holds.
  action liveOwnerRefusal(a: int): bool = all {
    st.pc.nth(a) != 0, st.owner.nth(a),
    commit({ ...st, outcome: "live-owner-refused" }, "liveOwnerRefusal", a, -1, Set(), true)
  }
  action releaseOwner(a: int): bool = all {
    st.pc.nth(a) == 0, not(st.owner.nth(a)),
    commit({ ...at(a, 20), owner: st.owner.replaceAt(a, true) }, "releaseOwner", a, -1, Set(), true)
  }
  /// The release restores the devices its raw record decodes to, but those whose function left their address.
  action readRecord(a: int): bool = all {
    st.pc.nth(a) == 20,
    commit(if (st.present.nth(a))
        walked(a, { ...at(a, 21),
          requests: st.requests.replaceAt(a, st.records.nth(a)),
          releasedNames: st.releasedNames.replaceAt(a, rawNames(st.rawRecords.nth(a))) })
      else finished(a, "fresh-release-refuses-missing"), "readRecord", a, -1, Set(), true)
  }
  action releaseDeviceLock(a: int, d: int): bool = all {
    st.pc.nth(a) == 21 + d, st.requests.nth(a).contains(d),
    commit(if (st.locks.nth(d) == -1)
        { ...at(a, if (d == 0 and st.requests.nth(a).contains(1)) 22 else 23), locks: st.locks.replaceAt(d, a) }
      else finished(a, "contention-refused"), "releaseDeviceLock", a, d, Set(), true)
  }
  /// The clear of an earlier record goes on to the record's removal only with the device at each recorded address
  /// on its kernel driver.
  action releaseConsult(a: int): bool = all {
    st.pc.nth(a) == 23,
    commit(if (releaseRefused(a)) finished(a, "other-owner-refused")
      else if (not(st.earlier.nth(a))) at(a, guardPc(a))
      else if (st.requests.nth(a).forall(d => st.driver.nth(d) == 0)) at(a, 35)
      else finished(a, "clear-refused"), "releaseConsult", a, -1, Set(), true)
  }
  action groupGuard(a: int, d: int, accept: bool): bool = all {
    st.pc.nth(a) == 24 + d, st.requests.nth(a).contains(d), st.driver.nth(d) == 2,
    commit(if (accept)
        { ...at(a, if (d == 0 and st.requests.nth(a).contains(1) and st.driver.nth(1) == 2) 25
            else restorePc(firstDevice(a), false)), guards: st.guards.replaceAt(d, a) }
      else finished(a, "guard-refused"), "groupGuard", a, d, Set(), accept)
  }
  /// A release unbinds a device from vfio-pci only under the device's group guard.
  action restoreUnbind(a: int, d: int): bool = all {
    st.pc.nth(a) == 26 + 4 * d, st.guards.nth(d) == a,
    commit({ ...at(a, 27 + 4 * d), driver: st.driver.replaceAt(d, 1), network: if (d == 1) 0 else st.network,
      releaseWrites: released(a, d) }, "restoreUnbind", a, d, Set(), true)
  }
  action restoreOverride(a: int, d: int): bool = all {
    st.pc.nth(a) == 27 + 4 * d,
    commit({ ...at(a, 28 + 4 * d), overrides: st.overrides.replaceAt(d, 3), releaseWrites: released(a, d) },
      "restoreOverride", a, d, Set(), true)
  }
  action restoreBind(a: int, d: int): bool = all {
    st.pc.nth(a) == 28 + 4 * d,
    commit({ ...at(a, 29 + 4 * d), driver: st.driver.replaceAt(d, 0), releaseWrites: released(a, d) },
      "restoreBind", a, d, Set(), true)
  }
  action restoreOriginalOverride(a: int, d: int): bool = all {
    st.pc.nth(a) == 29 + 4 * d,
    commit({ ...at(a, if (d == 0 and st.requests.nth(a).contains(1)) restorePc(1, false)
        else if (st.requests.nth(a).contains(1)) 34 else 35),
      overrides: st.overrides.replaceAt(d, 0), releaseWrites: released(a, d) },
      "restoreOriginalOverride", a, d, Set(), true)
  }
  def networkStep(a: int, pc: int): State = {
    val part = st.networkPart.nth(a)
    { ...at(a, if (part == 3) pc + 1 else pc), network: restoreNetwork(st.network, part),
      networkPart: st.networkPart.replaceAt(a, if (part == 3) 0 else part + 1) }
  }
  action networkBatch(a: int): bool = all {
    st.pc.nth(a) == 34, commit(networkStep(a, 34), "networkBatch", a, -1, Set(), true)
  }
  /// A release drops its guards with its record; a rollback holds none. The rollback of a bind over the binder's
  /// earlier record removes nothing.
  action unlink(a: int): bool = all {
    Set(35, 49).contains(st.pc.nth(a)),
    st.pc.nth(a) == 49 implies not(st.over.nth(a)),
    commit({ ...at(a, st.pc.nth(a) + 1), present: st.present.replaceAt(a, false),
      records: st.records.replaceAt(a, Set()), rawRecords: st.rawRecords.replaceAt(a, 0),
      earlier: without(st.earlier, a), recorded: st.recorded.replaceAt(a, [0, 0]),
      guards: if (st.pc.nth(a) == 35) freed(st.guards, a) else st.guards }, "unlink", a, -1, Set(), true)
  }
  action releaseReturn(a: int): bool = all {
    st.pc.nth(a) == 36,
    commit(finished(a, if (st.releasedNames.nth(a) == Set()) "earlier-cleared"
      else if (st.requests.nth(a) != st.releasedNames.nth(a)) "left-passed"
      else "fresh-release-restores"), "releaseReturn", a, -1, Set(), true)
  }
  action rollbackUnbind(a: int, d: int): bool = all {
    st.pc.nth(a) == 40 + 4 * d,
    commit({ ...at(a, 41 + 4 * d), driver: st.driver.replaceAt(d, 1), network: if (d == 1) 0 else st.network },
      "rollbackUnbind", a, d, Set(), true)
  }
  action rollbackOverride(a: int, d: int): bool = all {
    st.pc.nth(a) == 41 + 4 * d,
    commit({ ...at(a, 42 + 4 * d), overrides: st.overrides.replaceAt(d, 3) }, "rollbackOverride", a, d, Set(), true)
  }
  action rollbackBind(a: int, d: int): bool = all {
    st.pc.nth(a) == 42 + 4 * d,
    commit({ ...at(a, 43 + 4 * d), driver: st.driver.replaceAt(d, 0) }, "rollbackBind", a, d, Set(), true)
  }
  action rollbackOriginalOverride(a: int, d: int): bool = all {
    st.pc.nth(a) == 43 + 4 * d,
    commit({ ...at(a, if (d == 0 and st.moved.nth(a).contains(1)) restorePc(1, true)
        else if (st.moved.nth(a).contains(1)) 48 else 49), overrides: st.overrides.replaceAt(d, 0) },
      "rollbackOriginalOverride", a, d, Set(), true)
  }
  action rollbackNetworkBatch(a: int): bool = all {
    st.pc.nth(a) == 48, commit(networkStep(a, 48), "rollbackNetworkBatch", a, -1, Set(), true)
  }
  action rollbackReturn(a: int): bool = all {
    st.pc.nth(a) == 50, commit(finished(a, "rolled-back"), "rollbackReturn", a, -1, Set(), true)
  }
  /// The rollback of a bind over the binder's earlier record ends in the write of that record's mark again, in the
  /// place of the removal.
  action republish(a: int): bool = all {
    st.pc.nth(a) == 49, st.over.nth(a),
    commit({ ...at(a, 50), earlier: st.earlier.replaceAt(a, true) }, "republish", a, -1, Set(), true)
  }
  /// The host boots again. Every call ends with its locks and guards. Every device stands on its kernel driver
  /// with its override as found and the ENI's network as the boot brings it up. Each record stays and is of an
  /// earlier boot. Another device stands at each address of `exchanged`.
  action reboot(exchanged: Set[int]): bool = commit({ ...st,
    pc: [0, 0], owner: [false, false], requests: [Set(), Set()], moved: [Set(), Set()], locks: [-1, -1],
    guards: [-1, -1], driver: [0, 0], overrides: [0, 0], network: NETWORK, networkPart: [0, 0],
    releasedNames: [Set(), Set()], releaseWrites: Set(), outcome: "", serial: exchange(st.serial, exchanged),
    earlier: st.present, over: [false, false] }, "reboot", -1, -1, exchanged, true)
  /// Inside a boot the function at address `d` leaves, and another device stands there on its kernel driver with
  /// its override as found and, for the ENI, its network as found. It leaves while no call names the address, and
  /// once under a record of this boot that names the address.
  action depart(d: int): bool = all {
    st.locks.nth(d) == -1,
    ACTORS.forall(a => not(st.requests.nth(a).contains(d)) and not(not(st.earlier.nth(a)) and left(a, d))),
    commit({ ...st, serial: exchange(st.serial, Set(d)), driver: st.driver.replaceAt(d, 0),
      overrides: st.overrides.replaceAt(d, 0), network: if (d == 1) NETWORK else st.network, outcome: "" },
      "depart", -1, d, Set(), true)
  }

  /// Every action of either binder over its whole input domain. `turn` stays 0, so the reachable states are
  /// finite.
  action step = all {
    turn' = turn,
    any {
      { nondet a = ACTORS.oneOf()
        nondet requested = Set(Set(0), Set(1), Set(0, 1)).oneOf()
        bindOwner(a, requested) },
      { nondet a = ACTORS.oneOf()
        nondet accept = Set(false, true).oneOf()
        bindPreflight(a, accept) },
      { nondet a = ACTORS.oneOf()
        any { consultRecords(a), resolveHops(a), publish(a), bindReturn(a), crash(a), liveOwnerRefusal(a),
          releaseOwner(a), readRecord(a), releaseConsult(a), networkBatch(a), unlink(a), releaseReturn(a),
          rollbackNetworkBatch(a), rollbackReturn(a), republish(a) } },
      { nondet a = ACTORS.oneOf()
        nondet d = DEVICES.oneOf()
        any { bindDeviceLock(a, d), releaseDeviceLock(a, d), restoreUnbind(a, d), restoreOverride(a, d),
          restoreBind(a, d), restoreOriginalOverride(a, d), rollbackUnbind(a, d), rollbackOverride(a, d),
          rollbackBind(a, d), rollbackOriginalOverride(a, d) } },
      { nondet a = ACTORS.oneOf()
        nondet d = DEVICES.oneOf()
        nondet accept = Set(false, true).oneOf()
        any { secondCapture(a, d, accept), setOverride(a, d, accept), unbind(a, d, accept), vfioBind(a, d, accept),
          groupGuard(a, d, accept) } },
      { nondet exchanged = Set(Set(), Set(0), Set(1), Set(0, 1)).oneOf()
        reboot(exchanged) },
      { nondet d = DEVICES.oneOf()
        depart(d) },
    }
  }

  /// A device leaves its kernel driver only while a present record of this boot names it, at its address and by
  /// its serial.
  val RecordBeforeDriverExit = DEVICES.forall(d => st.driver.nth(d) == 0 or
    ACTORS.exists(a => names(a, d) and not(st.earlier.nth(a))))
  /// A device on vfio-pci is named, at its address and by its serial, by exactly one present record.
  val OneLiveRecordPerVfioDevice = DEVICES.forall(d => st.driver.nth(d) != 2 or
    ACTORS.filter(a => names(a, d)).size() == 1)
  /// Every restore write of a release names a device its own raw record decodes to.
  val ReleaseRestoresOwnRecordOnly =
    st.releaseWrites.forall(pair => st.releasedNames.nth(pair._1).contains(pair._2))
  /// No bind, rollback or release writes a device at an address that another binder's record of this boot names.
  val WritesUnderOwnRecordOnly = ACTORS.forall(a => ACTORS.forall(b => b == a or not(st.present.nth(b)) or
    st.earlier.nth(b) or st.records.nth(b).forall(d =>
      not(st.moved.nth(a).contains(d)) and not(st.releaseWrites.contains((a, d))))))
  /// A bind over its binder's earlier record returns from a rollback with that record present and of an earlier
  /// boot.
  val RollbackKeepsEarlierRecord = ACTORS.forall(a => (st.pc.nth(a) == 50 and st.over.nth(a)) implies
    (st.present.nth(a) and st.earlier.nth(a)))
  val safety = RecordBeforeDriverExit and OneLiveRecordPerVfioDevice and ReleaseRestoresOwnRecordOnly and
    WritesUnderOwnRecordOnly and RollbackKeepsEarlierRecord
}
