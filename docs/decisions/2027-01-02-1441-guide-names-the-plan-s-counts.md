# 2027-01-02. The hosted client's guide names the plan's field for each count of an owner

`docs/agents/hosted-client.md` stated in numbers how many puts, gets and
session slots a planned owner gives a client, and each change of the plan
made one of those sentences false. The guide now names the field of
`Requests` in `crates/kestrike/src/host/plan.rs` that holds each count and
says how `Requests::of` makes it, in words that hold for every kind of
volume. It keeps a number only where a constant fixes it, and names that
constant. No call of the runtime and no line of an owner shows a client
these counts: the session READY carries a session's slots and a client's
places for puts to the client's runtime, which holds its requests to them.
The figures of each kind stay in `docs/sizing.md`, under "What a client
reaches", where the cases of `crates/kestrike/src/host/plan_sizing_tests.rs`
write the page's sentences from the plan's own values. So the counts stand
in one page that a case holds to the plan, and the guide points there.
