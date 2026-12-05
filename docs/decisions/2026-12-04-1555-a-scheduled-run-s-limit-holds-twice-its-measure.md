The TLC lane's allowance and the Kani lane's `scheduled` total in
`scripts/rust-lane.sh` each hold twice a measure the script declares beside
its rule, `TLC_MEASURED_SECONDS` and `KANI_MEASURED_SECONDS`: the seconds of
the profile's longest scheduled run on `kestrike-ci-heavy`, where a run that
its limit stopped counts at that limit. The TLC run and each Kani batch
write their seconds beside their limits to the lane's output, as a step
does, the Kani lane writes the seconds of all batches beside the total, and
the TLC lane writes its seconds from its start to the end of its judgment
beside its allowance, so a scheduled job's log states the figure each
measure is compared with, in the lines `kani-run took` and `tlc-lane took`.
The other option for the limits was a tenth above the measure.
Reason: both limits stood at their measures, the TLC allowance of 105
minutes at scheduled runs of 101 to 105 and the Kani total of 210 minutes at
runs of 187 to 210, so a night a few percent slower ended red with no defect
in a model or a proof, and the lane credited nothing. Twice is the factor
the workspace lane's build steps hold of their builds. A tenth was not
taken: on that class one set of cases differs by more than a tenth from
night to night, and both profiles grow, the TLC profile by twelve cases in
three weeks, so a limit a tenth above a measure is reached again by the
profile's own growth. The limit of the workflow's step and the job's
`timeout-minutes` follow each allowance. The lane script's self-test holds
each step to its lane's deadlines and five minutes and no more, so it fails
a measure or a step that moves alone, up or down; it holds a job's
`timeout-minutes` to ten minutes or more above the job's steps, so a job's
limit raised alone passes it.
