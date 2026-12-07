`check_manifest` of `scripts/hardware-lane.py` refuses a profile that
declares `kill` on more than one role and names the roles in its refusal.
The kill marker keeps its name, `killed-<episode>.json`. With the rule that
keeps the kill profile in the manifest's last place, a manifest the check
admits holds one kill role at most, so one role writes, and one role can
remove, the kill marker of an episode. A case of
`scripts/test-hardware-lane.py` gives a second role of the committed kill
profile the same `kill` and reads the refusal from `run` and from `sweep`,
which stops ahead of its custody directory. Reason: `Lane.kill` names the
marker by the episode alone, and a sweep gives every role the same episode
and the same custody directory. Two kill roles of one profile would write
one file, and each removes it where its own kill is withheld: where the
group ended ahead of the SIGKILL, and where a lane signal stands once the
marker is written. A kill withheld in one role would then take the marker
that guards the host the other role killed, and the next sweep would find
no marker and run on that host. The other cure names the marker by role,
`killed-<episode>-<role>.json`, so that each role removes its own. It
would let a profile kill two owners in one episode, which no profile
declares. It costs more than the rule: an operator looks for a new name
and clears one marker for each killed role, and a role's name, which the
check holds to no pattern today, becomes part of a file name and needs
one, with a separator that no episode can hold. The refusal changes
nothing that runs: the committed manifest kills one role and passes. The
refusal is wider than the hazard, since two kill roles on two hosts have
two custody directories and the check cannot see which roles share a host.
A profile that needs two kills lifts this rule in the change that names
the marker by role.
