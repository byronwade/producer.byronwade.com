(() => {
  "use strict";

  const BASE = "/research/operator/command";
  const state = {
    token: "",
    status: null,
    round: "",
    subject: "",
    study: null,
    detail: null,
    tab: "protocol",
    section: "README.md",
  };

  const $ = (id) => document.getElementById(id);
  const el = (tag, cls, text) => {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined) node.textContent = String(text);
    return node;
  };
  const money = (nano) => "$" + (nano / 1e9).toFixed(9).replace(/0{1,7}$/, "");
  const utc = (s) => new Date(s * 1000).toISOString().replace("T", " ").slice(0, 19) + " UTC";
  const label = (v) => String(v).replaceAll("-", " ").replaceAll("_", " ");

  async function command(packet) {
    const headers = { "Content-Type": "application/json" };
    if (state.token) headers.Authorization = "Bearer " + state.token;
    const res = await fetch(BASE, {
      method: "POST",
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
      mode: "same-origin",
      headers,
      body: JSON.stringify(packet),
    });
    if (res.status === 401) {
      lock("Session unavailable. Check the passphrase or wait five minutes after repeated attempts.");
      throw new Error("Unauthorized");
    }
    const data = await res.json();
    if (!res.ok) throw new Error(data.error || "Operator rejected this command.");
    return data;
  }

  function showError(msg) {
    const box = $("app-error");
    box.textContent = msg || "";
    box.hidden = !msg;
  }
  function showNotice(msg) {
    const box = $("app-notice");
    box.textContent = msg || "";
    box.hidden = !msg;
  }

  function lock(message) {
    state.token = "";
    state.status = null;
    state.study = null;
    state.detail = null;
    state.round = "";
    state.subject = "";
    $("login-view").hidden = false;
    $("app-view").hidden = true;
    $("header-actions").hidden = true;
    $("passphrase").value = "";
    if (message) {
      $("login-error").textContent = message;
      $("login-error").hidden = false;
    } else {
      $("login-error").hidden = true;
    }
  }

  async function refresh() {
    if (!state.token) return;
    try {
      const data = await command({ op: "status" });
      state.status = data;
      if (!state.round && data.investigations.length > 0) {
        state.round = data.investigations[0].id;
      }
      renderHeader();
      renderSidebar();
      await loadSelection();
    } catch (e) {
      if (e.message !== "Unauthorized") showError(e.message);
    }
  }

  async function loadSelection() {
    if (!state.status || !state.round) return;
    const studyId = state.round.split("-R")[0];
    const plans = state.status.plans.filter((p) => p.study === studyId);
    const activePlan = plans.find((p) => p.id === state.subject) || plans[0] || null;
    state.subject = activePlan ? activePlan.id : "";
    if (state.round !== "CONNECTIVITY") {
      try {
        state.study = await command({ op: "study", round: state.round });
      } catch (e) {
        state.study = null;
        if (e.message !== "Unauthorized") showError(e.message);
      }
    } else {
      state.study = null;
    }
    if (activePlan) {
      try {
        state.detail = await command({ op: "inspect", subject: activePlan.id });
      } catch (e) {
        state.detail = null;
        if (e.message !== "Unauthorized") showError(e.message);
      }
    } else {
      state.detail = null;
    }
    renderMain(activePlan);
  }

  function renderHeader() {
    const s = state.status;
    $("header-actions").hidden = false;
    $("mode-badge").textContent = s.operate ? "Operator" : "Read only";
    $("live-badge").textContent = s.live ? "Live enabled" : "Live disabled";
    $("btn-emergency").hidden = !s.operate;
  }

  function renderSidebar() {
    const list = $("study-list");
    list.replaceChildren();
    const entries = [...state.status.investigations];
    if (state.status.plans.some((p) => p.study === "CONNECTIVITY")) {
      entries.push({ id: "CONNECTIVITY", title: "Provider check", status: "connectivity" });
    }
    for (const item of entries) {
      const btn = el("button", "study-btn");
      btn.type = "button";
      btn.setAttribute("aria-current", item.id === state.round ? "true" : "false");
      btn.append(el("span", "mono", item.id), el("span", "muted", label(item.status)));
      btn.addEventListener("click", () => {
        state.round = item.id;
        state.subject = "";
        showError("");
        showNotice("");
        loadSelection();
        renderSidebar();
      });
      const li = el("li");
      li.append(btn);
      list.append(li);
    }

    const off = $("offline-summary");
    off.replaceChildren(el("h3", "", "Offline phases"));
    const verified = state.status.offline.phases.filter((p) => p.state === "verified").length;
    off.append(el("p", "muted", `${verified} of ${state.status.offline.phases.length} verified`));
    for (const phase of state.status.offline.phases) {
      off.append(el("p", "mono muted", `${phase.phase}: ${phase.state}`));
    }
  }

  function renderMain(plan) {
    const info = state.status.investigations.find((x) => x.id === state.round) || {
      id: state.round,
      title: "Provider check",
      status: "connectivity",
    };
    $("active-id").textContent = info.id;
    $("active-title").textContent = info.title;
    $("active-status").textContent = label(info.status);

    const job = plan ? state.status.jobs.find((j) => j.subject === plan.id) : null;
    renderProtocol();
    renderApprovals(plan);
    renderExecution(plan, job);
    renderUsage(plan, job);
    switchTab(state.tab);
  }

  function renderProtocol() {
    const panel = $("panel-protocol");
    panel.replaceChildren();
    if (!state.study) {
      panel.append(el("p", "muted", "No protocol document loaded for this selection."));
      return;
    }
    if (state.study.protocol) {
      panel.append(el("p", "", state.study.restriction || ""));
      const btnBar = el("div", "header-actions");
      const keys = Object.keys(state.study.protocol);
      if (!keys.includes(state.section)) state.section = keys[0];
      for (const k of keys) {
        const b = el("button", "btn btn-outline", k);
        b.type = "button";
        b.addEventListener("click", () => {
          state.section = k;
          renderProtocol();
        });
        btnBar.append(b);
      }
      panel.append(btnBar);
      panel.append(el("pre", "record", state.study.protocol[state.section] || ""));
    } else if (state.study.archive) {
      panel.append(el("pre", "record", JSON.stringify(state.study.archive, null, 2)));
    }
  }

  function renderApprovals(plan) {
    const panel = $("panel-approvals");
    panel.replaceChildren();
    if (!plan) {
      panel.append(el("p", "muted", "No proposal queued for this investigation. Register a plan via CLI first."));
      return;
    }
    const actions = plan.mode === "offline"
      ? ["review", "reject", "implementation", "budget", "execute", "verify", "dispute"]
      : ["review", "reject", "budget", "execute", "verify", "dispute"];
    const sel = el("select");
    for (const a of actions) {
      const opt = el("option", "", label(a));
      opt.value = a;
      sel.append(opt);
    }
    const chalOut = el("pre", "record", "Generate a challenge to inspect exact signing bytes.");
    const chalBtn = el("button", "btn btn-outline", "Generate challenge");
    chalBtn.type = "button";
    chalBtn.addEventListener("click", async () => {
      try {
        const c = await command({ op: "challenge", subject: plan.id, action: sel.value });
        chalOut.textContent = `SHA-256: ${c.sha256}\nNamespace: ${c.namespace}\n\n${c.message}`;
      } catch (e) {
        if (e.message !== "Unauthorized") showError(e.message);
      }
    });
    panel.append(el("p", "muted", `Existing decisions: ${plan.decisions.join(", ") || "none"}`), sel, chalBtn, chalOut);

    if (state.status.operate) {
      const sigInput = el("textarea");
      sigInput.placeholder = "Paste detached SSH signature (-----BEGIN SSH SIGNATURE-----...)";
      const submitBtn = el("button", "btn btn-primary", "Submit detached signature");
      submitBtn.type = "button";
      submitBtn.addEventListener("click", async () => {
        try {
          await command({ op: "sign", subject: plan.id, action: sel.value, signature: sigInput.value });
          showNotice("Signature verified and recorded.");
          sigInput.value = "";
          await refresh();
        } catch (e) {
          if (e.message !== "Unauthorized") showError(e.message);
        }
      });
      panel.append(sigInput, submitBtn);
    }
  }

  function renderExecution(plan, job) {
    const panel = $("panel-execution");
    panel.replaceChildren();
    if (!plan || !state.detail) {
      panel.append(el("p", "muted", "No execution record available."));
      return;
    }
    const controls = el("div", "header-actions");
    if (state.status.operate) {
      const addOp = (op, lbl, cls = "btn btn-outline") => {
        const b = el("button", cls, lbl);
        b.type = "button";
        b.addEventListener("click", async () => {
          if (!window.confirm(`${lbl.toUpperCase()} ${plan.run}?`)) return;
          try {
            await command({ op, subject: plan.id, job: job ? job.id : undefined });
            showNotice(`Recorded ${lbl}.`);
            await refresh();
          } catch (e) {
            if (e.message !== "Unauthorized") showError(e.message);
          }
        });
        controls.append(b);
      };
      if (!job && plan.ready && (!plan.rate || state.status.live)) addOp("start", "Start", "btn btn-primary");
      if (job && ["queued", "running"].includes(job.state)) addOp("pause", "Pause");
      if (job && ["paused", "suspended", "stopped"].includes(job.state) && plan.ready) addOp("resume", "Resume");
      if (job && !["complete", "stopped", "failed"].includes(job.state)) addOp("stop", "Stop", "btn btn-danger");
    }
    panel.append(controls);
    const items = state.detail.record ? state.detail.record.checkpoints : [];
    for (let i = 0; i < state.detail.plan.flow.length; i++) {
      const role = state.detail.plan.flow[i];
      const cp = items[i];
      const row = el("div", "row");
      row.append(
        el("span", "", `${i + 1}. ${label(role)}`),
        el("span", "mono muted", cp ? (cp.elapsed_ns / 1e9).toFixed(3) + " s" : "Pending"),
      );
      panel.append(row);
    }
    if (state.detail.record) {
      panel.append(el("p", "mono muted", `Evidence chain: ${state.detail.record.digest}`));
    }
  }

  function renderUsage(plan, job) {
    const panel = $("panel-usage");
    panel.replaceChildren();
    const u = state.status.usage;
    const dl = el("dl", "metrics");
    for (const [k, v] of [
      ["Committed", money(u.committed)],
      ["Reconciled", money(u.billed)],
      ["Unmatched", String(u.unmatched)],
    ]) {
      const wrap = el("div");
      wrap.append(el("dt", "", k), el("dd", "mono", v));
      dl.append(wrap);
    }
    panel.append(dl);
    if (plan) {
      panel.append(el("pre", "record", JSON.stringify(plan.budget, null, 2)));
    }
    if (job) {
      const entries = u.entries.filter((e) => e.job === job.id);
      if (entries.length > 0) panel.append(el("pre", "record", JSON.stringify(entries, null, 2)));
    }
  }

  const tabs = ["protocol", "approvals", "execution", "usage"];
  function switchTab(name) {
    state.tab = name;
    for (const t of tabs) {
      const btn = $("tab-" + t);
      const panel = $("panel-" + t);
      const active = t === name;
      btn.setAttribute("aria-selected", String(active));
      panel.hidden = !active;
    }
  }
  for (let i = 0; i < tabs.length; i++) {
    const t = tabs[i];
    const btn = $("tab-" + t);
    btn.addEventListener("click", () => switchTab(t));
    btn.addEventListener("keydown", (ev) => {
      if (ev.key === "ArrowRight") {
        const next = tabs[(i + 1) % tabs.length];
        switchTab(next);
        $("tab-" + next).focus();
      } else if (ev.key === "ArrowLeft") {
        const prev = tabs[(i - 1 + tabs.length) % tabs.length];
        switchTab(prev);
        $("tab-" + prev).focus();
      }
    });
  }

  $("login-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    try {
      const res = await command({ op: "login", passphrase: $("passphrase").value });
      state.token = res.token;
      $("passphrase").value = "";
      $("login-view").hidden = true;
      $("app-view").hidden = false;
      $("login-error").hidden = true;
      await refresh();
    } catch (e) {
      $("login-error").textContent = e.message;
      $("login-error").hidden = false;
    }
  });
  $("btn-logout").addEventListener("click", async () => {
    try { await command({ op: "logout" }); } catch {}
    lock("");
  });
  $("btn-refresh").addEventListener("click", () => refresh());
  $("btn-emergency").addEventListener("click", async () => {
    if (!window.confirm("EMERGENCY STOP all jobs and revoke active authorizations?")) return;
    try {
      await command({ op: "emergency" });
      showNotice("Emergency stop recorded. All active authorizations revoked.");
      await refresh();
    } catch (e) {
      if (e.message !== "Unauthorized") showError(e.message);
    }
  });
})();
