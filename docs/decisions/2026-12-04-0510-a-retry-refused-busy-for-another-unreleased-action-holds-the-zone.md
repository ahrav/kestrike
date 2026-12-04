A retry that another unreleased action of the gate
refuses `Busy` holds the zone. `Gate::retry` reads `Held` with `Busy` where
another unreleased action holds the retry's host, or its transfer's target,
as its own host or as its transfer's target, and waits in `Verifying`, as
before, where the host's own report shows an exit or a roll in progress.
Reason: a rebuilt log can leave two unreleased actions on one host, which
no admission does. Where both resumed in place, each retry was refused for
the other on every tick and the gate read `Verifying`: no admission, no
halt and no hold alarm, for as long as both rows stood. Two other forms
were weighed. A rebuild that refuses such a log stops a reconciler at its
start. A hold only for a second restart of the retry's own host leaves the
same wait where one of the two actions is a transfer from the host or onto
it. The reason stays `Busy` and no reason is added: its text names a
host's unverified action, nothing emitted `Held` with `Busy` before, and
the status schema accepts the pair.
