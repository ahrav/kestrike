# The retention check has a second judge that no history is graded by

On 2027-01-01 we chose to keep a second judge of the retention rules
in the tests, `oracle/retention_definition.rs`, beside the check in
`oracle/retention.rs`.

Reason: the check decides which captured entries a recovery owed from
bounded searches, and it gave wrong words on short histories in both
directions. A reader of the check alone found some of them by hand. A
plain recursion over every legal order finds them by count, and it was
written apart from the check so that the two can disagree.

- The check is the judge. Every history of the repository is graded by
  it alone. The definition is asked by its comparison alone.
- The definition cannot take the check's place: it has no memo and no
  bound, so more than a few overlapping operations are out of its reach.
- The comparison registers how many histories the two part on. Each such
  number but one is owed a repair in the check: the wrong passes, the wrong
  failures, the histories that both fail by another rule or another row of a
  retained set, and those on which the check's word changes with the storage
  order. The one left counts the histories that both fail while the check
  names another rule or row of the key model. It is owed none, since the
  check asks that model first. No such number says that the check is right on
  the other histories. On a history that breaks the recorder's rule in the
  definition's documentation, neither word says what the product did. A
  change that moves a number registers the new one and says why it moved.
- Where the two disagree on one history, the rules in the definition's
  documentation decide which one is wrong.

The definition goes when the check goes. A third judge needs an entry of
its own.
