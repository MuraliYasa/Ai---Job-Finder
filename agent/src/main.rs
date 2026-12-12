//! AI Job Agent
//! GitHub Actions → Rust agent → Groq search → clean → Groq score → dashboard
//!
//! Usage: job-agent [profile.json] [docs/data/jobs.json]
//! Env:   GROQ_API_KEY (required for search/scoring), SKIP_LINK_CHECK=1 (optional)

mod clean;
mod config;
mod groq;
mod score;
mod search;
mod store;

use anyhow::{Context, Result};
use chrono::{Duration, NaiveDate, Utc};
use futures::stream::{self, StreamExt};
use std::collections::HashSet;
use std::path::PathBuf;

use clean::LinkState;
use config::Profile;
use groq::{pick_models, Groq};
use store::{Job, RunLog, Store};

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let profile_path = PathBuf::from(args.get(1).map(String::as_str).unwrap_or("profile.json"));
    let store_path = PathBuf::from(args.get(2).map(String::as_str).unwrap_or("docs/data/jobs.json"));

    // 2. Read profile.json
    let profile: Profile = serde_json::from_str(
        &std::fs::read_to_string(&profile_path).with_context(|| format!("reading {}", profile_path.display()))?,
    )
    .context("profile.json is not valid JSON")?;
    let mut store = Store::load(&store_path);
    let now = Utc::now();
    let today: NaiveDate = now.date_naive();
    let mut log = RunLog { at: now.to_rfc3339(), ..Default::default() };
    println!("Job agent — {} — {} jobs in store", today, store.jobs.len());

    let groq = match std::env::var("GROQ_API_KEY").ok().filter(|k| !k.trim().is_empty()) {
        Some(k) => Some(Groq::new(k)?),
        None => {
            log.notes.push("GROQ_API_KEY not set — cleaned existing jobs only".into());
            eprintln!("GROQ_API_KEY not set: skipping search and scoring");
            None
        }
    };

    // 3. Ask Groq which models are live
    let (mut search_models, mut score_models): (Vec<String>, Vec<String>) = (vec![], vec![]);
    if let Some(g) = &groq {
        match g.live_models().await {
            Ok(live) => {
                search_models = pick_models(&live, &profile.models.search, |id| {
                    id.starts_with("openai/gpt-oss") && !id.contains("safeguard")
                });
                // Scoring fallbacks: Qwen first, then Llama, then gpt-oss (which shares quota with search).
                let bad = ["guard", "whisper", "tts", "playai", "orpheus", "compound"];
                let ok = |id: &str| !bad.iter().any(|b| id.contains(b));
                score_models = pick_models(&live, &profile.models.score, |id| ok(id) && id.contains("qwen"));
                for extra in pick_models(&live, &[], |id| {
                    ok(id) && (id.contains("llama-3.3-70b") || id.contains("llama-4"))
                })
                .into_iter()
                .chain(search_models.iter().rev().cloned())
                {
                    if !score_models.contains(&extra) {
                        score_models.push(extra);
                    }
                }
                println!("Live models: {} | search={:?} score={:?}", live.len(), search_models, score_models);
            }
            Err(e) => log.notes.push(format!("model list failed: {e}")),
        }
    }
    if !search_models.is_empty() || !score_models.is_empty() {
        store.models.search = search_models.first().cloned();
        store.models.score = score_models.first().cloned();
    }

    // 4. Search (a few targets per run, rotating through all sites + career pages)
    let mut raw = Vec::new();
    if let (Some(g), false) = (&groq, search_models.is_empty()) {
        let targets = search::all_targets(&profile);
        let n = profile.search.searches_per_run.min(targets.len());
        for k in 0..n {
            let t = &targets[(store.rotation + k) % targets.len()];
            println!("Searching {}", t.label());
            log.targets.push(t.label());
            if k > 0 {
                // Free tier allows ~8K tokens/minute per model; one browser search can use most of it.
                tokio::time::sleep(std::time::Duration::from_secs(45)).await;
            }
            match search::run_search(g, &search_models, &profile, t, &today.to_string()).await {
                Ok(found) => {
                    println!("  {} results", found.len());
                    raw.extend(found);
                }
                Err(e) => {
                    eprintln!("  search failed: {e}");
                    log.notes.push(format!("search {} failed: {}", t.label(), groq::short(&e.to_string(), 160)));
                }
            }
        }
        if !targets.is_empty() {
            store.rotation = (store.rotation + n) % targets.len();
        }
    }
    log.found = raw.len();

    // 5a. Merge + de-duplicate
    let mut seen_ids: HashSet<String> = store.jobs.iter().map(|j| j.id.clone()).collect();
    let mut seen_keys: HashSet<String> = store.jobs.iter().map(|j| clean::dedupe_key(&j.title, &j.company)).collect();
    let mut new_ids: HashSet<String> = HashSet::new();
    let excluded: Vec<String> = profile.search.exclude_title_words.iter().map(|w| w.to_lowercase()).collect();
    for r in raw {
        let Some(url) = clean::normalize_url(&r.url) else { continue };
        let id = clean::job_id(&url);
        let key = clean::dedupe_key(&r.title, &r.company);
        if seen_ids.contains(&id) || seen_keys.contains(&key) {
            log.dropped_dupes += 1;
            continue;
        }
        let tl = r.title.to_lowercase();
        if excluded.iter().any(|w| tl.contains(w.as_str())) {
            continue;
        }
        seen_ids.insert(id.clone());
        seen_keys.insert(key);
        new_ids.insert(id.clone());
        let posted_date = r.posted.as_deref().and_then(|p| clean::parse_posted(p, today)).map(|d| d.to_string());
        store.jobs.push(Job {
            id,
            title: r.title,
            company: r.company,
            location: r.location.clone(),
            url,
            source: r.source,
            summary: r.summary,
            posted_text: r.posted,
            posted_date,
            first_seen: today.to_string(),
            link_status: "unverified".into(),
            city_match: clean::city_match(&r.location, &profile.cities),
            ..Default::default()
        });
        log.new += 1;
    }

    // 5b. Drop old postings
    let max_age = Duration::days(profile.search.max_age_days);
    let before = store.jobs.len();
    store.jobs.retain(|j| {
        let posted = j.posted_date.as_deref().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        let first = NaiveDate::parse_from_str(&j.first_seen, "%Y-%m-%d").unwrap_or(today);
        match posted {
            Some(p) => today - p <= max_age,
            None => today - first <= max_age,
        }
    });
    log.dropped_old = before - store.jobs.len();

    // 5c. Drop dead links (new jobs + anything not checked in the last ~20h)
    if std::env::var("SKIP_LINK_CHECK").is_err() {
        let client = clean::http_client();
        let stale = now - Duration::hours(20);
        let to_check: Vec<(usize, String)> = store
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| {
                j.last_checked
                    .as_deref()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t < stale)
                    .unwrap_or(true)
            })
            .map(|(i, j)| (i, j.url.clone()))
            .collect();
        println!("Checking {} links", to_check.len());
        let results: Vec<(usize, LinkState)> = stream::iter(to_check)
            .map(|(i, url)| {
                let c = client.clone();
                async move { (i, clean::check_link(&c, &url).await) }
            })
            .buffer_unordered(8)
            .collect()
            .await;
        let mut dead = HashSet::new();
        for (i, state) in results {
            let j = &mut store.jobs[i];
            j.last_checked = Some(now.to_rfc3339());
            match state {
                LinkState::Live => j.link_status = "live".into(),
                LinkState::Unknown => {}
                LinkState::Dead(why) => {
                    println!("  dead: {} @ {} ({why})", j.title, j.company);
                    dead.insert(i);
                }
            }
        }
        log.dropped_dead = dead.len();
        let mut idx = 0;
        store.jobs.retain(|_| {
            let keep = !dead.contains(&idx);
            idx += 1;
            keep
        });
    }

    // 6a. Score unscored jobs (batches of 5)
    if let (Some(g), false) = (&groq, score_models.is_empty()) {
        let pending: Vec<usize> = store
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| j.score.is_none())
            .map(|(i, _)| i)
            .take(profile.search.max_score_per_run)
            .collect();
        for chunk in pending.chunks(5) {
            let jobs: Vec<&Job> = chunk.iter().map(|&i| &store.jobs[i]).collect();
            match score::score_batch(g, &score_models, &profile, &jobs).await {
                Ok(scores) => {
                    for (k, s) in scores.into_iter().enumerate() {
                        let Some(s) = s else { continue };
                        let j = &mut store.jobs[chunk[k]];
                        j.score = Some(s.score);
                        j.reasons = s.reasons;
                        j.matched_skills = s.matched;
                        j.missing_skills = s.missing;
                        j.city_match = clean::city_match(&j.location, &profile.cities);
                        log.scored += 1;
                    }
                }
                Err(e) => log.notes.push(format!("scoring failed: {}", groq::short(&e.to_string(), 160))),
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }

        // 6b. Cover letter + email for the best new matches
        let mut best: Vec<usize> = store
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| j.cover_letter.is_none() && j.score.unwrap_or(0) >= profile.search.letter_min_score)
            .map(|(i, _)| i)
            .collect();
        best.sort_by_key(|&i| std::cmp::Reverse(store.jobs[i].score));
        for i in best.into_iter().take(profile.search.letters_per_run) {
            println!("Drafting letters for {} @ {}", store.jobs[i].title, store.jobs[i].company);
            match score::write_letters(g, &score_models, &profile, &store.jobs[i]).await {
                Ok(l) => {
                    let j = &mut store.jobs[i];
                    j.cover_letter = Some(l.cover_letter);
                    j.email_subject = Some(l.email_subject);
                    j.email_body = Some(l.email_body);
                    log.letters += 1;
                }
                Err(e) => log.notes.push(format!("letters failed: {}", groq::short(&e.to_string(), 160))),
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    }

    // 7. Write dashboard data
    store.jobs.sort_by(|a, b| b.score.cmp(&a.score).then(b.first_seen.cmp(&a.first_seen)));
    store.updated_at = Some(now.to_rfc3339());
    println!(
        "Done: found {} | new {} | dupes {} | old {} | dead {} | scored {} | letters {} | total {}",
        log.found, log.new, log.dropped_dupes, log.dropped_old, log.dropped_dead, log.scored, log.letters,
        store.jobs.len()
    );
    store.runs.insert(0, log);
    store.runs.truncate(30);
    store.save(&store_path)?;

    // 8. Alert text for email / WhatsApp (sent by the workflow; never committed)
    let mut hits: Vec<&Job> = store
        .jobs
        .iter()
        .filter(|j| new_ids.contains(&j.id) && j.score.unwrap_or(0) >= profile.notify.min_score)
        .collect();
    hits.sort_by_key(|j| std::cmp::Reverse(j.score));
    let count = hits.len();
    let notify_path = std::env::var("NOTIFY_FILE").unwrap_or_else(|_| "notify.txt".into());
    if count > 0 {
        std::fs::write(&notify_path, alert_text(&hits, &profile))?;
        println!("Alert written: {count} new match(es)");
    } else {
        let _ = std::fs::remove_file(&notify_path);
    }
    if let Ok(env_file) = std::env::var("GITHUB_ENV") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(env_file) {
            let _ = writeln!(f, "NOTIFY_COUNT={count}");
        }
    }
    Ok(())
}

