//! Step 6: Qwen scores jobs and drafts letters, using only profile facts.

use crate::config::Profile;
use crate::groq::{content, extract_json, Groq};
use crate::store::Job;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

const SCORE_SYSTEM: &str = "You are a strict job-matching engine. You compare a job posting with a \
candidate profile and reply in JSON only. Use ONLY facts present in the candidate profile; never assume \
skills or experience that are not listed.";

fn body(model: &str, system: &str, user: String, max_tokens: u32) -> Value {
    let mut b = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
        "temperature": 0.2,
        "max_completion_tokens": max_tokens,
        "response_format": {"type": "json_object"}
    });
    if model.contains("qwen3") {
        // Qwen3 on Groq: skip the thinking pass — faster and far fewer tokens.
        b["reasoning_effort"] = json!("none");
    }
    b
}

pub struct Score {
    pub score: u8,
    pub reasons: Vec<String>,
    pub matched: Vec<String>,
    pub missing: Vec<String>,
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

/// Score up to ~5 jobs in one request (saves free-tier requests).
pub async fn score_batch(groq: &Groq, models: &[String], p: &Profile, jobs: &[&Job]) -> Result<Vec<Option<Score>>> {
    let list: Vec<Value> = jobs
        .iter()
        .enumerate()
        .map(|(i, j)| {
            json!({"i": i, "title": j.title, "company": j.company, "location": j.location, "details": j.summary})
        })
        .collect();
    let user = format!(
        "CANDIDATE PROFILE (the only facts you may use):\n{facts}\n\n\
         JOBS:\n{jobs}\n\n\
         Score each job 0-100 for this candidate:\n\
         - skills overlap: 50 points\n\
         - role/title fit with target_roles: 25 points\n\
         - location in preferred_cities (or remote if listed): 15 points\n\
         - seniority fit with experience_years: 10 points\n\
         Return JSON: {{\"results\": [{{\"i\": <index>, \"score\": <0-100>, \
         \"reasons\": [up to 3 short reasons it matches or not], \
         \"matched_skills\": [skills from the candidate's skills list that the job needs], \
         \"missing_skills\": [skills the job asks for that are NOT in the candidate profile]}}]}}",
        facts = p.facts_json(),
        jobs = serde_json::to_string(&list)?,
    );
    let (_, resp) = groq.chat_any(models, |m| body(m, SCORE_SYSTEM, user.clone(), 2500)).await?;
    let v = extract_json(&content(&resp)).ok_or_else(|| anyhow!("scorer returned no JSON"))?;
    let results = v.get("results").and_then(|r| r.as_array()).cloned().unwrap_or_default();

    let skills_lc: Vec<String> = p.skills.iter().map(|s| s.to_lowercase()).collect();
    let mut out: Vec<Option<Score>> = (0..jobs.len()).map(|_| None).collect();
    for r in results {
        let Some(i) = r.get("i").and_then(|x| x.as_u64()).map(|x| x as usize) else { continue };
        if i >= out.len() {
            continue;
        }
        let score = r.get("score").and_then(|x| x.as_f64()).unwrap_or(0.0).clamp(0.0, 100.0) as u8;
        // Guard against hallucination: a "matched" skill must really be in the profile.
        let matched: Vec<String> = str_list(&r["matched_skills"])
            .into_iter()
            .filter(|s| skills_lc.iter().any(|k| k == &s.to_lowercase()))
            .collect();
        let missing: Vec<String> = str_list(&r["missing_skills"])
            .into_iter()
            .filter(|s| !skills_lc.iter().any(|k| k == &s.to_lowercase()))
            .take(8)
            .collect();
        out[i] = Some(Score { score, reasons: str_list(&r["reasons"]).into_iter().take(3).collect(), matched, missing });
    }
    Ok(out)
}

pub struct Letters {
    pub cover_letter: String,
    pub email_subject: String,
    pub email_body: String,
}

pub async fn write_letters(groq: &Groq, models: &[String], p: &Profile, job: &Job) -> Result<Letters> {
    let user = format!(
        "CANDIDATE PROFILE (the only facts you may use):\n{facts}\n\n\
         JOB:\n{job}\n\n\
         Write, in JSON:\n\
         {{\"cover_letter\": \"...\", \"email_subject\": \"...\", \"email_body\": \"...\"}}\n\n\
         Rules:\n\
         - Use only facts from the profile. Do not invent employers, numbers, certifications or skills.\n\
         - Do not claim the missing skills: {missing}.\n\
         - Lead with the matched skills: {matched}.\n\
         - cover_letter: 180-250 words, plain text, professional, signed with the candidate's name.\n\
         - email_body: 80-130 words, to the recruiter/hiring manager, asking to be considered and noting the resume is attached. \
           Do not open with a thank-you line. Sign with name, phone and LinkedIn if present in the profile.\n\
         - email_subject: under 12 words, includes the job title.",
        facts = p.facts_json(),
        job = json!({"title": job.title, "company": job.company, "location": job.location, "details": job.summary}),
        missing = if job.missing_skills.is_empty() { "none".into() } else { job.missing_skills.join(", ") },
        matched = job.matched_skills.join(", "),
    );
    let system = "You write concise, honest job application letters. Reply in JSON only.";
    let (_, resp) = groq.chat_any(models, |m| body(m, system, user.clone(), 1800)).await?;
    let v = extract_json(&content(&resp)).ok_or_else(|| anyhow!("letter writer returned no JSON"))?;
    let g = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let l = Letters { cover_letter: g("cover_letter"), email_subject: g("email_subject"), email_body: g("email_body") };
    if l.cover_letter.is_empty() || l.email_body.is_empty() {
        return Err(anyhow!("letter writer returned empty fields"));
    }
    Ok(l)
}
