# 2026-12-30. A lab build opens a device only on the host that built it

A lab build names the instance that built it, by
`KESTRIKE_LAB_INSTANCE`, and opens a device on that instance alone.
`LabQualification::new` takes the running host's answer, `BuiltHere`,
beside the verified assignment, so no lab gate is made without it.

Reason: RB-activation keeps each artifact of a lab build on the test host
that built it, nothing in the code held that, and programs built on one
host were started on another.

The check holds an honest builder to the rule, since a builder can name
any instance. One commit now gives programs of different digests on
different hosts, so a digest names a lab program on one host alone.
