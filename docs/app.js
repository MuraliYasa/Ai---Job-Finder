const $ = (s) => document.querySelector(s);
const state = { data: null, tab: "all", q: "", min: 50, open: new Set() };

// Per-device "applied" marks (best effort; storage can be unavailable)
const store = {
  get(k, d) { try { return JSON.parse(localStorage.getItem(k)) ?? d; } catch { return d; } },
  set(k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch {} },
};
let applied = new Set(store.get("applied", []));
state.min = store.get("minScore", 50);

const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const today = () => new Date().toISOString().slice(0, 10);

function ago(iso) {
  if (!iso) return "never";
  const m = Math.round((Date.now() - new Date(iso)) / 60000);
  if (m < 60) return `${m} min ago`;
  if (m < 1440) return `${Math.round(m / 60)} h ago`;
  return `${Math.round(m / 1440)} d ago`;
}

function scoreColor(s) {
  if (s == null) return "var(--muted)";
  if (s >= 75) return "var(--good)";
  if (s >= 55) return "var(--warn)";
  return "var(--bad)";
}

async function load() {
  $("#meta").textContent = "Loading…";
  try {
    const r = await fetch(`./data/jobs.json?t=${Date.now()}`, { cache: "no-store" });
    state.data = await r.json();
  } catch {
    state.data = state.data || { jobs: [], runs: [] };
    toast("Offline — showing saved data");
  }
  render();
}

