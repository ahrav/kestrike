A Quint shard run outside GitHub names a host run of its own. The variable
`QUINT_HOST_RUN` holds `host-YYYYMMDDTHHMMSSZ-XXXXXXXX`: the word `host`, the
UTC second at which `python3 scripts/judge-quint.py host-run` minted the name,
and eight hexadecimal digits from the system's random source. The name stands
in the place of both `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT`: a host run has
no attempt. The operator's rule is that `host-run` mints one name for a run and
that a run started again takes a new name; the judge holds of that rule only
what the window below refuses. `scripts/judge-quint.py` reads one run for a
shard and for a join, either the two CI variables, each a positive number, or
the host variable in that form. It refuses an environment that sets the host
variable beside either CI variable, a host name in a CI variable, a number in
the host variable, and an environment that names no run, the last with a line
that names both ways to name one. A host shard's identity record holds the name
under `host`, beside the digest of the registry its cases were selected under,
where a CI shard's holds its run and attempt under `ci`. The runner's results
record holds the host variable beside the two CI variables, a host shard's
directory in a join is `quint-shard-INDEX-NAME`, and a host join's receipt
holds a `host` member, which a GitHub join's receipt lacks, beside a `ci` of
three nulls, whatever job name the environment holds. A receipt names one kind:
the receipt shape check of `scripts/verify-receipts.py` refuses a `host` member
beside a `ci` run, attempt or job that holds a value, since `credit --receipt`
leaves `ci` out of its comparison with the derived receipt. A join requires
both shards' directories, identity records and results records to name the one
run it reads and no other, so a join of one host shard and one CI shard is
refused under either run, also with a directory renamed or a record rewritten.
Of a host shard the join also requires the registry digest of its own checkout
and a runner start, the `date` of the results record, no earlier than 5 minutes
ahead of the second the name states and no later than the lane's 360-minute
runner deadline and those 5 minutes behind it; the 5 minutes are the slack for
two hosts' clocks. With the revision that every shard's results must name, two
shards of one name at two commits, under two registries or a day apart join
nothing. A host join's receipt credits, through `scripts/verify-receipts.py
credit --job quint --receipt` and the acceptance and readiness judges that call
it, the Quint records that an unsharded host run's receipt credits there,
judged again from both shards' raw evidence with `QUINT_HOST_RUN` set to the
producing run. `verify-receipts.py aggregate` stays the workflow's alone: it
credits a lane only from a receipt that records the run and attempt the
workflow passes, and lists a host receipt as incomplete, with a reason that
names the host run. `bash scripts/rust-lane.sh quint SHARD` takes the run from
the environment alone, ends with the judge's line ahead of the tools where the
environment names no one run, and prints the directory its evidence joins as.
`bash scripts/rust-lane.sh quint join` judges the directory `EVIDENCE` whose
`shards/` holds both shard directories. No file under `.github/` changes. The
self-tests hold a join of two host shards credited, a join of one host and one
CI shard refused, a host name typed into the CI variables refused, and each
existing join case under both kinds of run. Reason: the unsharded lane cannot
end inside its deadline and the scheduled workflow failed eight nights in a
row, so the lane had no run anywhere, and GitHub's runners are never the one
road for a check. A number typed into the CI variables names a run GitHub never
made, which the binding exists to refuse, and the judge cannot tell such a
number from GitHub's own. A name of another form, in a variable of its own,
cannot pass for one, and the reader of a directory, a record or a receipt tells
the two kinds apart by the word `host`. A host join credits what an unsharded
host run's receipt credits already, so the name widens what a host can finish
and leaves what a host can claim as it was. The judge checks the name's form,
that every part of a join names the one run, and that each host shard's
recorded start lies in the window of its name. It leaves unshown where and when
a host run ran, since the name and the start are the producer's own statements;
that its two shards ran in one attempt; and that a shard ran once, since a
shard run again inside the window under a kept name reads as the first.
