# 2027-01-01. `quint/displaced.qnt` is the model of a unit's reuse behind a takeover of a lost host

**What this file does not take back, 2027-01-02.** The rule that stood before is
that a recovered incarnation reuses an extent only once the former owner's
outstanding writes are proven stopped. It stands for a takeover of a lost host as
well, and there it is not kept: an external assumption stands in the place of the
proof. What this file says below is what the code does, and the assumption that it
rests on. A claim on reuse behind such a takeover is an external assumption and
names it. A change is ordered that keeps the rule: behind such a takeover the load
keeps back every unit that it does not hold for an entry, a unit given back with
no record of its removal among them, and gives none of them out while nothing
shows that the lost host's writes have ended. Its design comes first.

Behind a takeover of a lost host the code may hand out every unit that the load
does not hold, once it admits fills, and asks for no write of the former owner,
which is `freeUnit` of `quint/displaced.qnt`. `Free` of `tla/Recovery.tla` reads
the old process's queue in the place of the step that ended those writes.

On this road that step is the detach of the lost host's instance, which the zone
loop sends or finds done and two settled listings confirm ahead of the takeover's
write, or the takeover's preempt where a late attach request brings the host back:
FENCE-EXCLUSION, with END-foreign beside it, of `docs/storage-assumptions.md`. The
two listings omit the lost host's instance. That these steps end its writes is an
external assumption. The displaced model takes it as the switches `DETACH` and
`END_FOREIGN`, and no search and no replay establishes it. A switch states the
premise and is no evidence for it.

**The searches.** With the switches on, `displaced-payload` and
`displaced-bad-end` hold `safety` over their whole graphs. With them off,
`displaced-takeover-ends-nothing-payload` leaves the old write open and fails
`PayloadStands`.

**The replayed trace.** `block-again-behind-a-takeover` writes a journal unit
again behind the takeover at which the model ends the former owner's attempt on
it:

- The write that is open when the host is lost is the former owner's journal block
  at LSN 0, on journal unit 0. It can land at states 3 to 8.
- The takeover is the step to state 9. The model ends the write there, and from that
  state on it can land no more.
- The successor sends its write to that unit at state 15, and the block is durable
  at state 16.

The trace takes the steps of the control
`displaced-takeover-ends-nothing-history`, with the switches on, but for that
control's last step, in which the old write lands.

**A payload unit.** No trace of the displaced model reuses one through the
storage. `oldLand` and `oldDropRefill` of the recovery replay hand a payload unit
out through the storage once the dead tenure's write on it has ended. In both, that
write ends ahead of `Recover` and the death is a drop inside one process. They name
no road and no fence.

The road of a restart in place rests on another premise and is not decided here.
