const themeBtn = document.getElementById("theme-toggle");
const savedTheme = (() => {
  try { return localStorage.getItem("theme"); } catch { return null; }
})();
if (savedTheme === "light" || savedTheme === "dark") {
  document.documentElement.dataset.theme = savedTheme;
}
themeBtn?.addEventListener("click", () => {
  const next = document.documentElement.dataset.theme === "light" ? "dark" : "light";
  document.documentElement.dataset.theme = next;
  try { localStorage.setItem("theme", next); } catch {}
});

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = String(text);
  return node;
}

async function loadCatalog() {
  const revEl = document.getElementById("catalog-rev");
  const statusEl = document.getElementById("catalog-status");
  const listEl = document.getElementById("editions-list");
  if (!revEl || !statusEl || !listEl) return;
  try {
    const res = await fetch("./catalog.json", { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (!data || data.schema !== 1 || !Array.isArray(data.editions) || typeof data.revision !== "string") {
      throw new Error("Invalid catalog schema");
    }
    revEl.textContent = `Revision ${data.revision.slice(0, 12)}…`;
    revEl.setAttribute("data-research-revision", data.revision);
    listEl.replaceChildren();
    if (data.editions.length === 0) {
      return;
    }
    statusEl.replaceChildren(
      el("strong", "", `${data.editions.length} published ${data.editions.length === 1 ? "edition" : "editions"}.`),
      el("p", "", "Rendered strictly from catalog.json without runtime execution or external requests."),
    );
    for (const edition of data.editions) {
      const r = edition.report || {};
      const item = el("li", "edition-card");
      const meta = el("div", "edition-meta");
      meta.append(
        el("span", "mono", r.id || "Unknown"),
        el("span", "edition-badge", r.status || edition.notice || "unknown"),
        el("span", "mono", `v${edition.version ?? "?"}`),
      );
      item.append(meta);
      if (r.status === "withdrawn") {
        item.append(el("p", "note", "Withdrawn edition. Archival citation retained."));
      } else {
        item.append(el("h3", "", r.question || "Investigation"));
        if (r.result && typeof r.result.mean_delta === "string") {
          item.append(el("p", "mono note", `Verdict: ${r.result.verdict} · Mean Δ: ${r.result.mean_delta}`));
        }
      }
      listEl.append(item);
    }
  } catch {
    revEl.textContent = "Catalog unavailable offline.";
  }
}

loadCatalog();
