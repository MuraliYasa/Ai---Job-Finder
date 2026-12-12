//! Step 4: gpt-oss + Groq's built-in browser_search finds postings.

use crate::config::Profile;
use crate::groq::{content, extract_json, Groq};
use anyhow::Result;
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub enum Target {
    Site(String),
    Companies(Vec<String>),
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Target::Site(s) => s.clone(),
            Target::Companies(c) => format!("careers: {}", c.join(", ")),
        }
    }
}

/// All search targets in a fixed order; each run takes the next few (rotation).
pub fn all_targets(p: &Profile) -> Vec<Target> {
    let mut t: Vec<Target> = p.search.sites.iter().cloned().map(Target::Site).collect();
    for chunk in p.search.companies.chunks(3) {
        t.push(Target::Companies(chunk.to_vec()));
    }
    t
}

#[derive(Debug, Clone, Default)]
pub struct RawJob {
    pub title: String,
    pub company: String,
    pub location: String,
    pub url: String,
    pub posted: Option<String>,
    pub summary: String,
    pub source: String,
}

pub async fn run_search(groq: &Groq, models: &[String], p: &Profile, target: &Target, today: &str) -> Result<Vec<RawJob>> {
    let roles = p.roles.join(" OR ");
    let cities = p.cities.join(", ");
    let where_ = match target {
        Target::Site(site) => format!("on the job site {site} (use queries like: site:{site} \"IBM i\" OR \"AS400\" ...)"),
        Target::Companies(c) => format!(
            "on the official career pages of these companies: {} (search each company's careers site)",
            c.join(", ")
        ),
    };
    let prompt = format!(
        "Today is {today}. Use browser search to find job postings that are OPEN NOW {where_}.\n\
         Roles: {roles}.\nLocations: {cities}.\n\
         Key skills: {skills}.\n\
         Only postings from the last {age} days.\n\n\
         Return ONLY a JSON array (no prose) of up to {max} objects with keys:\n\
         \"title\", \"company\", \"location\", \"url\" (direct link to the individual posting, not a search page),\n\
         \"posted\" (date as YYYY-MM-DD, or text like \"3 days ago\", or null),\n\
         \"summary\" (1-2 sentences: key requirements and experience asked).\n\
         Include only postings you actually saw in the search results. Never invent URLs. \
         If nothing matches, return [].",
        skills = p.skills.iter().take(12).cloned().collect::<Vec<_>>().join(", "),
        age = p.search.max_age_days,
        max = p.search.max_results_per_search,
    );

    let (_, resp) = groq
        .chat_any(models, |model| {
            json!({
                "model": model,
                "messages": [{"role": "user", "content": prompt}],
                "tools": [{"type": "browser_search"}],
                "tool_choice": "required",
                "reasoning_effort": "low",
                "temperature": 0.3,
                "max_completion_tokens": 4096
            })
        })
        .await?;
    let text = content(&resp);
    let source = target.label();
    let items = match extract_json(&text) {
        Some(Value::Array(a)) => a,
        Some(Value::Object(o)) => o
            .get("jobs")
            .and_then(|j| j.as_array())
            .cloned()
            .unwrap_or_default(),
        _ => vec![],
    };
    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    Ok(items
        .iter()
        .map(|v| RawJob {
            title: s(v, "title"),
            company: s(v, "company"),
            location: s(v, "location"),
            url: s(v, "url"),
            posted: Some(s(v, "posted")).filter(|x| !x.is_empty() && x != "null"),
            summary: s(v, "summary"),
            source: source.clone(),
        })
        .filter(|j| !j.title.is_empty() && j.url.starts_with("http"))
        .collect())
}
