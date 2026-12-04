A join of a `Kept` list whose `outcome` panics puts the
handles it has taken out and not yet joined back into the list, from a
guard's drop, and the panic goes on to the caller. The other option was
to join the rest inside the guard and drop their results. Reason: a
join's result belongs to the caller's `outcome`, which has just
panicked, and dropping a result during the unwind runs the thread's own
destructors, where a second panic ends the process. Put back, each
handle stands as before the call, and the next join gives its result to
its caller. A join that ends normally forgets the guard, so it runs none
of the guard's code: in the release library the join's instructions on
that path are those of the loop without the guard. The loop dropped the handles behind a panic before, which
detached their threads; review of pull request #2958 raised it.
