`Zone::choose` builds its two candidate lists through
`presized`, which allocates once, at the first candidate, for the count that
bounds the list. Reason: a list collected from a filter starts at four
entries and doubles, so a choice among 32 hosts reallocated five times.
The bound is the zone's host count for the eligible hosts, one where the
caller fixes the host, and the count of eligible hosts for the attachable
ones. The cost that stays: a zone where few of many hosts are eligible
asks for more bytes in its one allocation than the collected list did,
eight bytes a listed host against 32 bytes for up to four candidates.
