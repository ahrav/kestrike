# Spend

The owner's limit, as [the hard limits](../AGENTS.md#hard-limits) of
`AGENTS.md` word it:

> Do not commit to spend above [$1M total]. Track what you provision and its
> running cost in docs/SPEND.md so the total is always known.

This file is the form of that record. Outside readers can open this
repository, so the figures stand in each campaign's own record, outside it.

## What is tracked

One row for each provisioned resource:

- the resource, by kind and count;
- who started it;
- when it was started (UTC);
- its running cost a day, and where that figure was read;
- when it stops (UTC).

A term or a plan that is owed whether or not its resource runs takes a row
too; its stop is the end of the term.

Below the rows the record states, with the time (UTC) of the reading, the
running cost a day of all of them, the total so far, and the total committed:
the total so far with each row's cost from the reading to its stop.

## Table

| Resource | Started by | Started (UTC) | Running cost a day | Stops (UTC) |
| --- | --- | --- | --- | --- |
