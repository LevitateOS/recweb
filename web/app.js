const state = {
  view: "overview",
  overview: null,
  recipes: [],
  services: [],
  jobEventSource: null,
  lastJobText: "",
  ws: null,
};

const $ = (id) => document.getElementById(id);

async function api(path, options = {}) {
  const headers = { ...(options.headers || {}) };
  if (options.method === "POST") {
    headers["X-Recweb-Request"] = "1";
    headers["Content-Type"] = "application/json";
  }
  const res = await fetch(path, { ...options, headers });
  const text = await res.text();
  let data = {};
  try {
    data = text ? JSON.parse(text) : {};
  } catch {
    data = { raw: text };
  }
  if (!res.ok) {
    throw new Error(data.error || `HTTP ${res.status}`);
  }
  return data;
}

function fmtBytes(bytes) {
  if (!bytes || bytes < 1024) return `${bytes || 0} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(1)} ${units[i]}`;
}

function fmtUptime(secs) {
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  return d > 0 ? `${d}d ${h}h ${m}m` : `${h}h ${m}m`;
}

function esc(s) {
  return String(s ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function setView(name) {
  state.view = name;
  document.querySelectorAll(".nav-item").forEach((el) => {
    el.classList.toggle("active", el.dataset.view === name);
  });
  document.querySelectorAll(".view").forEach((el) => {
    el.classList.toggle("hidden", el.id !== `view-${name}`);
  });
  const titles = {
    overview: "Overview",
    recipe: "Recipe",
    system: "System & Updates",
    services: "Services",
    logs: "Journal Logs",
    storage: "Storage",
    network: "Network & Firewall",
    terminal: "Terminal",
  };
  $("view-title").textContent = titles[name] || name;
  loadCurrentView();
}

async function loadCurrentView() {
  try {
    if (state.view === "overview") await loadOverview();
    else if (state.view === "recipe") await loadRecipes();
    else if (state.view === "system") await loadSystem();
    else if (state.view === "services") await loadServices();
    else if (state.view === "logs") await loadLogs();
    else if (state.view === "storage") await loadStorage();
    else if (state.view === "network") await loadNetwork();
  } catch (err) {
    showJobError(`Loading ${state.view}`, err.message);
  }
}

async function loadOverview() {
  const o = await api("/api/overview");
  state.overview = o;
  document.documentElement.dataset.os =
    ["emberos", "levitateos", "acornos"].includes(o.os_id) ? o.os_id : "emberos";
  $("os-name").textContent = o.os_name;
  $("host-name").textContent = o.hostname;
  document.title = `${o.hostname} — ${o.os_name} (recweb)`;

  const memUsed = Math.max(0, o.mem_total_bytes - o.mem_available_bytes);
  const memPct = o.mem_total_bytes ? ((memUsed / o.mem_total_bytes) * 100).toFixed(0) : "0";
  const swapUsed = Math.max(0, o.swap_total_bytes - o.swap_free_bytes);

  $("overview-cards").innerHTML = `
    <div class="card">
      <h3>Operating System</h3>
      <div class="metric">${esc(o.os_name)} ${esc(o.os_version)}</div>
      <div class="muted">ID: ${esc(o.os_id)} &middot; kernel line: ${esc(o.kernel_line)}</div>
      <div class="muted mono">${esc(o.kernel)}</div>
    </div>
    <div class="card">
      <h3>Uptime &amp; Load</h3>
      <div class="metric">${fmtUptime(o.uptime_secs)}</div>
      <div class="muted">Load: ${o.load_avg.map((x) => x.toFixed(2)).join(" / ")}</div>
    </div>
    <div class="card">
      <h3>Processor</h3>
      <div class="metric">${o.cpu_count} vCPU</div>
      <div class="muted">${esc(o.cpu_model)}</div>
    </div>
    <div class="card">
      <h3>Memory</h3>
      <div class="metric">${memPct}% used</div>
      <div class="muted">${fmtBytes(memUsed)} / ${fmtBytes(o.mem_total_bytes)}</div>
      <div class="muted">Swap: ${fmtBytes(swapUsed)} / ${fmtBytes(o.swap_total_bytes)}</div>
    </div>
  `;

  try {
    const sys = await api("/api/system/status");
    $("mode-pill").textContent = sys.mode === "ab" ? "A/B (recab)" : "Mutable (recupdate)";
  } catch {
    // ignore
  }
}

async function loadRecipes() {
  const scope = $("recipe-scope").value;
  const tbody = $("recipe-tbody");
  tbody.innerHTML = `<tr><td colspan="5" class="muted">Loading Recipe catalog...</td></tr>`;
  try {
    const data = await api(`/api/recipe/catalog?scope=${encodeURIComponent(scope)}`);
    state.recipes = data.recipes || [];
    renderRecipes();
  } catch (err) {
    tbody.innerHTML = `<tr><td colspan="5" class="muted">Could not load Recipe catalog: ${esc(err.message)}</td></tr>`;
  }
}

function renderRecipes() {
  const q = $("recipe-search").value.trim().toLowerCase();
  const tbody = $("recipe-tbody");
  const filtered = state.recipes.filter((r) => {
    if (!q) return true;
    return (
      (r.name || "").toLowerCase().includes(q) ||
      (r.description || "").toLowerCase().includes(q)
    );
  });
  if (!filtered.length) {
    tbody.innerHTML = `<tr><td colspan="5" class="muted">No matching recipes.</td></tr>`;
    return;
  }
  tbody.innerHTML = filtered
    .map((r) => {
      const license = r.about?.license || "";
      const isProp = license.toLowerCase().includes("proprietary");
      const installed = r.state === "installed";
      const netCount = (r.needs?.network || []).length;
      const flags = [
        isProp ? `<span class="pill warn">proprietary</span>` : "",
        netCount ? `<span class="pill">net:${netCount}</span>` : `<span class="pill ok">offline</span>`,
      ]
        .filter(Boolean)
        .join(" ");
      return `
        <tr>
          <td>
            <strong>${esc(r.name)}</strong>
            <div class="muted">${esc(r.description || "")}</div>
          </td>
          <td class="mono">${esc(r.version || "—")}</td>
          <td><span class="pill ${installed ? "ok" : ""}">${esc(r.state || "available")}</span></td>
          <td>${flags}</td>
          <td class="row-actions">
            <button class="btn btn-sm" data-recipe-source="${esc(r.name)}">Source</button>
            ${
              installed
                ? `<button class="btn btn-sm" data-recipe-act="update" data-recipe-name="${esc(r.name)}">Update</button>
                   <button class="btn btn-danger btn-sm" data-recipe-act="remove" data-recipe-name="${esc(r.name)}">Remove</button>`
                : `<button class="btn btn-primary btn-sm" data-recipe-act="install" data-recipe-name="${esc(r.name)}">${isProp ? "Install (proprietary)" : "Install"}</button>`
            }
          </td>
        </tr>`;
    })
    .join("");
}

async function openRecipeSource(name) {
  const scope = $("recipe-scope").value;
  try {
    const data = await api(
      `/api/recipe/source?name=${encodeURIComponent(name)}&scope=${encodeURIComponent(scope)}`
    );
    $("source-title").textContent = `${data.name}.rhai`;
    $("source-path").textContent = data.path;
    $("source-code").textContent = data.source;
    $("recipe-source-drawer").classList.remove("hidden");
    document.querySelector(".split-recipe").classList.add("with-source");
  } catch (err) {
    showJobError(`Inspect ${name}`, err.message);
  }
}

async function loadSystem() {
  const el = $("system-content");
  el.innerHTML = `<div class="muted">Loading system status...</div>`;
  const data = await api("/api/system/status");
  $("mode-pill").textContent = data.mode === "ab" ? "A/B (recab)" : "Mutable (recupdate)";

  if (data.mode === "ab") {
    const r = data.recab || {};
    el.innerHTML = `
      <div class="stack">
        <div class="cards-grid">
          <div class="card">
            <h3>Booted Root (Locked)</h3>
            <div class="metric">Slot ${esc(r.booted || r.booted_slot || "?")}</div>
            <div class="muted">Mounted read-only. Changes never touch the running root.</div>
          </div>
          <div class="card">
            <h3>Other Root (Unlocked)</h3>
            <div class="metric">Slot ${esc(r.other || r.other_slot || "?")}</div>
            <div class="muted">Writable system target where Recipe system installs and updates go.</div>
          </div>
          <div class="card">
            <h3>Boot Selection</h3>
            <div class="metric">Default: ${esc(r.boot_default || r.default_slot || "?")}</div>
            <div class="muted">Next boot: ${esc(r.next_boot || r.boot_default || "default")}</div>
          </div>
        </div>

        <div class="panel">
          <h3>recab Actions</h3>
          <p class="muted">If a changed root fails to start, the machine automatically returns to the last working boot.</p>
          <div class="row-actions">
            <button id="ab-copy-btn" class="btn btn-primary">Make the other root a copy of the booted root</button>
            <button id="ab-update-btn" class="btn">Install update into unlocked root</button>
            <button id="ab-boot-other-btn" class="btn">Boot other root next</button>
            <button id="ab-reboot-btn" class="btn btn-danger">Reboot</button>
          </div>
        </div>

        <div class="panel">
          <h3>Raw recab &amp; Update Channel Status</h3>
          <pre class="code-block">${esc(JSON.stringify({ recab: data.recab, update_check: data.update_check }, null, 2))}</pre>
        </div>
      </div>`;

    $("ab-copy-btn").onclick = async () => {
      const res = await api("/api/recab/copy", { method: "POST", body: "{}" });
      watchJob(res.job_id, "Make the other root a copy of the booted root");
    };
    $("ab-update-btn").onclick = async () => {
      const res = await api("/api/recab/update", { method: "POST", body: "{}" });
      watchJob(res.job_id, "Install update into unlocked root");
    };
    $("ab-boot-other-btn").onclick = async () => {
      await api("/api/recab/boot-other", { method: "POST", body: "{}" });
      await loadSystem();
    };
    $("ab-reboot-btn").onclick = async () => {
      if (confirm("Reboot this server now?")) {
        await api("/api/system/reboot", { method: "POST", body: "{}" });
      }
    };
  } else {
    el.innerHTML = `
      <div class="stack">
        <div class="panel">
          <h3>Mutable Installation (Single Root)</h3>
          <p class="muted">This system is installed without A/B roots. System updates apply directly through <code>recupdate</code>.</p>
          <div class="row-actions">
            <button id="mut-update-btn" class="btn btn-primary">Apply system update</button>
            <button id="mut-reboot-btn" class="btn btn-danger">Reboot</button>
          </div>
        </div>
        <div class="panel">
          <h3>Update Channel Status</h3>
          <pre class="code-block">${esc(JSON.stringify(data.update_check, null, 2))}</pre>
        </div>
      </div>`;
    $("mut-update-btn").onclick = async () => {
      const res = await api("/api/system/update-mutable", { method: "POST", body: "{}" });
      watchJob(res.job_id, "Apply system update (recupdate)");
    };
    $("mut-reboot-btn").onclick = async () => {
      if (confirm("Reboot this server now?")) {
        await api("/api/system/reboot", { method: "POST", body: "{}" });
      }
    };
  }
}

async function loadServices() {
  const data = await api("/api/services");
  state.services = data.units || [];
  renderServices();
}

function renderServices() {
  const q = $("service-search").value.trim().toLowerCase();
  const list = state.services.filter(
    (u) =>
      !q ||
      (u.unit || "").toLowerCase().includes(q) ||
      (u.description || "").toLowerCase().includes(q)
  );
  $("services-tbody").innerHTML = list
    .map((u) => {
      const active = u.active === "active";
      const failed = u.active === "failed";
      const cls = active ? "ok" : failed ? "bad" : "";
      return `
        <tr>
          <td class="mono">${esc(u.unit)}</td>
          <td>${esc(u.load)}</td>
          <td><span class="pill ${cls}">${esc(u.active)}</span></td>
          <td>${esc(u.sub)}</td>
          <td class="muted">${esc(u.description)}</td>
          <td class="row-actions">
            <button class="btn btn-sm" data-svc="${esc(u.unit)}" data-svc-act="restart">Restart</button>
            ${
              active
                ? `<button class="btn btn-danger btn-sm" data-svc="${esc(u.unit)}" data-svc-act="stop">Stop</button>`
                : `<button class="btn btn-primary btn-sm" data-svc="${esc(u.unit)}" data-svc-act="start">Start</button>`
            }
          </td>
        </tr>`;
    })
    .join("");
}

async function loadLogs() {
  const unit = $("log-unit").value.trim();
  const priority = $("log-priority").value;
  const qs = new URLSearchParams({ lines: "150" });
  if (unit) qs.set("unit", unit);
  if (priority) qs.set("priority", priority);
  const data = await api(`/api/logs?${qs}`);
  $("logs-output").textContent = (data.lines || []).join("\n") || data.stderr || "(no log lines)";
}

async function loadStorage() {
  const data = await api("/api/storage");
  const mountsRows = (data.mounts || [])
    .map(
      (m) => `
      <tr>
        <td class="mono">${esc(m.target)}</td>
        <td class="mono">${esc(m.source)}</td>
        <td>${esc(m.fstype)}</td>
        <td>${fmtBytes(m.used_bytes)} / ${fmtBytes(m.size_bytes)} (${esc(m.percent)})</td>
      </tr>`
    )
    .join("");

  $("storage-content").innerHTML = `
    <div class="stack">
      <div class="panel">
        <h3>Mounted Filesystems</h3>
        <table class="data-table">
          <thead><tr><th>Mount</th><th>Device</th><th>Type</th><th>Usage</th></tr></thead>
          <tbody>${mountsRows || `<tr><td colspan="4" class="muted">No mounts reported.</td></tr>`}</tbody>
        </table>
      </div>
      <div class="panel">
        <h3>Block Devices</h3>
        <pre class="code-block">${esc(JSON.stringify(data.blockdevices, null, 2))}</pre>
      </div>
    </div>`;
}

async function loadNetwork() {
  const data = await api("/api/network");
  const ifRows = (data.interfaces || [])
    .map((iface) => {
      const addrs = (iface.addr_info || [])
        .map((a) => `${a.local}/${a.prefixlen}`)
        .join(", ");
      const up = iface.operstate === "UP";
      return `
        <tr>
          <td class="mono">${esc(iface.ifname)}</td>
          <td><span class="pill ${up ? "ok" : ""}">${esc(iface.operstate || "UNKNOWN")}</span></td>
          <td class="mono">${esc(addrs || "—")}</td>
        </tr>`;
    })
    .join("");

  $("network-content").innerHTML = `
    <div class="stack">
      <div class="panel">
        <h3>Network Interfaces</h3>
        <table class="data-table">
          <thead><tr><th>Interface</th><th>State</th><th>Addresses</th></tr></thead>
          <tbody>${ifRows}</tbody>
        </table>
      </div>
      <div class="panel">
        <h3>Firewall (firewalld)</h3>
        <pre class="code-block">${esc(data.firewall?.summary || "No firewall info")}</pre>
      </div>
    </div>`;
}

function watchJob(id, title) {
  if (state.jobEventSource) state.jobEventSource.close();
  $("job-drawer").classList.remove("hidden");
  $("job-title").textContent = title;
  $("job-status-pill").textContent = "running";
  $("job-status-pill").className = "pill warn";
  $("job-output").textContent = "";
  state.lastJobText = "";

  const es = new EventSource(`/api/jobs/${id}/stream`);
  state.jobEventSource = es;

  es.addEventListener("snapshot", (ev) => {
    const snap = JSON.parse(ev.data);
    state.lastJobText = (snap.lines || []).join("\n");
    $("job-output").textContent = state.lastJobText;
    $("job-output").scrollTop = $("job-output").scrollHeight;
  });

  es.addEventListener("lines", (ev) => {
    const { lines } = JSON.parse(ev.data);
    if (lines?.length) {
      state.lastJobText += (state.lastJobText ? "\n" : "") + lines.join("\n");
      $("job-output").textContent = state.lastJobText;
      $("job-output").scrollTop = $("job-output").scrollHeight;
    }
  });

  es.addEventListener("done", (ev) => {
    const { status, exit_code } = JSON.parse(ev.data);
    $("job-status-pill").textContent =
      status === "succeeded" ? "done" : `failed (exit ${exit_code ?? 1})`;
    $("job-status-pill").className = `pill ${status === "succeeded" ? "ok" : "bad"}`;
    es.close();
    state.jobEventSource = null;
    loadCurrentView();
  });
}

function showJobError(title, message) {
  $("job-drawer").classList.remove("hidden");
  $("job-title").textContent = title;
  $("job-status-pill").textContent = "error";
  $("job-status-pill").className = "pill bad";
  state.lastJobText = message;
  $("job-output").textContent = message;
}

function connectTerminal() {
  if (state.ws) state.ws.close();
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(`${proto}//${location.host}/api/terminal`);
  state.ws = ws;
  const box = $("term-output");
  box.textContent = "";
  $("term-status").textContent = "Connecting...";

  ws.onopen = () => {
    $("term-status").textContent = "Connected (click terminal to type)";
    box.focus();
  };
  ws.onmessage = (ev) => {
    box.textContent += ev.data;
    box.scrollTop = box.scrollHeight;
  };
  ws.onclose = () => {
    $("term-status").textContent = "Disconnected";
  };
}

function wireEvents() {
  document.querySelectorAll(".nav-item").forEach((btn) => {
    btn.addEventListener("click", () => setView(btn.dataset.view));
  });

  $("refresh-btn").addEventListener("click", loadCurrentView);
  $("theme-toggle").addEventListener("click", () => {
    const next = document.documentElement.dataset.mode === "dark" ? "light" : "dark";
    document.documentElement.dataset.mode = next;
  });

  $("logout-btn").addEventListener("click", async () => {
    await fetch("/api/auth/logout", { method: "POST" });
    location.reload();
  });

  $("recipe-search").addEventListener("input", renderRecipes);
  $("recipe-scope").addEventListener("change", loadRecipes);
  $("recipe-refresh-btn").addEventListener("click", async () => {
    const res = await api("/api/recipe/action", {
      method: "POST",
      body: JSON.stringify({ action: "refresh", scope: $("recipe-scope").value }),
    });
    watchJob(res.job_id, "Refresh recipe sources");
  });

  $("recipe-sources-btn").addEventListener("click", async () => {
    $("recipe-sources-panel").classList.toggle("hidden");
    if (!$("recipe-sources-panel").classList.contains("hidden")) {
      try {
        const data = await api(`/api/recipe/sources?scope=${$("recipe-scope").value}`);
        $("recipe-sources-list").textContent = JSON.stringify(data, null, 2);
      } catch (err) {
        $("recipe-sources-list").textContent = err.message;
      }
    }
  });
  $("recipe-sources-close").addEventListener("click", () => {
    $("recipe-sources-panel").classList.add("hidden");
  });

  $("source-add-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const res = await api("/api/recipe/action", {
      method: "POST",
      body: JSON.stringify({
        action: "source-add",
        scope: $("recipe-scope").value,
        target: $("source-target").value,
        local_path: $("source-local").checked,
      }),
    });
    $("source-target").value = "";
    watchJob(res.job_id, "Add recipe source");
  });

  $("recipe-tbody").addEventListener("click", async (e) => {
    const srcBtn = e.target.closest("[data-recipe-source]");
    if (srcBtn) {
      openRecipeSource(srcBtn.dataset.recipeSource);
      return;
    }
    const actBtn = e.target.closest("[data-recipe-act]");
    if (actBtn) {
      const action = actBtn.dataset.recipeAct;
      const name = actBtn.dataset.recipeName;
      const res = await api("/api/recipe/action", {
        method: "POST",
        body: JSON.stringify({ action, name, scope: $("recipe-scope").value }),
      });
      watchJob(res.job_id, `Recipe ${action} ${name}`);
    }
  });

  $("source-close").addEventListener("click", () => {
    $("recipe-source-drawer").classList.add("hidden");
    document.querySelector(".split-recipe").classList.remove("with-source");
  });

  $("service-search").addEventListener("input", renderServices);
  $("services-tbody").addEventListener("click", async (e) => {
    const btn = e.target.closest("[data-svc-act]");
    if (!btn) return;
    try {
      await api("/api/services/action", {
        method: "POST",
        body: JSON.stringify({ unit: btn.dataset.svc, action: btn.dataset.svcAct }),
      });
      await loadServices();
    } catch (err) {
      showJobError(`systemctl ${btn.dataset.svcAct} ${btn.dataset.svc}`, err.message);
    }
  });

  $("log-fetch").addEventListener("click", loadLogs);
  $("log-copy").addEventListener("click", () => {
    navigator.clipboard.writeText($("logs-output").textContent || "");
  });

  $("job-copy-agent").addEventListener("click", () => {
    navigator.clipboard.writeText(state.lastJobText || "");
  });
  $("job-close").addEventListener("click", () => {
    $("job-drawer").classList.add("hidden");
  });

  $("term-connect").addEventListener("click", connectTerminal);
  $("term-output").addEventListener("keydown", (e) => {
    if (!state.ws || state.ws.readyState !== WebSocket.OPEN) return;
    e.preventDefault();
    if (e.key === "Enter") state.ws.send("\r");
    else if (e.key === "Backspace") state.ws.send("\x7f");
    else if (e.key === "Tab") state.ws.send("\t");
    else if (e.ctrlKey && e.key.length === 1) {
      const code = e.key.toUpperCase().charCodeAt(0) - 64;
      if (code >= 1 && code <= 26) state.ws.send(String.fromCharCode(code));
    } else if (e.key.length === 1) {
      state.ws.send(e.key);
    }
  });

  $("login-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    $("login-error").classList.add("hidden");
    try {
      const res = await fetch("/api/auth/login", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          username: $("login-user").value,
          password: $("login-pass").value,
        }),
      });
      const data = await res.json();
      if (!res.ok) throw new Error(data.error || "Sign in failed");
      await boot();
    } catch (err) {
      $("login-error").textContent = err.message;
      $("login-error").classList.remove("hidden");
    }
  });
}

async function boot() {
  const me = await api("/api/auth/me");
  if (!me.authenticated) {
    $("login-screen").classList.remove("hidden");
    $("app").classList.add("hidden");
    return;
  }
  $("login-screen").classList.add("hidden");
  $("app").classList.remove("hidden");
  $("signed-user").textContent = me.username || "";
  if (!me.dev_no_auth) $("logout-btn").classList.remove("hidden");
  await loadOverview();
}

wireEvents();
boot();
