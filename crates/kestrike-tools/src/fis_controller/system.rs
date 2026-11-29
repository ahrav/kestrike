use std::ffi::OsString;
use std::io;
use std::time::Duration;

use super::aws::Aws;
use super::judge::{Judged, Judgment, judge};
use super::lane_case::{LaneCase, LaneStart};
use super::seam::{Launch, Seam};
use crate::hardware_host::System;
use crate::host_stop::{Interrupted, Record};
use crate::json::Value;
use crate::text::Text;

#[derive(Debug)]
pub struct Real {
    aws: Option<Aws>,
    clocks: System,
    start: LaneStart,
}

impl Real {
    pub fn new(aws: &Text) -> Self {
        Self {
            aws: Aws::new(aws).ok(),
            clocks: System,
            start: LaneStart,
        }
    }
}

impl Seam for Real {
    type Clocks = System;
    type Case = LaneCase;

    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        match &self.aws {
            Some(aws) => aws.call(record, words, limit),
            None => record.read().map(|()| None),
        }
    }

    fn clocks(&mut self) -> &mut System {
        &mut self.clocks
    }

    fn start(&mut self, launch: &Launch<'_>) -> io::Result<LaneCase> {
        self.start.start(launch)
    }

    fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted> {
        judge(record, judgment)
    }
}
