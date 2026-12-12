//! docs/data/jobs.json — both the agent's memory and the dashboard's data.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Job {
    pub id: String,
    pub title: String,
    pub company: String,
    pub location: String,
    pub url: String,
    pub source: String,
    pub summary: String,
    pub posted_text: Option<String>,
    pub posted_date: Option<String>,
    pub first_seen: String,
    pub last_checked: Option<String>,
    /// "live" | "unverified"
    pub link_status: String,
    pub score: Option<u8>,
    pub city_match: bool,
    pub reasons: Vec<String>,
    pub matched_skills: Vec<String>,
    pub missing_skills: Vec<String>,
    pub cover_letter: Option<String>,
    pub email_subject: Option<String>,
    pub email_body: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Models {
    pub search: Option<String>,
    pub score: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunLog {
    pub at: String,
    pub targets: Vec<String>,
    pub found: usize,
    pub new: usize,
    pub dropped_dead: usize,
    pub dropped_old: usize,
    pub dropped_dupes: usize,
    pub scored: usize,
    pub letters: usize,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Store {
    pub updated_at: Option<String>,
    pub rotation: usize,
    pub models: Models,
    pub runs: Vec<RunLog>,
    pub jobs: Vec<Job>,
}

impl Store {
    pub fn load(path: &Path) -> Store {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}
