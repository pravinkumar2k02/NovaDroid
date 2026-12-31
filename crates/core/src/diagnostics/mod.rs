//! Checks the user can run, and the bundle they can send for support.

mod network;
mod report;

pub use network::{PROBE_URL, check_guest, check_host, is_validated, parse_probe, parse_validated};
pub use report::{checks, export, redact, summary};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Pass,
    Fail,
    NotRun,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub detail: String,
}

impl Check {
    pub fn new(name: &str, passed: bool, detail: impl Into<String>) -> Self {
        let state = if passed { CheckState::Pass } else { CheckState::Fail };
        Self { name: name.into(), state, detail: detail.into() }
    }
}
