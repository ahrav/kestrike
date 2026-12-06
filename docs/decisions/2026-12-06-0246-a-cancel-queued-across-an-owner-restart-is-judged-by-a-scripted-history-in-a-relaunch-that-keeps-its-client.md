A sweep judges a CANCEL queued under a session whose owner restarted through seven scripted histories of
`crates/kestrike/src/net/world_tests/histories/restarted_owners.rs`, one new rule text, "a lost session's CANCEL
was sent under its successor", and one new part of the single-owner world, `Mixed::relaunch_under_client`: a cold
relaunch that keeps client 0, with its session, its requests and its route, as the next incarnation's client 0.
`ro1-cancel-across-an-owner-restart` closes the owner, has the client admit a GET under the session it holds,
restarts the owner under the client and, in one step, has the client open a session, carries the handshake until
the restarted owner's READY waits at the client, and has the client cancel the GET and poll; a CANCEL the link
carries toward the owner from that poll on breaks the rule. `ro1-cancel-across-a-renumbered-restart` is the sibling
whose lost session carries another epoch number, `ro1-cancel-across-an-owner-restart-judged-as-sent` is the
control, and four falsifiers each leave one premise of the judgment unformed. The stored plant
`r04-session-generation` names the first history in `expected` and its `miss_cause` is null. The relaunch keeps the
client and not its link's state: once the dead incarnation's link state is judged and cleared, the state the next
incarnation's link 0 starts with takes its place behind the end the kept client holds, and the next owner starts on
a far end of that link. The handshake and the cancel run inside one step, with the world's bookkeeping for each
owner turn. Reason: the property is the obligation record `a-frame-of-an-ended-session-goes-unsent`, and no sweep
world kept a client across its owner's boot, so no run offered the client's send filter a frame of the active epoch
from before the session's first wire generation and the plant was missed with the cause `workload`. A link's
records are one incarnation's: the owner's datagram accounts are judged against its links' deliveries, and the link
audit and the capture cursors start empty at a relaunch, so a link that carried its state across two owners would
fail the accounts rule at the next boundary or need a baseline in each of those judgments; with the state replaced
only the client crosses, and every existing relaunch, history and profile runs the lines it ran. Moving the client
onto the next incarnation's link by replacing its transport would need a new accessor in `net/client.rs`, a
production file, and node lifecycle for a cell of the cluster world is a new capability of that world with its
generator and checker; both are larger. The frame needs the cancel between the READY's arrival and the poll that
takes it. A step that waited for the READY would race the controller's own poll of the client, and the run's
ending would change with the root, so the step that opens the session also carries the handshake and cancels, as
the regression's one caller does. The judgment has one clause, a CANCEL toward the owner from the cancel's poll on,
and three premises read from the client's activation count, its session table and the poll's own counts; the
premise that the poll activated a session keeps a CANCEL that left lawfully under the session the client still
held from reading as the violation. The family stands among the scenario histories, in the middle of each list,
so a history family added at a list's end joins as text.
`cluster-long` stays out of `expected` as before: the record's earlier evidence sentence stated that every traced
run of six profiles, the five expected and `cluster-long`, calls the planted `of_session` (a scratch trace there
panicked in all 454,807 `cluster-long` runs on the code of commit c6a14e9f1) and that the profile has no passing
run at the default counts. Such a profile gives no verdict, and with the `miss_cause` now null this entry holds
that reason. No sweep ran for these sentences: their figures are the record's earlier ones.
