//! Step 5: normalise, de-duplicate, drop old postings and dead links.

use chrono::{Duration, NaiveDate};
use std::time::Duration as StdDuration;
use url::Url;

const TRACKING: &[&str] = &[
    "utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content", "ref", "refid",
    "trk", "trkinfo", "trackingid", "src", "source", "from", "sid", "fbclid", "gclid", "lipi",
];

pub fn normalize_url(raw: &str) -> Option<String> {
    let mut u = Url::parse(raw.trim()).ok()?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return None;
    }
    u.set_fragment(None);
    let kept: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| !TRACKING.contains(&k.to_lowercase().as_str()))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        u.set_query(None);
    } else {
        u.query_pairs_mut().clear().extend_pairs(kept);
    }
    let mut s = u.to_string();
    if s.ends_with('/') {
        s.pop();
    }
    Some(s)
}

/// Stable id (FNV-1a) so the same posting keeps its id across runs.
pub fn job_id(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.to_lowercase().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

pub fn dedupe_key(title: &str, company: &str) -> String {
    let clean = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    format!("{}|{}", clean(title), clean(company))
}

pub fn parse_posted(s: &str, today: NaiveDate) -> Option<NaiveDate> {
    let t = s.trim().to_lowercase();
    if t.is_empty() {
        return None;
    }
    for fmt in ["%Y-%m-%d", "%d-%m-%Y", "%d/%m/%Y", "%b %d, %Y", "%B %d, %Y", "%d %b %Y", "%d %B %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(s.trim(), fmt) {
            return Some(d);
        }
    }
    if t.len() >= 10 {
        if let Ok(d) = NaiveDate::parse_from_str(&t[..10], "%Y-%m-%d") {
            return Some(d);
        }
    }
    if ["just now", "today", "hour", "minute", "second", "new"].iter().any(|w| t.contains(w)) {
        return Some(today);
    }
    if t.contains("yesterday") {
        return Some(today - Duration::days(1));
    }
    let digits: String = t.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    let n: i64 = digits.parse().unwrap_or(if t.contains("a ") || t.contains("an ") { 1 } else { 0 });
    if n == 0 {
        return None;
    }
    if t.contains("day") {
        Some(today - Duration::days(n))
    } else if t.contains("week") {
        Some(today - Duration::days(7 * n))
    } else if t.contains("month") {
        Some(today - Duration::days(30 * n))
    } else {
        None
    }
}

pub enum LinkState {
    Live,
    Dead(String),
    Unknown,
}

const DEAD_MARKERS: &[&str] = &[
    "no longer accepting applications",
    "this job has expired",
    "job has expired",
    "this job is no longer available",
    "job is no longer available",
    "position has been filled",
    "this position is no longer",
    "job is no longer active",
    "posting has expired",
    "this job posting is closed",
    "the job you are looking for is no longer",
    "this requisition is no longer",
];

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(StdDuration::from_secs(15))
        .user_agent("Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36")
        .build()
        .expect("http client")
}

/// 404/410 or an "expired" banner = dead. Sites that block bots (403/429/999) = unknown, kept.
pub async fn check_link(client: &reqwest::Client, url: &str) -> LinkState {
    let mut resp = match client.get(url).send().await {
        Ok(r) => r,
        Err(e) if e.is_connect() => {
            // DNS failure / host gone
            if e.to_string().to_lowercase().contains("dns") {
                return LinkState::Dead("host not found".into());
            }
            return LinkState::Unknown;
        }
        Err(_) => return LinkState::Unknown,
    };
    let code = resp.status().as_u16();
    if code == 404 || code == 410 {
        return LinkState::Dead(format!("HTTP {code}"));
    }
    if !resp.status().is_success() {
        return LinkState::Unknown;
    }
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        body.extend_from_slice(&chunk);
        if body.len() > 400_000 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&body).to_lowercase();
    if let Some(m) = DEAD_MARKERS.iter().find(|m| text.contains(**m)) {
        return LinkState::Dead(format!("page says \"{m}\""));
    }
    LinkState::Live
}

pub fn city_match(location: &str, cities: &[String]) -> bool {
    let l = location.to_lowercase();
    let aliases: &[(&str, &str)] = &[
        ("bengaluru", "bangalore"),
        ("gurugram", "gurgaon"),
        ("mumbai", "bombay"),
        ("chennai", "madras"),
        ("hyderabad", "secunderabad"),
    ];
    cities.iter().any(|c| {
        let c = c.to_lowercase();
        if c == "remote" {
            return ["remote", "work from home", "wfh", "anywhere"].iter().any(|w| l.contains(w));
        }
        if l.contains(&c) {
            return true;
        }
        aliases
            .iter()
            .any(|(a, b)| (c == *a && l.contains(b)) || (c == *b && l.contains(a)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(
            normalize_url("https://www.linkedin.com/jobs/view/123/?trk=abc&refId=x#top").unwrap(),
            "https://www.linkedin.com/jobs/view/123"
        );
        assert_eq!(
            normalize_url("https://in.indeed.com/viewjob?jk=ab12&utm_source=x").unwrap(),
            "https://in.indeed.com/viewjob?jk=ab12"
        );
        assert!(normalize_url("javascript:alert(1)").is_none());
    }

    #[test]
    fn dates() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        assert_eq!(parse_posted("3 days ago", today), NaiveDate::from_ymd_opt(2026, 12, 9));
        assert_eq!(parse_posted("2 weeks ago", today), NaiveDate::from_ymd_opt(2026, 11, 28));
        assert_eq!(parse_posted("30+ days ago", today), NaiveDate::from_ymd_opt(2026, 11, 12));
        assert_eq!(parse_posted("Just now", today), Some(today));
        assert_eq!(parse_posted("2026-12-01", today), NaiveDate::from_ymd_opt(2026, 12, 1));
        assert_eq!(parse_posted("Dec 3, 2026", today), NaiveDate::from_ymd_opt(2026, 12, 3));
        assert_eq!(parse_posted("unknown", today), None);
    }

    #[test]
    fn cities() {
        let c = vec!["Hyderabad".to_string(), "Bengaluru".to_string(), "Remote".to_string()];
        assert!(city_match("Bangalore, Karnataka", &c));
        assert!(city_match("Hyderabad, Telangana, India", &c));
        assert!(city_match("Remote - India", &c));
        assert!(!city_match("Pune", &c));
    }
}
