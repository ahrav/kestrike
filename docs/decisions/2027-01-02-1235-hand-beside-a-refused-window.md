# 2027-01-02. A Headroom stage whose window met a refused victim asks for no more work, and the hand takes its turn where units are short

The window by place names a resident to evict, and the removal refuses it
with `Replacing` while an upload of its key is open. The window keeps its
position, as the record `placeable-headroom-evicts-until-whole-charges-free`
has it: each later call names that victim again, no second position is
named, and behind the upload's end the same window takes its victims.

Two things change in the Headroom stage (`headroom_stage` of
`crates/kestrike/src/storage/maintain.rs`).

1. Behind such a refusal the stage is done and asks for no more work,
   whatever it evicted ahead of the refusal. It asked for more where an
   earlier step of the same call had evicted. Reason: what is left of the
   position waits for the upload's end, so the owner rests at most
   `MAINTAIN_REST_US` ahead of the next try. Each other stage reports its
   own work as before, the Certify stage among them, whose certificate
   covers that resident in a later call.
2. Where the same reading has the volume short of units, the policy's hand
   goes on in that stage, in that call alone, as in a call of its own, and
   ends once the units meet their mark. This adds to the entry of
   2026-12-28 in [Decisions](../DECISIONS.md) that opens "Under the low-unit
   mark a short Headroom call goes to the window by place": the hand kept
   such a call while the window rests, and a refused window kept it from the
   hand for as long as the upload stayed open. Reason: fills that need no
   run took the free units down to the reserve and were then refused. Where
   the units meet their mark and the kept run alone is short, the hand
   evicts nothing.

Given up: a form in which the window set the refused resident aside and
named another position of the same span, and a second one that did so only
while an upload waits for a run and behind the return of what the window had
evicted. Each gives a fill its run beside the open upload. Three judges were
asked about each form. Each clause below was held for one that the code can
keep by at least one of them at the first form, and all three turned the
second form down. The clauses are those of the record
`placeable-headroom-evicts-until-whole-charges-free` that name no second
window while a victim stands or an extent of the window is in flight, that
have each later call name the refused victim again, and that have the call
report no more work. Each form does what those clauses forbid, so the
clauses stand.

Limit: a PUT that needs a run of free units is refused once its wait ends
while another open upload holds the first object that the window would evict,
and so is a PUT that waits while its own key's older object is that victim.
That holds until the upload that holds the object ends, at its deadline of
30 s at the latest (`max_wait_us` of the plan); a PUT waits for room for
60 ms (`run_wait_us` of the plan).

Limit: a call whose steps fund one removal step alone leaves the hand no
turn. An owner that goes by the marks gives such calls while its volume
stands in no need, as `OwnerConfig::need` reads it, and no PUT waits for
room. The volume stands in need once the free units lie under half their
mark.
