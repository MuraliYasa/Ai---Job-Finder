# AI Job Agent

Finds IBM i / AS400 jobs four times a day, scores each one 0–100 against your profile, explains the match and the missing skills, drafts a cover letter and email for the best ones, and drops dead or old postings. Results land on a phone-installable dashboard on GitHub Pages. No server.

```
GitHub Actions → Rust agent → Groq search → clean → Groq score → dashboard
```

## What runs, step by step

| Step | Where | What it does |
|---|---|---|
| 1 | `.github/workflows/job-agent.yml` | Starts at 10 AM, 1 PM, 4 PM, 8 PM IST (cron in UTC) or on demand |
| 2 | `profile.json` | Your skills, roles, cities, experience and search settings |
| 3 | `agent/src/main.rs` | Calls Groq `/models` and picks the first live model from your list, so a retired model never breaks a run |
| 4 | `agent/src/search.rs` | `gpt-oss` + Groq's built-in `browser_search`. 3 searches per run, rotating through 8 job sites + company career pages (all covered daily) |
| 5 | `agent/src/clean.rs` | Strips tracking params, de-dupes by URL and title+company, drops postings older than `max_age_days`, drops links that 404/410 or say "no longer accepting applications" |
| 6 | `agent/src/score.rs` | Qwen scores new jobs in batches of 5 (skills 50, role 25, city 15, seniority 10). Any "matched skill" not actually in your profile is thrown out. Letters are written only from profile facts and never claim a missing skill |
| 7 | `docs/` | PWA dashboard. Reads `docs/data/jobs.json`, which is also the agent's memory between runs |

## Setup (10 minutes)

1. **Create a repo** on GitHub and upload everything in this folder (keep the `.github` folder).
2. **Groq key:** get a free key at console.groq.com → in the repo go to *Settings → Secrets and variables → Actions → New repository secret*, name `GROQ_API_KEY`.
3. **Pages:** *Settings → Pages → Build and deployment → Source: GitHub Actions*.
4. **Edit `profile.json`:** check skills, roles and cities; fill the empty `title`/`highlights` for older roles — letters can only mention what's written there.
5. **First run:** *Actions → Job Agent → Run workflow*. When it's green, the dashboard is at `https://<your-user>.github.io/<repo>/`.
6. **Install on phone:** open that URL in Chrome → ⋮ → *Add to Home screen* (Safari: Share → *Add to Home Screen*).

## Tuning (all in `profile.json → search`)

- `searches_per_run` — 3 keeps well inside Groq's free tier. Raise slowly; 429s are retried automatically.
- `sites` / `companies` — any job site domain or company name. Companies are searched 3 per query on their own careers pages.
- `letter_min_score`, `letters_per_run` — when letters get drafted.
- `exclude_title_words` — skip titles you never want (e.g. "intern").
- `models` — preference order. If none are live, the agent falls back to any live gpt-oss (search) or Qwen / Llama 3.3 70B (scoring).

## Notes

- GitHub can start scheduled runs 5–30 minutes late at busy times; that's normal.
- **Privacy:** on a free GitHub plan, Pages needs a public repo, so `profile.json` and the letters in `jobs.json` are public. Keep `email` and `phone` empty there (add them when you send), or use a paid plan with a private repo.
- "Mark applied" is stored on your phone only.
- Local run: `GROQ_API_KEY=... cargo run --release --manifest-path agent/Cargo.toml -- profile.json docs/data/jobs.json` · tests: `cargo test --manifest-path agent/Cargo.toml`
