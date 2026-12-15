//! Clean (a copy that gives away nothing the reader can find) is part of the Windows and Linux app; Rotae for Mac
//! does not have it yet, and says so.
use crate::engines::{Action, Progress};
use anyhow::{bail, Result};
use std::path::PathBuf;

/// Whether this build can make clean copies.
#[cfg(test)]
pub const AVAILABLE: bool = false;

pub fn run_action(_paths: &[PathBuf], _action: &Action, _progress: Progress) -> Result<Vec<PathBuf>> {
    bail!("Clean is not in Rotae for Mac yet")
}
