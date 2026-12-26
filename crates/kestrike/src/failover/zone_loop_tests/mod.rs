mod actuate;
crate::failover_unit_test! { mod charge; }
pub(crate) mod config;
crate::failover_unit_test! { mod confirmed_ends; }
pub(crate) mod deploy;
crate::failover_unit_test! { mod deposed; }
crate::failover_unit_test! { mod detach_guard; }
pub(crate) mod directory;
crate::failover_unit_test! { mod evidence; }
crate::failover_unit_test! { mod fence_steps; }
crate::failover_unit_test! { mod fence_waits; }
mod first_binding;
crate::failover_unit_test! { mod fresh_first; }
mod held;
crate::failover_unit_test! { mod last_mark; }
crate::failover_unit_test! { mod long_tick; }
mod loss;
pub(crate) mod observe;
crate::failover_unit_test! { mod over_ticks; }
mod owed;
mod reclaim;
crate::failover_unit_test! { mod refused; }
crate::failover_unit_test! { mod rejection; }
mod replace;
crate::failover_unit_test! { mod replace_displaced; }
crate::failover_unit_test! { mod retention; }
crate::failover_unit_test! { mod returned_owner; }
crate::failover_unit_test! { mod rising_counts; }
mod silent;
crate::failover_unit_test! { mod single_reach; }
mod slot_host;
mod spend;
crate::failover_unit_test! { mod spend_clock; }
crate::failover_unit_test! { mod stalled_call; }
crate::failover_unit_test! { mod successor; }
mod survey;
mod takeover_detach;
mod takeover_fence;
mod takeover_set;
crate::failover_unit_test! { mod tick; }
mod turns;
crate::failover_unit_test! { mod unfenced; }
mod units;
crate::failover_unit_test! { mod unlisted_standby; }
crate::failover_unit_test! { mod unnamed_spare; }
crate::failover_unit_test! { mod unserved; }
crate::failover_unit_test! { mod unserved_end; }
crate::failover_unit_test! { mod unserved_page; }
mod wide_record;
pub(crate) mod world;
