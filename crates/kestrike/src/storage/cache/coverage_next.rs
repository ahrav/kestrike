//! Prototypes of a stored form for a shard's coverage: a version floor on a coverage page, and a head record with
//! write-once segments and one base record a page. Each module is a reference implementation over the production
//! store client and the store double, with the sweeps and the measuring cases that hold its rule. `DESIGN.md` in
//! this module's directory states the rules, and the model under `model/` checks them.

mod floor_tests;
mod log_tests;
