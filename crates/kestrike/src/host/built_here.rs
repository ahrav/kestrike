//! BUILT-HERE: a lab build opens a device on the host that built it alone. The build's environment names that host's
//! instance in `KESTRIKE_LAB_INSTANCE`, the crate's compile takes the name into the binary, and a program asks the
//! running host for its own ahead of its first device ([`BuiltHere::ask`]). A lab gate's qualification takes the
//! answer as its evidence. A build that names no instance compiles, and each host refuses it.
//!
//! No default build names the evidence:
//!
//! ```compile_fail,E0432
//! use kestrike::host::BuiltHere;
//! ```

/// The instance that the environment of this lab build names as the host that builds it, taken into the binary
/// where the crate is compiled. `None` for a build that names none, which compiles.
#[cfg(kestrike_lab)]
const BUILT_ON: Option<&str> = ::core::option_env!("KESTRIKE_LAB_INSTANCE");

/// The evidence that a lab gate's qualification takes of the host. [`BuiltHere::ask`] gives it where
/// the running host's instance is the one that the build named, and [`BuiltHere::no_device`] to a caller that
/// opens no device behind its gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltHere(());

/// Why a lab build opens no device on this host: the instance its build named and the one the host shows, of
/// which one is absent or the two differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltElsewhere {
    built: Option<String>,
    runs: Option<String>,
}

impl BuiltHere {
    fn judged(built: Option<&str>, runs: Option<&str>) -> Result<Self, BuiltElsewhere> {
        let [built, runs] = [built, runs].map(|named| named.filter(|name| !name.is_empty()));
        if built.is_some() && built == runs {
            return Ok(Self(()));
        }
        Err(BuiltElsewhere {
            built: built.map(str::to_owned),
            runs: runs.map(str::to_owned),
        })
    }

    /// Asks `host` for its instance by the binder's reader ([`Host::shown_instance`](crate::bind::Host::shown_instance))
    /// and holds it to the name in this binary. A program that makes a gate by a patch of this crate asks here as
    /// well, ahead of its first device.
    ///
    /// # Errors
    ///
    /// [`BuiltElsewhere`] for another instance, for a host whose instance cannot be read and for a binary that
    /// holds no name.
    #[cfg(kestrike_lab)]
    pub fn ask(host: &crate::bind::Host) -> Result<Self, BuiltElsewhere> {
        Self::judged(BUILT_ON, host.shown_instance().as_deref())
    }

    /// The statement of a caller that opens no device behind the gate: the supervisor's agent, whose child asks
    /// for itself, and a simulated case.
    #[cfg(kestrike_lab)]
    pub fn no_device() -> Self {
        Self(())
    }
}

impl std::fmt::Display for BuiltElsewhere {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let named =
            |name: &Option<String>| name.clone().unwrap_or_else(|| "no instance".to_owned());
        write!(
            f,
            "this lab build names {} as the host that built it, and the running host shows {}: build it on the \
             host that runs it",
            named(&self.built),
            named(&self.runs)
        )
    }
}

#[cfg(test)]
#[path = "built_here_tests.rs"]
mod tests;
