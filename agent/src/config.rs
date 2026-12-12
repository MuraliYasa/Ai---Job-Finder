//! profile.json — the only file you need to edit.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Experience {
    pub company: String,
    pub client: String,
    pub title: String,
    pub from: String,
    pub to: String,
    pub highlights: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchCfg {
    /// Job sites to search (domains). Rotated across runs.
    pub sites: Vec<String>,
    /// Companies whose own career pages are searched (grouped 3 per search).
    pub companies: Vec<String>,
    /// Groq browser searches per run — keep small to stay in the free tier.
    pub searches_per_run: usize,
    pub max_results_per_search: usize,
    /// Postings older than this are dropped.
    pub max_age_days: i64,
    /// Cap on new jobs scored per run (token budget).
    pub max_score_per_run: usize,
    /// Cover letter + email are drafted for jobs at or above this score.
    pub letter_min_score: u8,
    pub letters_per_run: usize,
    /// Jobs whose title contains any of these words are skipped.
    pub exclude_title_words: Vec<String>,
}

impl Default for SearchCfg {
    fn default() -> Self {
        Self {
            sites: vec![],
            companies: vec![],
            searches_per_run: 3,
            max_results_per_search: 10,
            max_age_days: 21,
            max_score_per_run: 25,
            letter_min_score: 70,
            letters_per_run: 3,
            exclude_title_words: vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPrefs {
    /// Tried in order; first one that is live on Groq wins.
    pub search: Vec<String>,
    pub score: Vec<String>,
}

impl Default for ModelPrefs {
    fn default() -> Self {
        Self {
            search: vec!["openai/gpt-oss-120b".into(), "openai/gpt-oss-20b".into()],
            score: vec!["qwen/qwen3-32b".into()],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyCfg {
    /// Only new jobs at or above this score are sent by email/WhatsApp.
    pub min_score: u8,
    /// Max jobs listed in one alert.
    pub max_items: usize,
    /// Link added at the end of each alert.
    pub dashboard_url: String,
}

impl Default for NotifyCfg {
    fn default() -> Self {
        Self { min_score: 70, max_items: 5, dashboard_url: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub headline: String,
    pub experience_years: f32,
    pub email: String,
    pub phone: String,
    pub linkedin: String,
    pub summary: String,
    pub skills: Vec<String>,
    pub roles: Vec<String>,
    pub cities: Vec<String>,
    pub experience: Vec<Experience>,
    pub education: String,
    pub search: SearchCfg,
    pub models: ModelPrefs,
    pub notify: NotifyCfg,
}

impl Profile {
    /// The facts the LLM is allowed to use — everything except agent settings.
    pub fn facts_json(&self) -> String {
        serde_json::json!({
            "name": self.name,
            "headline": self.headline,
            "experience_years": self.experience_years,
            "email": self.email,
            "phone": self.phone,
            "linkedin": self.linkedin,
            "summary": self.summary,
            "skills": self.skills,
            "target_roles": self.roles,
            "preferred_cities": self.cities,
            "experience": self.experience,
            "education": self.education,
        })
        .to_string()
    }
}
