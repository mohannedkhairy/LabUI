/* LabUI lab display — polls /api/display and renders the instrument panel.
   Vanilla JS, no dependencies; all dynamic text goes through textContent. */
(function () {
  "use strict";

  const REFRESH_MS = 15000;
  const RETRY_MS = 5000;
  const TICKER_MS = 8000;
  const $ = (id) => document.getElementById(id);
  const fmt = (n) => Number(n || 0).toLocaleString("en-US");

  let recent = [];
  let tickerIndex = 0;
  let tickerTimer = null;
  let eta = null;          // { seconds, at } — counted down locally between polls
  let lastRefresh = null;

  /* ── Clock and ETA, ticked locally every second ─────────────────────── */

  function etaText(seconds) {
    if (seconds == null) return "—";
    if (seconds <= 0) return "now";
    const mins = Math.round(seconds / 60);
    if (mins < 60) return "≈ " + mins + "m";
    const hours = Math.floor(mins / 60);
    if (hours < 24) return "≈ " + hours + "h " + String(mins % 60).padStart(2, "0") + "m";
    const days = Math.floor(hours / 24);
    return "≈ " + days + "d " + (hours % 24) + "h";
  }

  function tick() {
    const now = new Date();
    $("clock-time").textContent = now.toLocaleTimeString("en-GB", { hour12: false });
    $("clock-date").textContent = now.toLocaleDateString("en-GB", {
      weekday: "short", day: "2-digit", month: "short", year: "numeric",
    });
    if (eta) {
      const left = eta.seconds - (Date.now() - eta.at) / 1000;
      $("eta").textContent = etaText(left);
    }
    if (lastRefresh) {
      $("footer-updated").textContent =
        "updated " + lastRefresh.toLocaleTimeString("en-GB", { hour12: false });
    }
  }

  /* ── Latest-finding ticker ──────────────────────────────────────────── */

  const RELATION_LABEL = {
    increases: "increases",
    decreases: "decreases",
    no_detected_effect: "no detected effect",
  };

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text != null) node.textContent = text;
    return node;
  }

  function renderClaim(claim) {
    const box = $("ticker");
    box.replaceChildren();
    if (!claim) {
      box.appendChild(el("div", "claim-source", "No findings extracted yet."));
      $("ticker-count").textContent = "";
      return;
    }
    const relation = claim.relation || "other";
    const kind = RELATION_LABEL[relation] ? relation : "other";
    box.appendChild(el("div", "claim-pair", claim.source));
    box.appendChild(el("div", "claim-relation " + kind,
      "→ " + (RELATION_LABEL[relation] || relation.replace(/_/g, " "))));
    box.appendChild(el("div", "claim-pair", claim.target));
    if (claim.conditions) box.appendChild(el("div", "claim-conditions", claim.conditions));
    if (claim.quote) box.appendChild(el("div", "claim-quote", "“" + claim.quote + "”"));
    const where = [claim.title, claim.year ? "(" + claim.year + ")" : null,
      claim.section_name].filter(Boolean).join(" · ");
    box.appendChild(el("div", "claim-source", where));
    $("ticker-count").textContent = (tickerIndex + 1) + " / " + recent.length;
  }

  function rotateTicker() {
    if (recent.length < 2) return;
    const box = $("ticker");
    box.classList.add("fade");
    setTimeout(() => {
      tickerIndex = (tickerIndex + 1) % recent.length;
      renderClaim(recent[tickerIndex]);
      box.classList.remove("fade");
    }, 300);
  }

  function setRecent(findings) {
    const changed = JSON.stringify(findings) !== JSON.stringify(recent);
    recent = findings || [];
    if (changed) {
      tickerIndex = 0;
      renderClaim(recent[0]);
    }
    if (!tickerTimer) tickerTimer = setInterval(rotateTicker, TICKER_MS);
  }

  /* ── Lab list ───────────────────────────────────────────────────────── */

  function labItem(title, meta, overdue) {
    const row = el("div", "lab-item");
    row.appendChild(el("span", "lab-item-title", title));
    row.appendChild(el("span", "lab-item-meta" + (overdue ? " overdue" : ""), meta));
    return row;
  }

  function renderLab(lab) {
    $("lab-tasks").textContent = fmt(lab.open_tasks);
    $("lab-overdue").textContent = fmt(lab.overdue);
    $("lab-running").textContent = fmt(lab.running);
    $("lab-equipment").textContent = fmt(lab.equipment_attention);
    $("lab-overdue-wrap").classList.toggle("attention", lab.overdue > 0);
    $("lab-equipment-wrap").classList.toggle("attention", lab.equipment_attention > 0);
    const list = $("lab-list");
    list.replaceChildren();
    for (const task of lab.tasks || []) {
      list.appendChild(labItem(task.title || "Task",
        task.due_date || "no due date", !!task.overdue));
    }
    for (const exp of lab.preparation || []) {
      list.appendChild(labItem(exp.name || "Experiment",
        exp.scheduled_for || exp.status || "planned", false));
    }
    if (!list.childElementCount) {
      list.appendChild(el("div", "lab-empty", "No open tasks or scheduled experiments."));
    }
  }

  /* ── Main render ────────────────────────────────────────────────────── */

  function render(d) {
    const k = d.knowledge || {};
    const job = d.job || {};
    const sweep = d.sweep || {};

    $("findings").textContent = fmt(k.findings);
    const checked = k.checked_chunks || 0;
    const total = k.passages || 0;
    const pct = total ? (checked / total) * 100 : 0;
    $("progress-fill").style.width = pct.toFixed(1) + "%";
    $("progress-text").textContent = fmt(checked) + " / " + fmt(total) + " passages";
    $("progress-pct").textContent = pct.toFixed(1) + "%";

    $("remaining").textContent = fmt(sweep.remaining);
    $("rate").textContent = sweep.rate_per_hour ? "≈ " + fmt(sweep.rate_per_hour) : "—";
    eta = sweep.eta_seconds != null
      ? { seconds: sweep.eta_seconds, at: Date.now() } : null;
    $("eta").textContent = eta ? etaText(eta.seconds) : "—";

    const live = $("live");
    const done = total > 0 && checked >= total;
    live.classList.toggle("idle", !job.running);
    $("live-text").textContent = job.running ? "Extracting" : (done ? "Complete" : "Idle");

    const jobLine = $("job-line");
    jobLine.classList.toggle("error", !!job.error);
    jobLine.textContent = job.error
      ? "Job error: " + job.error
      : (job.message || "");

    $("lib-papers").textContent = fmt(k.library_papers || k.papers);
    $("lib-topics").textContent = fmt(k.topics);
    $("lib-with-findings").textContent = fmt(k.papers_with_findings);
    $("lib-per-paper").textContent = k.papers_with_findings
      ? (k.findings / k.papers_with_findings).toFixed(1) : "—";

    renderLab(d.lab || {});
    setRecent(d.recent || []);

    const driver = sweep.driver || {};
    const state = driver.state || "unknown";
    const driverEl = $("footer-driver");
    const bad = ["app-unreachable", "retrying", "plateau", "stuck"].includes(state);
    driverEl.classList.toggle("warn", bad);
    driverEl.textContent = "sweep driver: " + state +
      (driver.error && bad ? " · " + driver.error : "");

    lastRefresh = new Date();
    $("offline").classList.remove("show");
  }

  /* ── Polling ────────────────────────────────────────────────────────── */

  async function refresh() {
    let delay = REFRESH_MS;
    try {
      const response = await fetch("/api/display", { cache: "no-store" });
      if (!response.ok) throw new Error("HTTP " + response.status);
      render(await response.json());
    } catch (err) {
      $("offline").classList.add("show");
      delay = RETRY_MS;
    }
    setTimeout(refresh, delay);
  }

  tick();
  setInterval(tick, 1000);
  refresh();
})();