The readiness check counts a `]:` inside a code span, where no unescaped
`[` of that span stands ahead of it, beside the `]:` it reads on a line
without its code spans, and keeps that second reading. Reason: the page
reads a link definition ahead of the code spans of its line, so a label
that opens ahead of a span can end inside it, and a dead link to a source
file then read as plain text. Reading `]:` on the line as written alone
would close that too, and would also admit a line whose `]:` stands only
once a span between the bracket and the colon is taken out, which the
check refuses today. No page reads a definition there, but the change
corrects one missed form and widens no admission.
