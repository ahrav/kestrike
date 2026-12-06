`history_names` of `scripts/verify-receipts.py` reads the parameter list of a
history constructor to the parenthesis that closes it, counted over the
masked code, and takes the fn for a constructor where `-> History` follows
that parenthesis. The pattern before ended the list at its first closing
parenthesis, so a constructor with a tuple parameter, or with a parameter of
a fn pointer's type, was none, and none of the histories that it builds
resolved by name; a fn with `-> History` inside its list that returns another
type was read as one. No constructor of the tree holds a parenthesis in its
list, and `admit` resolves the 553 names it resolved. Reason: an intake row
names a history by its quoted name, and a name that does not resolve refuses
the row, so a constructor written with a tuple parameter refused every row
of its histories and failed the count of the self-test, where the cure
belongs in the reader and not in the constructor's signature.
