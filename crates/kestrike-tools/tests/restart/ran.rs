use std::process::Output;

/// `left` records the entry names in the directory the run's variables named, after the command exits.
pub(crate) struct Ran {
    pub(crate) output: Output,
    pub(crate) shown: String,
    pub(crate) left: Vec<String>,
}

impl Ran {
    pub(crate) fn of(case: &str, output: Output, left: Vec<String>) -> Self {
        let shown = format!(
            "{case}: {}\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Self {
            output,
            shown,
            left,
        }
    }

    pub(crate) fn succeeded(&self) -> String {
        let stdout = String::from_utf8_lossy(&self.output.stdout).into_owned();
        assert!(self.output.status.success(), "{}", self.shown);
        assert!(
            stdout.contains("test result: ok. 1 passed"),
            "{}",
            self.shown
        );
        stdout
    }

    pub(crate) fn passed(&self) -> String {
        let stdout = self.succeeded();
        assert_eq!(self.left, Vec::<String>::new(), "{}", self.shown);
        stdout
    }
}
