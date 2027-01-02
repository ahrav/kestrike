# 2027-01-02. The reconciler's executable, its configuration file and its unit file change as one pair, by one rename

A host of the zone reconciler holds its executable and its configuration
file in a directory of their own, a pair, below
`/usr/local/kestrike-reconciler/bin`. The pair's unit file names both by
their own paths there. An upgrade and a way back make a directory, run the
build's own `verdict` on the two files in it, write it out and rename a copy
of its unit file over `/etc/systemd/system/kestrike-reconciler.service`. The
service manager reads the file again, and the unit is restarted.
`docs/agents/reconciler.md` states the blocks under "Deployment", and step
11 of `docs/runbooks/failover/RB-activation.md` holds an install to them.

This replaces the order of the entry of 2026-12-27 in `docs/DECISIONS.md`
that opens "The reconciler's configuration file changes with its
executable, in two blocks a direction". Its refusals stand word for word: a
build of one format refuses a file of the other at exit 2. What goes is the
rename of the file followed by the install of the executable.

## Reason

The unit is enabled, and it does not start again behind exit 2. Under two
acts, one for each file, a boot between them meets a pair that refuses
itself, and the zone has no reconciler until a person comes. Either order
of the two acts leaves that moment. `install` leaves a second one: it takes
the name away, makes an empty file and then copies, so a boot inside it
finds no whole executable, or no whole unit file. The unit file names both
files already and a boot reads it whole, so its one rename has neither.

## What was chosen on the way

- **The command line of the unit holds the pair's own paths, and no link.**
  A link in it was the first form. The word `running-file` takes no digest
  at a link, step 11 refuses one at the unit's path, the comparison of step
  2 of RB-control-plane admits none in the compared path, and the census of
  a takeover shows no zone of a run whose file is reached through one. With
  the pair's own paths each of them keeps its words, and no program changes.
  The service manager then takes both names from one line, so no start can
  take the executable of one pair and the file of the other.
- **The unit file that a build ships stays as it is.** It names
  `/usr/local/bin/kestrike-reconciler` and
  `/etc/kestrike-reconciler/config.json`, and each pair holds a copy with
  that one line turned. The two former paths are links through `current`,
  for the commands of a person and a site's sudo rules. No start, no
  takeover and no comparison reads `current`.
- **The place has a directory of its own below `/usr/local`.** Step 2 of
  RB-control-plane takes a value of the file as the running unit's only
  where no directory above it changed since the start. Below
  `/usr/local/bin` each program that somebody installs would change one. The
  name `bin` gives the files the type `bin_t` under the targeted SELinux
  policy, by its rule for a directory of that name at any depth below
  `/usr`. That was read in the policy file, and no enforcing host was run.
- **A list of digests stands beside each pair.** The move reads it and
  changes nothing where a file of either pair changed since the later one
  was made, or where the unit file names a third pair. So an edit made
  between the two blocks is not lost, and nobody's pair is replaced unseen.
- **A way back is a move to the pair that the standing one was made from,**
  where no field was changed since. Otherwise it makes a pair of its own
  from the kept executable and the file that stands, so that a cap raised
  since goes back with it.
- **The unit is not stopped ahead of the rename,** since each start on the
  way is of a whole pair, so an install that fails leaves the service
  running as before. Two orders stop it first: one that leaves a build that
  was ruled out, and the put-back of step 11 behind a run that ended or onto
  such a build.
- **Where the build of the pair that stood was ruled out, the put-back is
  made over a unit that is stopped and disabled, and else not at all.** It
  names that build for the next start, so two reads first show that no boot,
  no other unit and no waiting restart makes one. Nobody enables or starts
  the unit until the escalation owner has decided and the chosen executable
  has been read back at the unit's path. While the unit is disabled no boot
  brings a reconciler, and the zone can stand without one until he has
  decided. Where the disable, the stop or a read does not hold, nothing is
  put back and both pairs stay.
- **A start that a person makes follows a move only behind the answer that no
  hold stands,** in the shell that gave it and while that shell holds the
  lock. A boot, and the unit's own restart behind an exit, ask for no answer,
  as before. A host's first pair and a put-back start nothing,
  so they have an answer of their own, behind which that shell refuses a
  start.

## Limits

- Between the rename and the service manager's read of it, a boot starts the
  new pair and a start by hand the former one. Each is whole.
- During an order that leaves a build that was ruled out, a boot ahead of the
  rename starts that build again, as it did under the former order.
- A pair that is made or removed changes the directory above the pairs, so
  the comparison of step 2 holds again only from the unit's next start.
- A command of a person reads the pair that `current` names, which a cut can
  leave at the other pair than the unit's until the block is entered again.
- The former order and its branches behind a cut go from the guide at once. A
  host with no pair takes its first one ahead of its next upgrade, so none
  begins the former order again. Step 3 of RB-control-plane keeps its words
  for a host that the former order left cut, until each host has a pair.

The cases of `crates/kestrike-reconciler/tests/service/pairs.rs` take the
blocks from the guide and hold each moment of them to a whole pair, a loss
of every unsynced name and content among them. One case puts a ruled-out
build back, behind an upgrade away from it and behind a way back from it, and
holds each boot up to the decision to the other pair or to no start. They run
over made files, with stand-ins for the builds, the service manager, `sudo`
and the clock. No case starts the unit under a service manager, and none cuts
a host's power.
