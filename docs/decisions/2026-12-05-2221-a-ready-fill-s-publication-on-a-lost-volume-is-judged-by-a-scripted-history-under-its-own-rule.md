A sweep judges a ready fill's publication on a lost volume through four scripted histories of
`crates/kestrike/src/net/world_tests/histories/lost_publications.rs` and one new rule text, "a ready fill
was published on a lost volume": `lp1-ready-fill-on-a-lost-volume` makes a local fill ready, unwinds a
second fill's write submit in the driver, which loses the volume, and asks the owner to publish the ready
fill; `lp1-ready-fill-on-a-live-volume` runs the same fills with no unwind and reads the published object
exactly; `lp1-ready-fill-judged-as-published` is the control, whose judgment is handed a publication; and
`lp1-ready-fill-on-a-live-volume-judged-as-lost` is the falsifier of the loss premise, which ends
unsuccessful under it. The stored plant `r06-lost-publication` names the first history in `expected` and its `miss_cause` is null. The
judgment has one clause, a publication breaks the rule, and any refusal leaves the judged mark; the loss
premise is read after the owner's answer; the histories publish through `Owner::publish_fill`, the local
path, and not through a client's upload. Reason: the property is the module documentation of
`crates/kestrike/src/storage/publication.rs`, which the check ahead of the authority check in
`WritableFill::publish` enforces, and no profile, control or history published a fill after a loss, so no
sweep ran the refusal. A refusal other than `Lost` publishes nothing and answers no client falsely, so it is
outside this rule, and a second clause for it would need a second text and control. The premise's place
decides nothing the judged call meets: the unwound submit withdrew the storage's readiness attempt as it
unwound, a withdrawal by `Volume::is_lost` leaves a withheld attempt as it is, and a publication does not
read the readiness word. The premise is read once, after the answer. The head publishes nothing on a lost
volume, so the control cannot reach a real publication
there without a change of production code and takes the planted answer, as the control of the old-right
family takes a planted ending. The judgment counts only on a lost volume, so the premise has a case of its
own: with the premise always formed, the falsifier's publication on a live volume would read as the
rule's violation. The local path runs the same check as the wire path with five steps; the
put service's record of the loss from a `Lost` refusal stays without a history of its own, and the unit
test `net::put_tests::an_owner_loss_before_the_last_write_terminal_publishes_nothing` holds it.
