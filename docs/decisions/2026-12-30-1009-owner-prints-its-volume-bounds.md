# 2026-12-30. An owner prints the bounds of its attached volume

An owner prints the bounds of its attached volume once behind its open,
in the line `kestrike-owner: run: shape=`, and
`kestrike-inspect plan --config` prints those that the plan asks.
The two are read apart, one from the volume and one from the plan, so
that a difference between them shows a driver that keeps fewer commands
or an owner that ran another plan.
