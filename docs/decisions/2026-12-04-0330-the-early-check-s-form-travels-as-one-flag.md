The early check's form travels as one flag, `closing`,
from `Binder::preflight` through `Host::check_unused_through` to
`Host::opened_through` and `Host::registered_through`, and the walk's
`ended` takes its guard as an option. Reason: the other shape, each
reading split into its rounds and its closing guard as two calls that
the check composes, moves the walk's state between two calls and
touches every caller of the three readings; the flag touches four
functions and one test call. The debt it leaves: two functions forward
the flag without reading it. A form of the guard that shares one wait
among the three readings needs the split and should take it then. No
ticket is published for it: this run has no approver, and its report
holds the draft.