function filtered() {
  const q = state.q.toLowerCase();
  return (state.data?.jobs || []).filter((j) => {
    if (state.tab === "applied") return applied.has(j.id);
    if ((j.score ?? 0) < state.min) return false;
    if (state.tab === "city" && !j.city_match) return false;
    if (state.tab === "new" && j.first_seen !== today()) return false;
    if (state.tab === "letters" && !j.cover_letter) return false;
    if (q) {
      const hay = [j.title, j.company, j.location, j.summary, ...(j.matched_skills || []), ...(j.missing_skills || [])].join(" ").toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });
}

function render() {
  const d = state.data || {};
  const jobs = d.jobs || [];
  $("#meta").textContent = d.updated_at
    ? `Updated ${ago(d.updated_at)} · ${d.models?.score || "–"}`
    : "Waiting for the first run";
  $("#min").value = state.min;
  $("#minOut").textContent = state.min;

  const strong = jobs.filter((j) => (j.score ?? 0) >= 75).length;
  const fresh = jobs.filter((j) => j.first_seen === today()).length;
  const letters = jobs.filter((j) => j.cover_letter).length;
  $("#stats").innerHTML = [
    [jobs.length, "Active"], [strong, "Score 75+"], [fresh, "New today"], [letters, "Letters"],
  ].map(([n, l]) => `<div class="stat"><b>${n}</b><span>${l}</span></div>`).join("");

  const list = filtered();
  $("#list").innerHTML = list.length
    ? list.map(card).join("")
    : `<div class="empty">${jobs.length ? "No jobs match these filters." : "No jobs yet. The agent runs at 10 AM, 1 PM, 4 PM and 8 PM IST — or start it from the Actions tab."}</div>`;

  $("#runs").innerHTML = (d.runs || []).slice(0, 12).map((r) => `
    <div class="run">
      <div><b>${new Date(r.at).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}</b></div>
      <div>${esc((r.targets || []).join(" · ") || "no search")}</div>
      <div>found ${r.found} · new ${r.new} · dupes ${r.dropped_dupes} · dead ${r.dropped_dead} · old ${r.dropped_old} · scored ${r.scored} · letters ${r.letters}</div>
      ${(r.notes || []).map((n) => `<div class="note">${esc(n)}</div>`).join("")}
    </div>`).join("") || "<p>No runs yet.</p>";
}

function card(j) {
  const s = j.score;
  const open = state.open.has(j.id) ? " open" : "";
  const done = applied.has(j.id) ? " applied" : "";
  const posted = j.posted_date ? `posted ${j.posted_date}` : j.posted_text ? esc(j.posted_text) : `seen ${j.first_seen}`;
  const chip = (x, cls) => `<span class="tag ${cls}">${esc(x)}</span>`;
  return `
  <article class="job${open}${done}" data-id="${j.id}">
    <div class="job-head" data-act="toggle">
      <div class="ring" style="--p:${s ?? 0};--c:${scoreColor(s)}"><span>${s ?? "–"}</span></div>
      <div>
        <h3 class="job-title">${esc(j.title)}</h3>
        <div class="job-sub">${esc(j.company)} · ${esc(j.location || "—")}</div>
        <div class="tags">
          ${j.city_match ? chip("Preferred city", "good") : ""}
          ${j.cover_letter ? chip("Letter ready", "good") : ""}
          ${chip(posted, "")}
          ${chip(j.source, "")}
          ${j.link_status === "live" ? chip("Link checked", "") : ""}
        </div>
      </div>
    </div>
    <div class="job-body">
      ${j.reasons?.length ? `<h4>Why it matches</h4><ul>${j.reasons.map((r) => `<li>${esc(r)}</li>`).join("")}</ul>` : ""}
      ${j.matched_skills?.length ? `<h4>Your matching skills</h4><div class="tags">${j.matched_skills.map((x) => chip(x, "good")).join("")}</div>` : ""}
      ${j.missing_skills?.length ? `<h4>Skills you're missing</h4><div class="tags">${j.missing_skills.map((x) => chip(x, "warn")).join("")}</div>` : ""}
      ${j.summary ? `<h4>From the posting</h4><p>${esc(j.summary)}</p>` : ""}
      <div class="actions">
        <a class="btn primary" href="${esc(j.url)}" target="_blank" rel="noopener">Open posting</a>
        ${j.cover_letter ? `<button class="btn" data-act="letter">Cover letter</button>` : ""}
        ${j.email_body ? `<button class="btn" data-act="email">Email</button>` : ""}
        <button class="btn" data-act="applied">${applied.has(j.id) ? "Unmark applied" : "Mark applied"}</button>
      </div>
    </div>
  </article>`;
}

function openSheet(title, body, mailto) {
  $("#sheetTitle").textContent = title;
  $("#sheetBody").textContent = body;
  const mail = $("#sheetMail");
  mail.hidden = !mailto;
  if (mailto) mail.href = mailto;
  $("#sheetCopy").onclick = () => copy(body);
  $("#sheet").showModal();
}

async function copy(text) {
  try { await navigator.clipboard.writeText(text); toast("Copied"); }
  catch { toast("Copy failed — long-press to select"); }
}

let toastTimer;
function toast(msg) {
  const t = $("#toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 1800);
}

$("#list").addEventListener("click", (e) => {
  const el = e.target.closest("[data-act]");
  if (!el) return;
  const id = el.closest(".job").dataset.id;
  const j = state.data.jobs.find((x) => x.id === id);
  const act = el.dataset.act;
  if (act === "toggle") {
    state.open.has(id) ? state.open.delete(id) : state.open.add(id);
    el.closest(".job").classList.toggle("open");
  } else if (act === "letter") {
    openSheet(`Cover letter · ${j.company}`, j.cover_letter);
  } else if (act === "email") {
    const subject = j.email_subject || `Application: ${j.title}`;
    openSheet(subject, `Subject: ${subject}\n\n${j.email_body}`,
      `mailto:?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(j.email_body)}`);
  } else if (act === "applied") {
    applied.has(id) ? applied.delete(id) : applied.add(id);
    store.set("applied", [...applied]);
    render();
  }
});

$("#q").addEventListener("input", (e) => { state.q = e.target.value; render(); });
$("#min").addEventListener("input", (e) => { state.min = +e.target.value; store.set("minScore", state.min); render(); });
$("#tabs").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b) return;
  state.tab = b.dataset.tab;
  document.querySelectorAll("#tabs button").forEach((x) => x.classList.toggle("on", x === b));
  render();
});
$("#refresh").addEventListener("click", load);

if ("serviceWorker" in navigator) navigator.serviceWorker.register("./sw.js").catch(() => {});
load();
