# 2026-12-31. No soak runs on a namespace that states an optimal I/O boundary

The entry of 2026-12-23 on a soak's receipt in [Decisions](../DECISIONS.md)
names a namespace that splits commands at its optimal I/O boundary as a sound
device that can end the taking at its bound. That sentence no longer holds. The
soak's help, its module and RB-bind-volume name the device of kind `hdd` alone.

Reason: `NamespaceFacts::limits` refuses every namespace that states such a
boundary, by the entry of 2026-12-29 on the driver's limits. The soak attaches
through that check, ahead of its first queue pair.
