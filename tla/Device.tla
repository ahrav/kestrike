------------------------------- MODULE Device -------------------------------
(* The device behind one single-reach shard. The identity mode ties saved *)
(* bytes to their device and generation. The loss mode ties a successor  *)
(* generation to evidence and orders its acknowledgment after old windows. *)
(*                                                                         *)
(* The shard record holds the generation, the label (none, pending or      *)
(* committed, with its format ID) and a version that every record write    *)
(* raises by one. Two devices can stand under the one device name. Each    *)
(* holds two root slots, blank or carrying a format ID, and the saved      *)
(* state written to it, tagged with the device and the generation of the   *)
(* tenure that wrote it. The owner is one process: it attaches the device  *)
(* under the name, decides on the label and the roots, and then enrolls    *)
(* the device, serves from it, or ends held with OtherDevice or            *)
(* BlankDevice. An enrollment records the label pending under a freshly    *)
(* drawn ID, writes that ID to the two root slots one at a time, and       *)
(* commits the label. Any step may be the attempt's last: Stop ends the    *)
(* process, and the next attempt decides from the record and the roots.    *)
(* A process that stops ahead of its enrollment's first RESET root can     *)
(* leave that write with the device. LateFormat lands it at any later      *)
(* step, also behind a later attach and behind the next enrollment's       *)
(* roots, and it changes that one slot. No measurement shows that a device *)
(* lands a write behind a later attach; the step states what the open      *)
(* decides where one does. Under a committed label the open takes a device *)
(* whose valid roots all carry the label's ID, and a device with one root  *)
(* of the label's ID beside a root of an ID drawn earlier.                 *)
(*                                                                         *)
(* A decider reads the record and later writes the successor: the next     *)
(* generation with the label cleared, at the exact version of its read. A  *)
(* second decider on that version loses. The successor write clears the    *)
(* record's checkpoint and saved-state names with the label; the model     *)
(* holds saved state on the devices alone, so the cleared label stands for *)
(* all three. A tenure that is serving, or enrolling with a RESET root     *)
(* still to write, when the successor write commits runs on as an old      *)
(* tenure: it writes to its device and it writes no record. Those writes   *)
(* stand for commands the old tenure issued that land late. The attach of  *)
(* a device ends every old tenure on that device, which is the controller  *)
(* reset of the connect, and a superseded enrollment ends with its second  *)
(* RESET root. The invariants are checked under the provider's statement,  *)
(* PredecessorEnded, which the model reads as a premise on serving: an old *)
(* tenure serves nothing, so every serve is the owner's under the record's *)
(* generation. Where the statement is false the old owner serves until its *)
(* next record read; the model has no step for that read, so an old tenure *)
(* serves until its device is attached again, and that serve breaks        *)
(* ServedWhereWritten.                                                     *)
(*                                                                         *)
(* In identity mode a decider may read at any time, including while an    *)
(* old tenure writes. The serving claim there takes PredecessorEnded as a *)
(* premise. Loss mode checks the two evidence forms and the wait against  *)
(* record windows. Each mode holds the other projection unchanged.        *)
(*                                                                         *)
(* In identity mode a label write is one step with the read it rests      *)
(* on, which the exact-version write gives it, and a superseded enrollment *)
(* cannot commit because the successor write ends it as the owner.         *)
(* Sessions are outside the model, so a pending label's own root resets    *)
(* over without the StaleSession refusal, and the attach writes no record: *)
(* the returning owner's bump, which races a decider on one read version,  *)
(* has no step, and a decider whose read precedes an attach may still      *)
(* commit. A root's generation is its writer's session, each tenure that   *)
(* writes a root of an ID holds the label of that ID, and sessions rise    *)
(* from tenure to tenure, so of two roots with different IDs the root of   *)
(* the ID drawn later stands higher: the model orders roots by their IDs.  *)
(* A root slot changes only by a RESET root of an enrollment: a slot       *)
(* that turns invalid or unreadable beside a valid one, and an operator    *)
(* who clears the root slots, have no step, so a device enrolls at most    *)
(* once. An enrollment's second RESET root that lands late carries the ID  *)
(* its first root left, which a resumed enrollment writes again, so the    *)
(* model lands the first root alone. A process that resumes with no open   *)
(* is left out: every tenure here starts at an attach. A device has the    *)
(* two nominal root slots alone, and a blank slot stands for zeros: the    *)
(* code ends an open SlotUnreadable at a slot of other bytes that holds no *)
(* root, beside no valid root of the committed label's ID. Two write-backs *)
(* of the record have no step, the one ahead of a retirement and the one   *)
(* ahead of a claim: each raises the version and changes no field.         *)
EXTENDS Integers, Sequences

CONSTANTS
    Devices,   \* the devices that can stand under the name, positive numbers
    Gens,      \* the record's generations, from 0
    Ids,       \* format IDs, drawn in order from 1
    Deciders,  \* the readers that may write a successor
    PredecessorEnded, \* the provider's statement in the identity mode
    LossMode, MaxE, Window, Dwell, Hold, Horizon, MaxStops, Reach

\* 0 stands for the absent device and the blank slot, an ID is its place in
\* the order of the draws, and the generations run from 0 without a gap.
ASSUME /\ 0 \notin Devices
       /\ \A i \in Ids : i > 0 /\ (i > 1 => i - 1 \in Ids)
       /\ 0 \in Gens /\ \A g \in Gens : g > 0 => g - 1 \in Gens
       /\ PredecessorEnded \in BOOLEAN

First == CHOOSE d \in Devices : \A e \in Devices : d <= e
Last == CHOOSE g \in Gens : \A h \in Gens : h <= g
Slot == Ids \cup {0}
Tag == [dev : Devices, gen : Gens]
\* An old tenure is an enrollment with a RESET root still to write, or a
\* tenure that was serving. `wrote` counts an enrollment's roots and is 0
\* once the tenure serves.
Tenure == [gen : Gens, dev : Devices, stage : {"drawn", "live"}, id : Ids, wrote : 0..1]
Held == {"other", "blank"}
Down == [stage |-> "down", dev |-> 0, wrote |-> 0]
NoRead == [on |-> FALSE, ver |-> 0, gen |-> 0]

\* rec: the shard record; disk: each device's root slots and saved state;
\* mount: the device under the name; own: the owner process; old: the old
\* tenures whose writes can still land; dec: each decider's read; born: the
\* generation each drawn ID was drawn in; home: the devices each generation
\* enrolled; served: every state served; late: the first RESET roots that
\* stopped enrollments left with their devices. The length of born numbers
\* the next ID; its entries and home are read by the invariants alone.
VARIABLES rec, disk, mount, own, old, dec, born, home, served, late
identityVars == <<rec, disk, mount, own, old, dec, born, home, served, late>>

VARIABLES r, mounted, power, former, park, report, listing, receipt, reads,
          n, stops, clock, flip, acked, reopened
lossVars == <<r, mounted, power, former, park, report, listing, receipt, reads,
              n, stops, clock, flip, acked, reopened>>
vars == <<identityVars, lossVars>>

IdentityRun == ~LossMode
LossRun == LossMode /\ UNCHANGED identityVars

\* The format IDs the valid roots of device `d` carry; none on a blank device.
Valid(d) == {disk[d].roots[1], disk[d].roots[2]} \ {0}
\* The ID of the highest valid root of device `d`, the root an open takes.
Top(d) == {i \in Valid(d) : \A j \in Valid(d) : j <= i}
\* One root of device `d` carries the label's ID and the other an ID drawn
\* earlier: the label's root stands above a root that landed late.
Outranks(d) ==
    \E slot \in 1..2 : disk[d].roots[slot] = rec.id /\ disk[d].roots[3 - slot] \in 1..(rec.id - 1)
\* The roots of device `d` carry the committed label.
Carries(d) == Valid(d) = {rec.id} \/ Outranks(d)
\* A RESET root clears the saved state the earlier roots named.
Reset(d, slot, i) == [disk EXCEPT ![d] = [roots |-> [@.roots EXCEPT ![slot] = i], saved |-> {}]]
\* Device `d` after a tenure of generation `g` saved state on it.
Saved(d, g) == [disk EXCEPT ![d].saved = @ \cup {[dev |-> d, gen |-> g]}]
\* State `x` served from device `d`, stamped with the record's generation at
\* the serve and the ID of the root the serve stands under.
Entry(d, x) == [dev |-> d, tag |-> x, gen |-> rec.gen, ids |-> Top(d)]

IdentityTypeOK ==
    /\ rec \in [gen : Gens, label : {"none", "pending", "committed"}, id : Slot, ver : Nat]
    /\ disk \in [Devices -> [roots : Slot \X Slot, saved : SUBSET Tag]]
    /\ mount \in Devices
    /\ own \in [stage : {"down", "open", "drawn", "live"} \cup Held, dev : Devices \cup {0}, wrote : 0..2]
    /\ old \subseteq Tenure
    /\ dec \in [Deciders -> [on : BOOLEAN, ver : Nat, gen : Gens]]
    /\ born \in Seq(Gens)
    /\ home \in [Gens -> SUBSET Devices]
    /\ served \subseteq [dev : Devices, tag : Tag, gen : Gens, ids : SUBSET Ids]
    /\ late \subseteq [dev : Devices, id : Ids]

IdentityInit ==
    /\ rec = [gen |-> 0, label |-> "none", id |-> 0, ver |-> 0]
    /\ disk = [d \in Devices |-> [roots |-> <<0, 0>>, saved |-> {}]]
    /\ mount = First
    /\ own = Down
    /\ old = {}
    /\ dec = [k \in Deciders |-> NoRead]
    /\ born = <<>>
    /\ home = [g \in Gens |-> {}]
    /\ served = {}
    /\ late = {}

\* The owner attaches the device under the name. The connect resets the
\* controller, so no old tenure's command completes on that device after it.
Attach ==
    /\ IdentityRun
    /\ own.stage = "down"
    /\ own' = [stage |-> "open", dev |-> mount, wrote |-> 0]
    /\ old' = {t \in old : t.dev # mount}
    /\ UNCHANGED <<rec, disk, mount, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* No label or a pending one, and two invalid roots: the owner draws a fresh
\* ID and records it pending, in place of an earlier pending ID. Every
\* generation of a run draws from the one pool `Ids`: once its last ID is
\* drawn, an open that needs a fresh one has no Draw step and ends by Stop.
\* That end is the model's bound and stands for no refusal of a device.
Draw ==
    /\ IdentityRun
    /\ own.stage = "open"
    /\ rec.label \in {"none", "pending"} /\ Valid(own.dev) = {}
    /\ Len(born) + 1 \in Ids
    /\ rec' = [rec EXCEPT !.label = "pending", !.id = Len(born) + 1, !.ver = @ + 1]
    /\ born' = Append(born, rec.gen)
    /\ own' = [own EXCEPT !.stage = "drawn"]
    /\ UNCHANGED <<disk, mount, old, dec, home, served, late>>
    /\ UNCHANGED lossVars

\* A pending label, at least one valid root, and every valid root carries
\* the label's ID: the generation's own
\* interrupted enrollment, which resets over the roots and commits.
Resume ==
    /\ IdentityRun
    /\ own.stage = "open"
    /\ rec.label = "pending" /\ Valid(own.dev) = {rec.id}
    /\ own' = [own EXCEPT !.stage = "drawn"]
    /\ UNCHANGED <<rec, disk, mount, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* The enrollment writes its next RESET root with exactly the pending ID.
Format ==
    /\ IdentityRun
    /\ own.stage = "drawn" /\ own.wrote < 2
    /\ disk' = Reset(own.dev, own.wrote + 1, rec.id)
    /\ own' = [own EXCEPT !.wrote = @ + 1]
    /\ UNCHANGED <<rec, mount, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* Both RESET roots persist: the label commits, and the tenure serves. `home`
\* gathers every device a generation enrolled, so a second enrollment in one
\* generation is a replacement the invariant sees.
Commit ==
    /\ IdentityRun
    /\ own.stage = "drawn" /\ own.wrote = 2
    /\ rec' = [rec EXCEPT !.label = "committed", !.ver = @ + 1]
    /\ home' = [home EXCEPT ![rec.gen] = @ \cup {own.dev}]
    /\ own' = [own EXCEPT !.stage = "live", !.wrote = 0]
    /\ UNCHANGED <<disk, mount, old, dec, born, served, late>>
    /\ UNCHANGED lossVars

\* A committed label, and the roots carry it: every valid root carries the
\* label's ID, or one does beside a root of an ID drawn earlier. The tenure
\* serves.
Admit ==
    /\ IdentityRun
    /\ own.stage = "open"
    /\ rec.label = "committed" /\ Carries(own.dev)
    /\ own' = [own EXCEPT !.stage = "live"]
    /\ UNCHANGED <<rec, disk, mount, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* A valid root under no label, a valid root of another ID under a pending
\* one, or roots that do not carry a committed one: the open ends held with
\* OtherDevice and writes nothing.
RefuseOther ==
    /\ IdentityRun
    /\ own.stage = "open"
    /\ Valid(own.dev) # {}
    /\ \/ rec.label = "none"
       \/ rec.label = "pending" /\ Valid(own.dev) # {rec.id}
       \/ rec.label = "committed" /\ ~Carries(own.dev)
    /\ own' = [own EXCEPT !.stage = "other"]
    /\ UNCHANGED <<rec, disk, mount, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* Two blank slots, each of zeros alone, under a committed label: the open
\* ends held with BlankDevice and writes nothing.
RefuseBlank ==
    /\ IdentityRun
    /\ own.stage = "open"
    /\ rec.label = "committed" /\ Valid(own.dev) = {}
    /\ own' = [own EXCEPT !.stage = "blank"]
    /\ UNCHANGED <<rec, disk, mount, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* The owner of the current generation saves state on its device.
Save ==
    /\ IdentityRun
    /\ own.stage = "live"
    /\ disk' = Saved(own.dev, rec.gen)
    /\ UNCHANGED <<rec, mount, own, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* The owner of the current generation serves saved state `x` of its device.
Serve(x) ==
    /\ IdentityRun
    /\ own.stage = "live"
    /\ x \in disk[own.dev].saved
    /\ served' = served \cup {Entry(own.dev, x)}
    /\ UNCHANGED <<rec, disk, mount, own, old, dec, born, home, late>>
    /\ UNCHANGED lossVars

\* The owner process ends at any step: a crash, a withdrawal or a release.
\* An enrollment that ends ahead of its first RESET root leaves that write
\* with the device or leaves none.
Stop ==
    /\ IdentityRun
    /\ own.stage # "down"
    /\ own' = Down
    /\ \/ late' = late
       \/ /\ own.stage = "drawn" /\ own.wrote = 0
          /\ late' = late \cup {[dev |-> own.dev, id |-> rec.id]}
    /\ UNCHANGED <<rec, disk, mount, old, dec, born, home, served>>
    /\ UNCHANGED lossVars

\* A first RESET root that a stopped enrollment left with its device lands
\* in the first slot, at any later step. The write changes that slot alone,
\* and the saved state stays as it is.
LateFormat ==
    /\ IdentityRun
    /\ \E w \in late :
          /\ disk' = [disk EXCEPT ![w.dev].roots[1] = w.id]
          /\ late' = late \ {w}
    /\ UNCHANGED <<rec, mount, own, old, dec, born, home, served>>
    /\ UNCHANGED lossVars

\* The steps of an old tenure behind the successor write, each under the
\* generation it held. Each stands for a command the old tenure issued that
\* lands late, until the attach of its device resets the controller. A
\* superseded enrollment writes its next RESET root, and ends with its second.
OldFormat ==
    /\ IdentityRun
    /\ \E t \in old :
          /\ t.stage = "drawn"
          /\ disk' = Reset(t.dev, t.wrote + 1, t.id)
          /\ old' = (old \ {t}) \cup (IF t.wrote = 1 THEN {} ELSE {[t EXCEPT !.wrote = 1]})
    /\ UNCHANGED <<rec, mount, own, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* An old tenure that was serving saves state on its device.
OldSave ==
    /\ IdentityRun
    /\ \E t \in old : t.stage = "live" /\ disk' = Saved(t.dev, t.gen)
    /\ UNCHANGED <<rec, mount, own, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* The provider's statement says the predecessor's processes have ended. The
\* model reads it as a premise on serving: where it holds, an old tenure
\* serves nothing, and its late writes still land through OldFormat and
\* OldSave. Where it is false, an old tenure that was serving serves saved
\* state of its device with the record at a later generation.
OldServe ==
    /\ IdentityRun
    /\ ~PredecessorEnded
    /\ \E t \in old : /\ t.stage = "live"
                      /\ \E x \in disk[t.dev].saved : served' = served \cup {Entry(t.dev, x)}
    /\ UNCHANGED <<rec, disk, mount, own, old, dec, born, home, late>>
    /\ UNCHANGED lossVars

\* Another device, the other enrolled one or a blank one, takes the name.
Substitute ==
    /\ IdentityRun
    /\ mount = First
    /\ mount' \in Devices \ {First}
    /\ UNCHANGED <<rec, disk, own, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* The first device returns under the name.
Return ==
    /\ IdentityRun
    /\ mount # First
    /\ mount' = First
    /\ UNCHANGED <<rec, disk, own, old, dec, born, home, served, late>>
    /\ UNCHANGED lossVars

\* Decider `k` reads the record while a next generation exists.
Decide(k) ==
    /\ IdentityRun
    /\ ~dec[k].on
    /\ rec.gen + 1 \in Gens
    /\ dec' = [dec EXCEPT ![k] = [on |-> TRUE, ver |-> rec.ver, gen |-> rec.gen]]
    /\ UNCHANGED <<rec, disk, mount, own, old, born, home, served, late>>
    /\ UNCHANGED lossVars

\* The successor write: the generation after the one decider `k` read, with
\* the label cleared, at the exact version of that read, which makes the
\* generation read the record's own. A tenure that is serving, or enrolling
\* with a RESET root still to write, runs on as an old tenure.
Succeed(k) ==
    /\ IdentityRun
    /\ dec[k].on
    /\ dec[k].ver = rec.ver
    /\ rec' = [gen |-> dec[k].gen + 1, label |-> "none", id |-> 0, ver |-> rec.ver + 1]
    /\ dec' = [dec EXCEPT ![k] = NoRead]
    /\ IF own.stage \in {"drawn", "live"}
       THEN /\ old' = IF own.stage = "drawn" /\ own.wrote = 2 THEN old
                      ELSE old \cup {[gen |-> rec.gen, dev |-> own.dev, stage |-> own.stage,
                                      id |-> rec.id, wrote |-> own.wrote]}
            /\ own' = Down
       ELSE UNCHANGED <<own, old>>
    /\ UNCHANGED <<disk, mount, born, home, served, late>>
    /\ UNCHANGED lossVars

\* Decider `k` finds the record at another version than its read: it loses,
\* rereads and retains.
Lose(k) ==
    /\ IdentityRun
    /\ dec[k].on
    /\ dec[k].ver # rec.ver
    /\ dec' = [dec EXCEPT ![k] = NoRead]
    /\ UNCHANGED <<rec, disk, mount, own, old, born, home, served, late>>
    /\ UNCHANGED lossVars

\* At the last generation an open that ended held stays held. Stop and
\* Attach leave every state a successor, so this stutter names the end of
\* the generations and is needed by no deadlock check.
Done ==
    /\ IdentityRun
    /\ rec.gen = Last
    /\ own.stage \in Held
    /\ UNCHANGED vars


-----------------------------------------------------------------------------
\* Every served state was written on the device that serves it and in the
\* record's generation at the serve. Saved state stays on the device it was
\* written to, so the generation is what a step can break.
ServedWhereWritten == \A s \in served : s.tag = [dev |-> s.dev, gen |-> s.gen]

\* A generation enrolls at most one device.
EnrollsOneDevice == \A g \in Gens : \A d, e \in home[g] : d = e

\* The record never stands below a generation that enrolled a device.
RecordNotBelowEnrolled == \A g \in Gens : home[g] # {} => g <= rec.gen

\* A generation serves only the one device it enrolled. So a device other
\* than the enrolled one is served only under another generation, and that
\* generation is a higher one.
ReplacementIsNewGeneration ==
    /\ \A s \in served : s.dev \in home[s.gen]
    /\ EnrollsOneDevice
    /\ RecordNotBelowEnrolled

\* No blank device is served, under a committed label or any other.
BlankNeverServed == \A s \in served : s.ids # {}

\* No device is served under a root that carries an ID drawn in another
\* generation than the record's at the serve, which is a lower one.
LowerRootsNeverServed == \A s \in served : \A i \in s.ids : born[i] = s.gen

SupersededNeverServed == BlankNeverServed /\ LowerRootsNeverServed

\* An open under a committed label ends held with OtherDevice only on a
\* device that holds no root of the label's ID.
LabelRootNeverRefused ==
    ~(own.stage = "other" /\ rec.label = "committed" /\ rec.id \in Valid(own.dev))

\* The label commits only in a step that starts with the second root of the
\* owner's device carrying the pending ID and the first root carrying that
\* ID or an ID drawn earlier, which a late RESET root leaves there.
CommitAfterBothRoots ==
    [][rec.label # "committed" /\ rec'.label = "committed"
         => /\ disk[own.dev].roots[2] = rec.id
            /\ disk[own.dev].roots[1] \in 1..rec.id]_vars


(* Loss evidence and the generation wait. This mode joins the successor
   write to the receipt, record windows and restart of the new owner. *)
Labels == {"none", "pending", "committed"}
Powers == {"live", "stopped", "terminated"}
Health == {"clear", "failed", "unread"}
Times == -1..(Horizon + Hold + Window)
Mark == [g : 1..2, dev : Devices, e : 0..MaxE, committed : BOOLEAN]
MarkOf(x) == [g |-> x.g, dev |-> x.dev, e |-> x.e,
              committed |-> x.label = "committed"]
NoPark == [e |-> 0, at |-> -1]
NoReport == [parked |-> NoPark, health |-> "absent"]
NoListing == "absent"
NoOld == [e |-> 0, until |-> -1, pre |-> FALSE, withdraw |-> FALSE,
          sent |-> -1, named |-> FALSE, preSend |-> FALSE]
NewDown == [phase |-> "down", label |-> "none", close |-> -1,
         sent |-> -1, until |-> -1]
NoReceipt == [via |-> "none", mark |-> [g |-> 1, dev |-> 1, e |-> 0, committed |-> FALSE]]
NoLossRead == [ver |-> -1, proof |-> NoReceipt]
NoFlip == [via |-> "none", e |-> 0, exact |-> FALSE, committed |-> FALSE]

LossInit ==
    /\ r \in {[g |-> 1, dev |-> 1, e |-> e, label |-> label, ver |-> 0] :
                 <<e, label>> \in {<<0, "none">>, <<1, "committed">>}}
    /\ mounted = 1 /\ power = "live" /\ clock = 0
    /\ former = IF r.e = 0 THEN NoOld ELSE [NoOld EXCEPT !.e = 1, !.until = Window, !.pre = TRUE]
    /\ park = NoPark /\ report = NoReport /\ listing = NoListing
    /\ receipt = NoReceipt /\ reads = [k \in Deciders |-> NoLossRead]
    /\ n = NewDown /\ stops = 0 /\ flip = NoFlip /\ acked = FALSE /\ reopened = FALSE

LossTypeOK ==
    /\ r \in [g : 1..2, dev : Devices, e : 0..MaxE, label : Labels, ver : 0..(2 * MaxE + 4)]
    /\ mounted \in Devices /\ power \in Powers /\ clock \in 0..Horizon
    /\ former \in [e : 0..MaxE, until : Times, pre : BOOLEAN, withdraw : BOOLEAN,
                sent : Times, named : BOOLEAN, preSend : BOOLEAN]
    /\ park \in [e : 0..MaxE, at : Times]
    /\ report \in [parked : [e : 0..MaxE, at : Times], health : Health \cup {"absent"}]
    /\ listing \in Powers \cup {NoListing, "unread"}
    /\ receipt \in [via : {"none", "opened", "instance"}, mark : Mark]
    /\ reads \in [Deciders -> [ver : -1..(2 * MaxE + 4),
                              proof : [via : {"none", "opened", "instance"}, mark : Mark]]]
    /\ n \in [phase : {"down", "bound", "gate"}, label : Labels,
              close : Times, sent : Times, until : Times]
    /\ stops \in 0..MaxStops /\ acked \in BOOLEAN /\ reopened \in BOOLEAN
    /\ flip \in [via : {"none", "opened", "instance"}, e : 0..MaxE,
                 exact : BOOLEAN, committed : BOOLEAN]

OldOpen == former.e > 0 /\ ~former.withdraw /\ clock < former.until
NewOpen == n.phase = "gate" /\ clock < n.until
NamesOld == r.g = 1 /\ r.e = former.e

Swap ==
    /\ LossRun
    /\ r.g = 1 /\ mounted' \in Devices \ {mounted}
    /\ UNCHANGED <<r, power, former, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

(* The wrong device can refuse a new attempt while the first device still
   has a former owner. Reopening the first device takes its released lock. *)
StartOld ==
    /\ LossRun
    /\ r.g = 1 /\ power = "live" /\ r.e < MaxE
    /\ mounted = r.dev => former.e = 0
    /\ r' = [r EXCEPT !.e = @ + 1, !.ver = @ + 1]
    /\ former' = IF mounted = r.dev THEN [NoOld EXCEPT !.e = r'.e] ELSE former
    /\ park' = IF mounted # r.dev THEN [e |-> r'.e, at |-> clock] ELSE park
    /\ UNCHANGED <<mounted, power, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

(* The running attempt commits its label in a step of its own, so a later
   attempt can be refused under a label that is not committed. Evidence
   reads only whether the label is committed: "none" covers pending here. *)
LabelOld ==
    /\ LossRun
    /\ former.e > 0 /\ NamesOld /\ r.label = "none"
    /\ r' = [r EXCEPT !.label = "committed", !.ver = @ + 1]
    /\ UNCHANGED <<mounted, power, former, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

StopOld ==
    /\ LossRun
    /\ former.e > 0 /\ former' = NoOld
    /\ UNCHANGED <<r, mounted, power, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

PowerChange ==
    /\ LossRun
    /\ power # "terminated"
    /\ power' \in Powers \ {power}
    /\ former' = IF power' = "live" THEN former ELSE NoOld
    /\ UNCHANGED <<r, mounted, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

(* The observation slots preserve their samples across changes of E or power. *)
SealReport ==
    /\ LossRun
    /\ r.g = 1 /\ report = NoReport
    /\ report' \in [parked : {park}, health : IF Reach = "instance" THEN {"clear"} ELSE Health]
    /\ UNCHANGED <<r, mounted, power, former, park, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

ListInstance ==
    /\ LossRun
    /\ r.g = 1 /\ listing = NoListing
    /\ listing' \in {power, "unread"}
    /\ UNCHANGED <<r, mounted, power, former, park, report, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

DiscardObservations ==
    /\ LossRun
    /\ report # NoReport \/ listing # NoListing
    /\ report' = NoReport /\ listing' = NoListing
    /\ UNCHANGED <<r, mounted, power, former, park, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

Claimable == r.g = 1 /\ (receipt.via = "none" \/ receipt.mark # MarkOf(r))

ClaimOpened ==
    /\ LossRun
    /\ Claimable /\ listing = "live"
    /\ report.parked.e > 0
    /\ report.parked.e = r.e
    /\ r.label = "committed" => clock >= report.parked.at + Dwell
    /\ Reach = "instance" \/ report.health \in {"clear", "failed"}
    /\ receipt' = [via |-> "opened", mark |-> MarkOf(r)]
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, reads,
                  n, stops, clock, flip, acked, reopened>>

ClaimInstance ==
    /\ LossRun
    /\ Claimable
    /\ listing = "terminated"
    /\ Reach = "instance" \/ report.health = "failed"
    /\ receipt' = [via |-> "instance", mark |-> MarkOf(r)]
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, reads,
                  n, stops, clock, flip, acked, reopened>>

(* A created replacement retains the judge's mark. Each decider checks that
   mark on the record it reads and holds the read version for the CAS. *)
ReadSuccessor(k) ==
    /\ LossRun
    /\ r.g = 1 /\ receipt.via # "none" /\ reads[k] = NoLossRead
    /\ receipt.mark = MarkOf(r)
    /\ reads' = [reads EXCEPT ![k] = [ver |-> r.ver, proof |-> receipt]]
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt,
                  n, stops, clock, flip, acked, reopened>>

CommitSuccessor(k) ==
    LET proof == reads[k].proof IN
    /\ LossRun
    /\ r.g = 1 /\ reads[k] # NoLossRead
    /\ reads[k].ver = r.ver
    /\ r' = [g |-> r.g + 1, dev |-> 2, e |-> 0, label |-> "none", ver |-> r.ver + 1]
    /\ flip' = [via |-> proof.via, e |-> r.e, exact |-> proof.mark = MarkOf(r),
                committed |-> r.label = "committed"]
    /\ reads' = [reads EXCEPT ![k] = NoLossRead]
    /\ report' = NoReport /\ listing' = NoListing /\ park' = NoPark /\ receipt' = NoReceipt
    /\ UNCHANGED <<mounted, power, former, n, stops, clock, acked, reopened>>

DropSuccessor(k) ==
    /\ LossRun
    /\ reads[k] # NoLossRead
    /\ reads[k].ver # r.ver
    /\ reads' = [reads EXCEPT ![k] = NoLossRead]
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt,
                  n, stops, clock, flip, acked, reopened>>

OldSend ==
    /\ LossRun
    /\ former.e > 0 /\ ~former.withdraw /\ former.sent = -1
    /\ former' = [former EXCEPT !.sent = clock, !.named = NamesOld, !.preSend = r.g = 1]
    /\ UNCHANGED <<r, mounted, power, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

(* A delayed naming answer can carry the value at send; its deadline still
   runs from send. Monotone attempts make the matching interval contiguous. *)
OldName ==
    /\ LossRun
    /\ former.sent >= 0 /\ former.named
    /\ former' = [former EXCEPT !.sent = -1, !.named = FALSE, !.preSend = FALSE,
                         !.until = former.sent + Window, !.pre = former.preSend]
    /\ reopened' = (reopened \/ (r.g = 2 /\ ~OldOpen /\ clock < former'.until))
    /\ UNCHANGED <<r, mounted, power, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked>>

OldOther ==
    /\ LossRun
    /\ former.sent >= 0 /\ ~NamesOld
    /\ former' = [NoOld EXCEPT !.e = former.e, !.withdraw = TRUE]
    /\ UNCHANGED <<r, mounted, power, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

OldUnread ==
    /\ LossRun
    /\ former.sent >= 0
    /\ former' = [former EXCEPT !.sent = -1, !.named = FALSE, !.preSend = FALSE,
                         !.until = IF former.sent > former.until - Window THEN -1 ELSE @]
    /\ UNCHANGED <<r, mounted, power, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

StartNew ==
    /\ LossRun
    /\ r.g = 2 /\ r.e < MaxE /\ n.phase = "down"
    /\ n' = [NewDown EXCEPT !.phase = "bound", !.label = r.label]
    /\ r' = [r EXCEPT !.e = @ + 1, !.ver = @ + 1]
    /\ UNCHANGED <<mounted, power, former, park, report, listing, receipt, reads,
                  stops, clock, flip, acked, reopened>>

CrossNew ==
    /\ LossRun
    /\ n.phase = "bound"
    /\ n' = [n EXCEPT !.phase = "gate", !.close = IF n.label = "none" THEN clock + Hold ELSE -1]
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt, reads,
                  stops, clock, flip, acked, reopened>>

NewSend ==
    /\ LossRun
    /\ n.phase = "gate" /\ n.sent = -1
    /\ n' = [n EXCEPT !.sent = clock]
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt, reads,
                  stops, clock, flip, acked, reopened>>

NewName ==
    /\ LossRun
    /\ n.sent >= 0
    /\ n' = [n EXCEPT !.sent = -1, !.until = IF n.sent > n.close THEN n.sent + Window ELSE @]
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt, reads,
                  stops, clock, flip, acked, reopened>>

(* The window gates the probes that return Unformatted, hence the first
   pending label. A restart reads the durable label and can skip the wait. *)
WritePending ==
    /\ LossRun
    /\ n.phase = "gate" /\ r.label = "none"
    /\ NewOpen
    /\ r' = [r EXCEPT !.label = "pending", !.ver = @ + 1]
    /\ UNCHANGED <<mounted, power, former, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

CommitLabel ==
    /\ LossRun
    /\ r.label = "pending" /\ NewOpen
    /\ r' = [r EXCEPT !.label = "committed", !.ver = @ + 1]
    /\ UNCHANGED <<mounted, power, former, park, report, listing, receipt, reads,
                  n, stops, clock, flip, acked, reopened>>

StopNew ==
    /\ LossRun
    /\ n.phase # "down" /\ stops < MaxStops
    /\ n' = NewDown /\ stops' = stops + 1
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt, reads,
                  clock, flip, acked, reopened>>

AckNew ==
    /\ LossRun
    /\ r.g = 2 /\ r.label = "committed" /\ NewOpen /\ ~acked
    /\ acked' = TRUE
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt, reads,
                  n, stops, clock, flip, reopened>>

Tick ==
    /\ LossRun /\ clock < Horizon /\ clock' = clock + 1
    /\ UNCHANGED <<r, mounted, power, former, park, report, listing, receipt, reads,
                  n, stops, flip, acked, reopened>>

Rest == LossRun /\ clock = Horizon /\ UNCHANGED lossVars

OpenedEndsRefusedAttempt == (LossMode /\ flip.via = "opened") => former.e # flip.e
InstanceEndsFormer == (LossMode /\ flip.via = "instance") => power = "terminated" /\ former.e = 0
SuccessorMatchesReceipt == (LossMode /\ r.g = 2) => flip.exact
OldWindowsUsePrecommitSends == (LossMode /\ r.g = 2 /\ OldOpen) => former.pre
NoConcurrentWindows == LossMode => ~(OldOpen /\ NewOpen)
AckAfterOldWindows == (LossMode /\ acked) => ~OldOpen
NoOpenedCommit == flip.via # "opened"
NoInstanceCommit == flip.via # "instance"
NoOldWindowBehindCommit == ~(r.g = 2 /\ OldOpen)
NoOldWindowBehindLabeledCommit == ~(flip.committed /\ OldOpen)
NoOldReopen == ~reopened
NoCompetingRead == ~(r.g = 2 /\ r.e = 0 /\ \E k \in Deciders :
                     reads[k].ver = r.ver - 1 /\ reads[k].proof.mark.e = flip.e)
NoAckAfterTwoStops == ~(acked /\ stops = MaxStops /\ n.label = "pending")

InactiveLoss == /\ r = 0 /\ mounted = 0 /\ power = 0 /\ former = 0 /\ park = 0
                /\ report = 0 /\ listing = 0 /\ receipt = 0 /\ reads = 0 /\ n = 0
                /\ stops = 0 /\ clock = 0 /\ flip = 0 /\ acked = 0 /\ reopened = 0
Init == IdentityInit /\ (IF LossMode THEN LossInit ELSE InactiveLoss)
TypeOK == IF LossMode THEN LossTypeOK ELSE IdentityTypeOK

Next ==
    \/ Attach \/ Draw \/ Resume \/ Format \/ Commit \/ Admit
    \/ RefuseOther \/ RefuseBlank \/ Save \/ Stop
    \/ \E x \in Tag : Serve(x)
    \/ OldFormat \/ OldSave \/ OldServe \/ LateFormat
    \/ Substitute \/ Return
    \/ \E k \in Deciders : Decide(k) \/ Succeed(k) \/ Lose(k)
    \/ Done
    \/ Swap \/ StartOld \/ LabelOld \/ StopOld \/ PowerChange
    \/ SealReport \/ ListInstance \/ DiscardObservations \/ ClaimOpened \/ ClaimInstance
    \/ \E k \in Deciders : ReadSuccessor(k) \/ CommitSuccessor(k) \/ DropSuccessor(k)
    \/ OldSend \/ OldName \/ OldOther \/ OldUnread
    \/ StartNew \/ CrossNew \/ NewSend \/ NewName \/ WritePending \/ CommitLabel \/ StopNew \/ AckNew
    \/ Tick \/ Rest

Spec == Init /\ [][Next]_vars

Safety == ServedWhereWritten /\ ReplacementIsNewGeneration /\ SupersededNeverServed
          /\ OpenedEndsRefusedAttempt /\ InstanceEndsFormer /\ SuccessorMatchesReceipt
          /\ OldWindowsUsePrecommitSends /\ NoConcurrentWindows /\ AckAfterOldWindows
=============================================================================
