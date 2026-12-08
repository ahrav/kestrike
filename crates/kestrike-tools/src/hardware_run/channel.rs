use std::io;
use std::path::Path;

use super::lane::Case;
use super::role::Execution;
use crate::environ::Environ;
use crate::json::{Object, Value};
use crate::text::Text;

pub(super) struct Channel;

impl Execution<'_> {
    #[expect(clippy::too_many_arguments)]
    pub(super) fn open_channel(
        &mut self,
        case: &Case,
        dir: &Path,
        stem: &Text,
        inputs: &mut Object,
        env: &mut Environ,
        stdout: &Path,
        stderr: &Path,
    ) -> io::Result<Channel> {
        let _ = (case, dir, stem, inputs, env, stdout, stderr);
        Err(io::Error::other("the containment channel is not built"))
    }

    pub(super) fn close_channel(&mut self, channel: Channel) -> Vec<Value> {
        let Channel = channel;
        Vec::new()
    }
}
