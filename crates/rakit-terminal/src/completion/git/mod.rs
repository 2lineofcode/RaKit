//! Read-only Git lookups for completion: refs and user aliases.

pub(super) mod aliases;
pub(super) mod refs;

use crate::git::{directory, read_output as run};

#[derive(Clone, Debug)]
pub(super) struct CommandAlias {
    pub name: String,
    pub definition: String,
    pub case_sensitive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RefScope {
    LocalBranches,
    Revisions,
}

#[cfg(test)]
mod tests;
