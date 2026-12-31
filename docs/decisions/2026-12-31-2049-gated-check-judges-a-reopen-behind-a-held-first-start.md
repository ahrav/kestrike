# 2026-12-31. The gated check judges an accepted second open without a local pattern record when `activation-write` or `root-slot-write` held start 1 before it opened

Reason: a confirmed trip tied to the writes and start records shows why no
fill could run. A missing open or ledger alone could instead mean lost
history.

The check reads every key, credits no hit and sends no refill. Under the
ledger lock it refuses even a torn row, before ordinary recovery can discard
it. The open, held-unit and takeover rules are unchanged.
