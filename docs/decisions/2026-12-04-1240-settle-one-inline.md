`Client::settle_one` of the store client carries `#[inline]`. Reason: every
single-record read and write of the client ends in it, and whether the
compiler inlines it into those callers moved with the size of unrelated
code: beside the watermark's new form it became a function of its own, and
a provisioning step took 68 instructions more than with it inlined, the
call and the result's copy through memory. With the hint each of the six
reconciler steps measured over the production library takes fewer
instructions than it did before the watermark changed. The cost is the
body's text at its six call sites, which it had there before.
