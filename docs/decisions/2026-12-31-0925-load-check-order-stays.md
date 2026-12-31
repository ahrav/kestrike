# 2026-12-31. The order of the load's checks of a hosted configuration stays

The load of a hosted configuration, `Config::checked` of
`crates/kestrike/src/native/hosted/config.rs`, keeps the order of its
checks: the first failing check decides, in the order that
[the hosted client's guide](../agents/hosted-client.md#fields) states
under "The first failing check decides, in this order". No check moves,
and a check that joins the load takes a place of its own in that order.
The check of the mappings path's form stays where it stands: ahead of
the supervisor's endpoint, the slot list, each client's checks, the
clients' fetch boxes together, the pools, the entries and the budget.

The question came from a C caller's first start on a host with no bound
device. Its answer, `KESTRIKE_START_CONFIG_MAPPINGS` (109), has two
states:

- The record passed every check of the load, and the start then met a
  fault of the mappings. Its own read failed, of the directory, its lock
  or the file; or, behind that read, the claim of the network function
  the file records was refused, the boot's mark was refused or could not
  be laid, or the bring-up's check of the inventory against this host
  and this boot refused it.
- The load turned the path's form down, a relative path or one whose
  last component is not `mappings`, and judged nothing that the order
  places behind the mappings path.

Reason: the order is a stated rule that Rust callers read as well, and
the case `each_refusal_carries_the_validator_s_own_error` of
`crates/kestrike/src/native/hosted/config_tests.rs` pins it. Moving one
check changes which field a record with two faults names, under every
caller. And one further start already tells the path's form from every
fault of the mappings: the same record with an `engine_bytes` of zero
answers `KESTRIKE_START_CONFIG_DATAPLANE_ENGINE_BYTES` (123) where the
load passed everything else, whichever fault of the mappings stands
behind the load, and 109 still where the form was turned down.

The further start shows what the load judges and no more. A bound that
a start judges behind its read of the mappings is not covered by 123:
[the C interface's guide](../agents/c-interface.md#a-first-program)
names those bounds under "A first program".

This decision replaces none.
