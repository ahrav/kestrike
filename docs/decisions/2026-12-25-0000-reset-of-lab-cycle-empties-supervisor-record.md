# 2026-12-25. A reset of a lab cycle empties the supervisor's record and the open file in place and removes neither; `init` and `reset` reserve both names.

Reason: a supervisor that runs across a reset keeps a descriptor of the record, so a removed record would take its later lines where no name links them; an emptied one takes them at its start. A file with more than one link is refused, since a second name of it would lose its bytes.
