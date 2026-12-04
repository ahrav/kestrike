The release profile builds each crate as one codegen unit
(`codegen-units = 1` in the root manifest), and `cargo bench` and
`cargo test --release` inherit the key. Reason: a change of production code
is judged on a one-unit build, because under cargo's default of 16 units an
edit moves the cut between a crate's units and with it the instruction
counts of paths the edit never names. The build that shipped had 16 units,
so a head could read no slower where it was judged and slower where it
shipped. One build is now measured and shipped. The cost is the compile:
a crate's code generation runs on one thread and the compiler holds the
whole crate at once. LTO and `opt-level` stay cargo's defaults, and a build
root outside the workspace (the fuzz package, the reach tool, the GenMC
kernels) keeps its own profile.
