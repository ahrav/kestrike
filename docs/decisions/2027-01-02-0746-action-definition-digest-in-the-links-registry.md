# 2027-01-02. The row of a TLA+ action in the links registry records the digest of the action's definition in an anchor on the row's own model

`model-links check` held the name of an action to the body of `Next`, to the coverage of the runner's
completing cases and to one row, and compared no text of its definition, so a body emptied under its name
passed. Each row of a TLA+ model in `verification/models/links.json` now holds an anchor whose `path`
is the row's model, whose `quote` is the name of the action and whose `digest` is that of
`Definitions::reading` of `crates/kestrike-tools/src/tla_check/definitions.rs`: the text of the action's definition and of each one of the same module that the function follows from it by name, by the rule that its doc states. The check refuses a row without that
digest and one whose digest differs. The first digest of each row was written by a command from the tool's own print. It records the definitions as they stood, and no new reading of a row against them. What stays out of the digest can change under a pass: an extended or an instanced module, a definition that an instance takes for a name that its `WITH` leaves out, the module's constants, variables and assumptions, and the configuration. Before a new digest is recorded, the old text is read beside the text of the tree that the check read, which
at a push is the pushed tip's and not the one that the person stands in. The tool's help gives the commands.

The digest stands in an anchor and in no member of its own. Reason: the registry's reader,
`crates/kestrike-tools/src/links/registry.rs`, lies on a path that the chaos contract freezes and refuses a
member that it does not know, and an anchor holds a path, a name and a digest already. A row with an
`abstraction` therefore holds `anchors` as well, and the rule on both or neither of the two reads the
anchors on the code alone.

The text is compared by its tokens and its junction lists and not by its lines. Reason: a change of comments
or blanks changes what TLC reads only where it changes a token, as a blank inside `/\` or inside a string
does, or moves a token to another side of the column of a list of conjuncts or disjuncts. The text holds
both, and it drops every other blank and each comment.

The rows of `quint/siblings.qnt` hold no such digest: the Quint runner judges that model.
