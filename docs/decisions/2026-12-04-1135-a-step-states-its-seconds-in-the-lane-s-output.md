`step` of `scripts/rust-lane.sh` writes one line to the lane's output behind
each step's command: the step's name, the whole seconds the command took and,
for a command under `deadline`, its limit. The workspace lane's deadlines stay
as they stand, and none is raised on a figure of another host. Reason: a
deadline of a lane holds a multiple of its step's measured run on the runner
class that runs the lane, and no job's log held a step's time, since a step's
output goes to its evidence file. The scheduled workspace job whose listing
compiled the test binaries until its 15 minutes passed therefore left no
figure a deadline could be set from, and the figures the lane states for its
build steps are an aarch64 host's under a runner service's limits, which a
second aarch64 host repeats and no x86-64 runner has stated. With the line,
the first job of each runner class states the measure the deadlines of its
steps are judged against. A command the lane runs outside `step` writes no
line: the suite that `judge` runs under its watchdog, 60 minutes in the
workspace lane, and the 30-second probe of the suite's hold are two, so
the line states no measure for their deadlines. The listing itself needed
no further change: the lane builds the test binaries in three build steps
ahead of the listings, and the lane-script tests hold a build longer than
the listing's deadline and a listing that hangs.
