use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::aws::Aws;
use super::failure::Failure;
use super::judge::{Judged, Judgment, judge};
use super::lane_case::{LaneCase, LaneStart};
use super::seam::{Launch, Seam};
use crate::hardware_host::System;
use crate::host_stop::{Interrupted, Record};
use crate::json::Value;
use crate::text::Text;

#[derive(Debug)]
pub struct Real {
    aws: Result<Aws, Failure>,
    clocks: System,
    start: LaneStart,
    image: PathBuf,
}

impl Real {
    pub fn new(aws: &Text, image: &Path) -> Self {
        Self {
            aws: Aws::new(aws),
            clocks: System,
            start: LaneStart,
            image: image.to_owned(),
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
            Ok(aws) => aws.call(record, words, limit),
            Err(_) => record.read().map(|()| None),
        }
    }

    fn command(&self) -> Result<(), Failure> {
        self.aws.as_ref().map(drop).map_err(Clone::clone)
    }

    fn starts(&mut self, record: &mut Record<'_>, words: &[OsString]) -> Result<bool, Interrupted> {
        match &self.aws {
            Ok(aws) => aws.starts(record, words),
            Err(_) => Ok(false),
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
        judge(record, &self.image, judgment)
    }
}
