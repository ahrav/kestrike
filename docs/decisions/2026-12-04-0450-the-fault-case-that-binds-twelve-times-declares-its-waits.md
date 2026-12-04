The binder's fault case `rollback/discard-failed`
declares, beside the deadline every case shares for its steps, the waits
its binds cannot run without: three waits of the entry span for each of
its twelve binds. Reason: a deadline that a sound tree misses under load
reads as missing evidence, and the case's floor of waits took most of
the shared deadline. Giving every case its own count of waits was
weighed and left: no other case waits more than a quarter of the shared
deadline.
