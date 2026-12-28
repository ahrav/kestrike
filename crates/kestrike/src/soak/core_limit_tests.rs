use super::bound::core_below;
use crate::storage::CpuSet;

const TRIES: usize = 1000;

fn on_the_higher_of_two(body: impl FnOnce(u32, u32) + Send) {
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let allowed = CpuSet::current().expect("this thread's affinity reads");
            let (low, high) = (
                allowed.cpus().next().unwrap(),
                allowed.cpus().last().unwrap(),
            );
            if low == high {
                return crate::bind::fixture::not_run(
                    "the case needs two CPUs its thread is allowed",
                );
            }
            let bind = |cpus: &[usize]| {
                let set = CpuSet::from_cpus(cpus).expect("CPUs the kernel named");
                set.apply_current().expect("the thread's own allowed CPUs");
            };
            let high = u32::try_from(high).unwrap();
            let stands = (0..TRIES).any(|_| {
                bind(&[high as usize]);
                bind(&[low, high as usize]);
                super::current_cpu() == Some(high)
            });
            assert!(
                stands,
                "premise: the thread runs on CPU {high} and is allowed CPU {low}"
            );
            body(u32::try_from(low).unwrap(), high);
        });
    });
}

#[test]
fn a_run_on_a_cpu_at_the_environment_s_limit_names_an_allowed_core_below_it() {
    on_the_higher_of_two(|low, high| {
        assert_eq!(
            core_below(high),
            Some(low),
            "the limit is CPU {high}, where the thread runs"
        );
    });
}

#[test]
fn a_run_on_a_cpu_below_the_environment_s_limit_names_the_cpu_it_runs_on() {
    on_the_higher_of_two(|_, high| assert_eq!(core_below(high + 1), Some(high)));
}
