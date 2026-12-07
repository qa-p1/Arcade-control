//! The per-source index cache the popup opens from (SPEC §8), and the update
//! check result shared with Tools.

use serde::{Deserialize, Serialize};

use crate::files::Versioned;
use crate::model::{Record, SourceId, Update};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    #[serde(default)]
    pub source: Option<SourceId>,
    /// Unix ms.
    #[serde(default)]
    pub scanned_at: i64,
    #[serde(default)]
    pub records: Vec<Record>,
}

impl Versioned for Index {
    const SCHEMA: u32 = 1;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdatesFile {
    #[serde(default)]
    pub checked_at: i64,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub updates: Vec<Update>,
    /// Sources that couldn't be checked, with the reason.
    #[serde(default)]
    pub errors: Vec<(SourceId, String)>,
}

impl Versioned for UpdatesFile {
    const SCHEMA: u32 = 1;
}

impl UpdatesFile {
    pub fn new(checked_at: i64, updates: Vec<Update>, errors: Vec<(SourceId, String)>) -> Self {
        UpdatesFile { checked_at, count: updates.len(), updates, errors }
    }
}