fn alert_text(hits: &[&Job], p: &Profile) -> String {
    let cut = |s: &str, n: usize| {
        if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.to_string() }
    };
    let mut t = format!(
        "Job Agent: {} new match{}\n",
        hits.len(),
        if hits.len() == 1 { "" } else { "es" }
    );
    for j in hits.iter().take(p.notify.max_items) {
        t.push_str(&format!(
            "\n{} | {}\n{} · {}{}\n{}\n",
            j.score.unwrap_or(0),
            cut(&j.title, 70),
            cut(&j.company, 40),
            cut(&j.location, 40),
            if j.cover_letter.is_some() { " · letter ready" } else { "" },
            j.url
        ));
    }
    if hits.len() > p.notify.max_items {
        t.push_str(&format!("\n+{} more on the dashboard\n", hits.len() - p.notify.max_items));
    }
    if !p.notify.dashboard_url.is_empty() {
        t.push_str(&format!("\nDashboard: {}\n", p.notify.dashboard_url));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alert() {
        let mut p = Profile::default();
        p.notify = config::NotifyCfg { min_score: 70, max_items: 1, dashboard_url: "https://x.github.io/y/".into() };
        let a = Job { title: "AS400 Developer".into(), company: "Acme".into(), location: "Hyderabad".into(), url: "https://e.com/1".into(), score: Some(91), cover_letter: Some("x".into()), ..Default::default() };
        let b = Job { title: "RPG Dev".into(), score: Some(80), ..Default::default() };
        let t = alert_text(&[&a, &b], &p);
        println!("{t}");
        assert!(t.contains("2 new matches") && t.contains("91 | AS400 Developer") && t.contains("+1 more") && t.contains("Dashboard"));
    }
}
