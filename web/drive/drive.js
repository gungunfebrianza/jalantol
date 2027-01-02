const $ = (id) => document.getElementById(id);
const shapes = {
  plus: "M12 5v14M5 12h14",
  close: "M5 5l14 14M19 5 5 19",
  pause: "M8 5v14m8-14v14",
  play: "M6 4l13 8L6 20Z",
  settings: "M3 6h3m4 0h11M3 12h11m4 0h3M3 18h4m4 0h10M6 4h4v4H6zM14 10h4v4h-4zM7 16h4v4H7z",
  film: "M3 5h18v14H3zM7 5v14M17 5v14M3 10h4m10 0h4M3 14h4m10 0h4",
  data: "M4 6a8 3 0 1 0 16 0 8 3 0 1 0-16 0v12a8 3 0 0 0 16 0V6M4 12a8 3 0 0 0 16 0",
  folder: "M2 6a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2zM2 10h20",
  photo: "M3 4h18v16H3zM3 16l5-5 4 4 3-3 6 6M14 8a1 1 0 1 0 2 0 1 1 0 1 0-2 0",
  pc: "M2 4h20v13H2zM12 17v4m-4 0h8",
  mac: "M4 5h16v12H4zM2 20h20",
  spark: "M3 4h18v7H3zM3 14h18v7H3zM6 7.5h1m-1 10h1",
  check: "M5 12l4 4 10-10",
  arrow: "M5 12h14m-6-6 6 6-6 6",
  clock: "M12 3a9 9 0 1 1 0 18 9 9 0 1 1 0-18M12 7v5l4 2",
};
const icon = (name) =>
  '<svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path d="' + shapes[name] + '"/></svg>';
document
  .querySelectorAll("[data-icon]")
  .forEach((b) => b.insertAdjacentHTML("afterbegin", icon(b.dataset.icon)));
const esc = (value) =>
  String(value ?? "").replace(
    /[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c],
  );
// --- Keyed DOM reconciliation -------------------------------------------
// patch() morphs a container towards new HTML instead of replacing it, so
// focus, selection, clicks in progress and CSS transitions survive polling.
// Children with data-key are matched by key (and moved); others by position.
// Elements marked data-preserve (loaded thumbnails) or data-busy (an action
// in flight) are left untouched.
const keyOf = (n) => (n.nodeType === 1 ? n.getAttribute("data-key") : null);
function morphAttrs(from, to) {
  for (const { name } of [...from.attributes]) if (!to.hasAttribute(name)) from.removeAttribute(name);
  for (const { name, value } of to.attributes) if (from.getAttribute(name) !== value) from.setAttribute(name, value);
  if (from.nodeName === "INPUT") {
    if (/^(checkbox|radio)$/.test(from.type)) from.checked = to.hasAttribute("checked");
    else if (from !== document.activeElement && to.hasAttribute("value") && from.value !== to.getAttribute("value"))
      from.value = to.getAttribute("value");
  }
  if (from.nodeName === "OPTION") from.selected = to.hasAttribute("selected");
}
function morphNode(from, to) {
  if (from.nodeType !== 1) {
    if (from.nodeValue !== to.nodeValue) from.nodeValue = to.nodeValue;
    return;
  }
  if (from.hasAttribute("data-preserve") || from.hasAttribute("data-busy") || from.isEqualNode(to)) return;
  morphAttrs(from, to);
  morphChildren(from, to);
}
function morphChildren(from, to) {
  const wanted = new Set();
  for (const n of to.childNodes) if (keyOf(n) != null) wanted.add(keyOf(n));
  const keyed = new Map();
  for (const n of [...from.childNodes]) {
    const k = keyOf(n);
    if (k == null) continue;
    // Drop stale rows first so kept rows (and focus inside them) need not move.
    if (!wanted.has(k) || keyed.has(k)) n.remove();
    else keyed.set(k, n);
  }
  let cur = from.firstChild;
  for (const want of [...to.childNodes]) {
    const k = keyOf(want);
    let match = null;
    if (k != null) {
      match = keyed.get(k) || null;
      if (match && match.nodeName !== want.nodeName) match = null;
      keyed.delete(k);
    } else if (
      cur &&
      keyOf(cur) == null &&
      cur.nodeType === want.nodeType &&
      (cur.nodeName === want.nodeName || (cur.nodeType === 1 && cur.hasAttribute("data-preserve")))
    )
      match = cur;
    if (!match) {
      from.insertBefore(want, cur);
      continue;
    }
    if (match === cur) cur = cur.nextSibling;
    else from.insertBefore(match, cur);
    morphNode(match, want);
  }
  while (cur) {
    const next = cur.nextSibling;
    cur.remove();
    cur = next;
  }
}
const template = document.createElement("template");
function patch(container, html) {
  if (container._jtHtml === html) return false;
  container._jtHtml = html;
  container._jtSignature = undefined;
  template.innerHTML = html;
  window.jtTranslate?.(template.content);
  morphChildren(container, template.content);
  template.innerHTML = "";
  return true;
}
// Adds a reconciliation key to the first element of a rendered fragment.
const keyed = (key, html) =>
  html.replace(/^\s*<([a-z][\w-]*)/i, (m) => m + ' data-key="' + esc(key) + '"');
function patchList(container, items, keyFn, renderFn, empty = "") {
  return patch(container, items.length ? items.map((x, i) => keyed(keyFn(x, i), renderFn(x, i))).join("") : empty);
}
// Disables a control until the async call settles, even across re-renders.
async function guard(el, fn) {
  if (el?.hasAttribute("data-busy")) return;
  el?.setAttribute("data-busy", "1");
  if (el) el.disabled = true;
  try {
    return await fn();
  } finally {
    if (el) {
      el.removeAttribute("data-busy");
      el.disabled = false;
      // Renders during the call skipped this control; let the next one update it.
      for (let n = el.parentNode; n; n = n.parentNode) n._jtHtml = n._jtSignature = undefined;
      if (el.isConnected && overview) render();
    }
  }
}
// Runs fn over items with bounded concurrency; never stops at a failure.
async function pool(items, limit, fn) {
  const results = new Array(items.length);
  let next = 0;
  const worker = async () => {
    while (next < items.length) {
      const i = next++;
      [results[i]] = await Promise.allSettled([Promise.resolve().then(() => fn(items[i], i))]);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
  return results;
}
const ago = (t) => {
  const s = Math.max(0, Date.now() / 1000 - t);
  return s < 90
    ? "just now"
    : s < 5400
      ? Math.round(s / 60) + " minutes ago"
      : s < 129600
        ? Math.round(s / 3600) + " hours ago"
        : Math.round(s / 86400) + " days ago";
};
// -------------------------------------------------------------------------
function bytes(n) {
  let unit = 0;
  n = Number(n);
  while (n >= 1000 && unit < 5) {
    n /= 1000;
    unit++;
  }
  return Number(n.toFixed(2)) + " " + ["B", "KB", "MB", "GB", "TB", "PB"][unit];
}
const dateFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "short", timeStyle: "medium" });
const date = (t) => {
  if (t == null || t === "") return "—";
  const d = new Date(Number(t) * 1000);
  return Number.isNaN(d.getTime()) ? "—" : dateFmt.format(d);
};
let owner = "",
  overview,
  devices = [],
  tab = "Transfers",
  filter = "All",
  offset = 0,
  request = 0,
  notice;
let series = [],
  previous = new Map(),
  lastTime = 0,
  wasBusy = false;
const prefs = () => overview.prefs;
const nativeDrive = window.__TAURI__?.core?.invoke;
// Operations that change nothing. Every other request carries an idempotency
// key so a retried or duplicated request is applied at most once.
const readOnly = new Set([
  "status", "overview", "inventory", "matches", "browse", "preview", "events", "activity", "history",
  "logs", "space", "receive", "thumbnail", "thumb", "login", "lock", "diff", "speed_test",
  "review_archive", "review_cleanup", "review_retention",
]);
// Keys for the open dialog: retrying the same request after a transport
// failure reuses its key; a new dialog or a server rejection starts fresh.
let dialogIdem = new Map();
const newIdem = () =>
  crypto.randomUUID?.() ||
  Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join("");
async function api(op, params = {}, { signal, timeout } = {}) {
  const body = { ...params, op };
  let retryKey;
  if (!readOnly.has(op) && !body.idem) {
    retryKey = $("dialog")?.open ? JSON.stringify(body) : null;
    body.idem = (retryKey && dialogIdem.get(retryKey)) || newIdem();
    if (retryKey) dialogIdem.set(retryKey, body.idem);
  }
  // A definite answer from the agent ends this logical action.
  const settled = () => retryKey && dialogIdem.delete(retryKey);
  if (nativeDrive) {
    const result = await nativeDrive("drive_request", { body }).catch((e) => {
      if (String(e).includes("Desktop locked")) location.replace("setup.html?locked");
      throw Error(String(e));
    });
    if (signal?.aborted) throw Error("Cancelled");
    settled();
    if (result.error) throw Error(result.error);
    return result;
  }
  const signals = [signal, timeout && AbortSignal.timeout?.(timeout)].filter(Boolean);
  const res = await fetch("/api", {
    method: "POST",
    headers: { Authorization: "Bearer " + owner, "Content-Type": "application/json" },
    redirect: "error",
    body: JSON.stringify(body),
    signal: signals.length > 1 && AbortSignal.any ? AbortSignal.any(signals) : signals[0],
  }).catch((e) => {
    throw e.name === "TimeoutError" ? Error("The agent did not answer in time. Retrying soon.") : e;
  });
  if (res.status === 401) {
    if (overview) location.reload();
    throw Error("Invalid key. Check the current Drive terminal.");
  }
  if (res.status === 429) throw Error("Too many login attempts. Wait a minute.");
  if (!res.ok) throw Error("Request failed. Check the agent.");
  const data = await res.json();
  settled();
  if (data.error) throw Error(data.error);
  return data;
}
// Writes only the changed settings, guarded by the revision they were based on.
async function saveSettings(next, base = prefs()) {
  const changes = Object.fromEntries(
    Object.entries(next).filter(([k, v]) => JSON.stringify(v) !== JSON.stringify(base[k])),
  );
  if (!Object.keys(changes).length) return false;
  try {
    await api(
      "settings",
      overview.prefs_rev == null ? { prefs: { ...prefs(), ...changes } } : { changes, rev: overview.prefs_rev },
    );
  } catch (e) {
    if (!String(e.message).includes("Settings changed elsewhere")) throw e;
    await refresh().catch(report);
    notify("Settings changed on another screen. Review the current values and try again.");
    throw Object.assign(
      Error("Settings changed on another screen. The current values are shown; apply your change again."),
      { conflict: true },
    );
  }
  return true;
}
function notify(text) {
  notices.unshift({ at: Date.now() / 1000, detail: text });
  notices.length = Math.min(50, notices.length);
  clearTimeout(notice);
  $("notice").textContent = text;
  $("notice").hidden = false;
  notice = setTimeout(() => ($("notice").hidden = true), 6000);
}
function drawStats() {
  const q = overview.drive.storageQuota || {},
    used = Number(q.usage || 0),
    limit = Number(q.limit);
  $("used").textContent = q.usage ? bytes(used) : "Unknown";
  $("capacity").textContent = limit ? "of " + bytes(limit) + " used" : "used · no reported limit";
  $("space").style.width = (limit ? Math.min(100, (100 * used) / limit) : 0) + "%";
  $("free").textContent = limit
    ? bytes(Math.max(0, limit - used)) + " available · account storage"
    : "Storage across Google services";
  const threshold = [95,90,80].find(n=>limit && used*100>=limit*n);
  if(threshold) $("free").textContent += " / Warning: " + threshold + "% threshold reached";
  $("who").textContent = overview.drive.user.emailAddress + " · " + bytes(q.usageInDrive || 0) + " in Drive";
  const p = prefs(),
    remain = p.budget * 1e9 - overview.spent;
  $("cap").textContent = p.quiet ? "Quiet · " + Math.min(p.speed, 2) + " MB/s" : "Limit " + p.speed + " MB/s";
  $("budgetBar").style.width = Math.min(100, overview.spent / 1e7 / p.budget) + "%";
  $("spent").textContent = bytes(overview.spent) + " reserved";
  $("budget").textContent = bytes(p.budget * 1e9) + " limit";
  $("budgetNote").textContent =
    remain > 0
      ? bytes(remain) + " left in your Jalantol budget."
      : "Daily limit reached. Waiting for midnight.";
  $("online").textContent = devices.filter((d) => !d.offline).length + " online";
  patch($("machines"), devices
    .map(
      (d) =>
        '<div class="device">' +
        icon(/spark/i.test(d.device) ? "spark" : /mac/i.test(d.device) ? "mac" : "pc") +
        '<div class="grow"><strong translate="no">' +
        esc(d.device) +
        "</strong><small>" +
        esc(d.offline || d.power || (d.encrypted ? "Encryption on" : "Connected")) +
        "</small></div>" +
        (d.offline ? "" : '<span class="dot"></span>') +
        "</div>",
    )
    .join(""));
  let stats = "";
  if (limit && overview.growth > 0)
    stats +=
      "<p>At recent growth, about " +
      Math.ceil(Math.max(0, limit - used) / overview.growth) +
      " days of space left.</p>";
  for (const d of devices.filter((d) => !d.offline)) {
    stats += '<p><b translate="no">' + esc(d.device) + "</b> · " + bytes(d.saved) + " duplicate transfers avoided</p>";
    for (const f of d.folders)
      stats += "<p>" + esc(f.dest) + " · " + bytes(f.bytes) + " · " + f.files + " versions</p>";
    if (d.older)
      stats +=
        "<p>" +
        bytes(d.older) +
        " in versions older than the latest three per file. Preview only. Nothing is deleted.</p>";
  }
  patch($("stats"), stats);
  const speed = series.at(-1) || 0;
  $("speed").textContent = speed.toFixed(1);
  const max = Math.max(1, ...series);
  const curve = Array.from(
    { length: 30 },
    (_, i) =>
      (i ? "L" : "M") +
      ((i * 280) / 29).toFixed(1) +
      " " +
      (62 - ((series.at(i - 30) || 0) * 57) / max).toFixed(1),
  ).join("");
  $("curve").setAttribute("d", curve);
  $("area").setAttribute("d", curve + "L280 66H0Z");
}
const action = (op, title, style = "outline tiny") =>
  '<button class="' + style + '" data-op="' + op + '">' + title + "</button>";
const badge = (kind, color = "") => '<div class="badge ' + color + '">' + icon(kind) + "</div>";
const state = (j) =>
  j.state === "review"
    ? "Review"
    : j.hold || prefs().paused || j.power
      ? "Waiting"
      : j.state === "uploading"
        ? "Uploading"
        : "Waiting";
// The ransomware guard's hold on this schedule's folder, if any.
const heldFor = (j) =>
  devices
    .find((d) => d.device === j.device)
    ?.info?.held?.find((h) => h.dest === j.dest && (h.source || "") === (j.source || ""));
function row(j) {
  const start = '<div data-id="' + esc(j.id) + '" data-device="' + esc(j.device) + '" ';
  const sub = '<small translate="no">' + esc(j.device) + " · " + esc(j.dest) + "</small>";
  const message = j.error ? "<small>" + esc(j.error) + "</small>" : "";
  if (tab === "Schedules")
    return (
      start +
      'class="line">' +
      badge("clock") +
      '<div class="grow"><strong>' +
      esc(j.source || "Entire source") +
      "</strong>" +
      sub +
      "<small>" +
      esc(j.rule) +
      " · #" +
      j.id +
      " · Next " +
      date(j.next) +
      "</small>" +
      message +
      '</div><div class="tools">' +
      (heldFor(j) ? action("allow", "Upload anyway") : "") +
      action("run", "Run now") +
      action("remove", "Remove", "action") +
      "</div></div>"
    );
  if (tab === "History" || tab === "Files")
    return (
      start +
      'class="line">' +
      picker(j) +
      badge("check") +
      '<button class="grow file" data-op="inspect"><strong translate="no" title="' +
      esc(j.path) +
      '">' +
      esc(j.path) +
      "</strong>" +
      sub +
      "<small>" +
      date(j.finished) +
      " · " +
      bytes(j.size) +
      (j.encrypted ? " · Encrypted" : "") +
      " · " +
      (j.state === "restoring" ? "Checking…" : "Verified at upload") +
      "</small>" +
      message +
      '</button><div class="tools"><a target="_blank" rel="noopener noreferrer" href="https://drive.google.com/open?id=' +
      encodeURIComponent(j.remote) +
      '">Drive</a>' +
      action("inspect", "Details", "action") +
      action("verify", "Verify", "action") +
      action("restore", "Restore") +
      "</div></div>"
    );
  const st = state(j),
    hold = j.hold || prefs().paused;
  const title =
    st === "Review"
      ? "Needs review"
      : hold
        ? "Paused"
        : j.power ||
          (st === "Uploading"
            ? j.rate
              ? bytes(j.rate) + "/s"
              : "Uploading"
            : j.error
              ? "Waiting"
              : "Queued");
  const eta =
    j.rate > 0 && st === "Uploading" ? Math.ceil((j.total - j.done) / j.rate / 60) + " min left" : "";
  const fileIcon = /\.(mov|mp4|mkv)$/i.test(j.path)
    ? badge("film", "purple")
    : /\.(jpg|png|jpeg)$/i.test(j.path)
      ? badge("photo", "blue")
      : badge("data");
  return (
    start +
    'class="job ' +
    (st === "Review" ? "review" : hold ? "paused" : "") +
    '">' +
    picker(j) +
    fileIcon +
    '<button class="grow file" data-op="details"><strong translate="no" title="' +
    esc(j.path) +
    '">' +
    esc(j.path.split("/").pop()) +
    "</strong><small>" +
    esc(j.device) +
    " · " +
    bytes(j.done) +
    " / " +
    bytes(j.total) +
    "</small></button>" +
    '<div class="progress"><div class="spread"><b>' +
    esc(title) +
    "</b><span>" +
    eta +
    '</span></div><div class="track"><div style="width:' +
    Math.min(100, (j.done * 100) / (j.total || 1)) +
    '%"></div></div></div>' +
    '<div class="tools">' +
    (st === "Review"
      ? action("details", "Review", "tiny warn")
      : prefs().paused
        ? action("details", "Details")
        : action(j.hold ? "resume" : "pause", j.hold ? "Resume" : "Pause")) +
    "</div></div>"
  );
}
function render() {
  const queue = tab === "Transfers",
    scheduled = tab === "Schedules";
  document.querySelectorAll("[data-tab]").forEach((b) => {
    const active = b.dataset.tab === tab;
    b.classList.toggle("active", active);
    b.setAttribute("aria-pressed", String(active));
    if (active) b.setAttribute("aria-current", "page");
    else b.removeAttribute("aria-current");
  });
  $("title").textContent = queue ? "Drive uploads" : tab;
  $("subtitle").textContent = queue
    ? "Manage uploads from your devices to Google Drive."
    : scheduled
      ? "Schedules use the source device’s local time."
      : "Browse versions and restore to a separate folder on the source device.";
  $("section").textContent = queue ? "Upload queue" : scheduled ? "Scheduled folders" : "File versions";
  patch($("new"), icon("plus") + (scheduled ? "New schedule" : "New upload"));
  $("pause").hidden = !queue;
  patch(
    $("pause"),
    icon(prefs().paused || prefs().drain ? "play" : "pause") +
      (prefs().paused || prefs().drain ? "Resume all" : "Pause all"),
  );
  $("filters").hidden = !queue;
  $("searchbar").hidden = tab !== "History";
  patch(
    $("filters"),
    ["All", "Uploading", "Waiting", "Review"]
      .map(
        (f) =>
          '<button class="' + (filter === f ? "active" : "") + '" data-filter="' + f + '" aria-pressed="' + (filter === f) + '">' + f + "</button>",
      )
      .join(""),
  );
  if (!queue && !scheduled && !["Files", "History"].includes(tab)) {
    drawStats();
    workspace([]);
    return;
  }
  const key = queue ? "jobs" : scheduled ? "schedules" : "history";
  const favorites = !queue && !scheduled && onlyFav ? new Set(remembered("Fav")) : null;
  const list = devices
    .flatMap((d) => (d[key] || []).map((j) => ({ ...j, device: d.device, power: d.power })))
    .filter((j) => !queue || !projectQueue || j.path.startsWith(projectQueue + "/"))
    .filter((j) => !queue || filter === "All" || filter === state(j))
    .filter((j) => !favorites || favorites.has(idFor(j)));
  $("prev").disabled = offset === 0;
  $("next").disabled = !devices.some((d) => d.history?.length === 50);
  const count = devices.reduce((sum, d) => sum + (d.count || 0), 0);
  $("number").textContent = queue && !projectQueue ? count : list.length;
  // Skip building rows at all when nothing they show has changed.
  const truncated = queue && devices.some((d) => (projectQueue ? d.jobs?.length === 100 : d.count > 100));
  const held = scheduled ? devices.map((d) => d.info?.held) : null;
  const listSig = list.map((j) => [
    j.device,
    j.id,
    j.state,
    j.done,
    j.total,
    j.hold,
    j.error,
    j.finished,
    j.power,
    j.next,
    j.rule,
    j.rate ? Math.round(j.rate / 1024) : 0,
  ]);
  const signature = JSON.stringify([tab, filter, view, onlyFav, prefs().paused, [...selected], truncated, listSig, held]);
  if ($("rows")._jtSignature !== signature) {
    const kind = queue ? "j:" : scheduled ? "s:" : "h:";
    const items = list.map((j) => [kind + idFor(j), row(j)]);
    if (truncated)
      items.push(["more", '<p class="pad muted">Showing the first 100 jobs per device. More load as uploads finish.</p>']);
    patchList(
      $("rows"),
      items,
      ([k]) => k,
      ([, html]) => html,
      queue
        ? (allJobs("history").length === 0
            ? '<div class="empty"><h3>Nothing in this view</h3><p>First time here? Start in 3 quick steps: preview your first upload, add a daily schedule, then export a recovery kit.</p><div class="tools" style="justify-content:center;margin-top:10px">' +
              button("source", "1. Preview first upload") +
              button("backups", "2. Browse snapshots") +
              '</div></div>'
            : '<div class="empty"><h3>Nothing in this view</h3><p>Select New upload to preview an approved folder.</p></div>')
        : favorites
          ? '<p class="empty">No favorites on this page.</p>'
          : '<p class="empty">Nothing here yet.</p>',
    );
    $("rows")._jtSignature = signature;
  }
  drawStats();
  workspace(list);
}
// Coalesces refresh requests: at most one in flight and one queued. While the
// page is hidden nothing is fetched; becoming visible refreshes immediately.
let refreshing = null,
  refreshQueued = false;
function refreshSoon() {
  if (document.visibilityState === "hidden") return refreshing || Promise.resolve();
  if (refreshing) {
    refreshQueued = true;
    return refreshing;
  }
  refreshing = (async () => {
    try {
      do {
        refreshQueued = false;
        try {
          await refresh();
        } catch (err) {
          report(err);
        }
      } while (refreshQueued && document.visibilityState !== "hidden");
    } finally {
      refreshing = null;
    }
  })();
  return refreshing;
}
document.addEventListener("visibilitychange", () => {
  // Anything may have changed while hidden: refresh at once on return.
  if (document.visibilityState === "visible" && overview && owner) refreshSoon();
});
async function refresh() {
  const seq = ++request,
    info = await api("overview", {}, { timeout: 20000 });
  const data = await Promise.all(
    info.devices.map(async (device) => {
      try {
        return await api(
          "status",
          { device, project: projectQueue, search: $("search").value, offset },
          { timeout: 20000 },
        );
      } catch (e) {
        return { device, offline: "Waiting for device · " + e.message };
      }
    }),
  );
  if (seq !== request) return;
  overview = info;
  devices = data;
  const current = new Map(),
    time = performance.now();
  let rate = 0;
  for (const d of data) {
    for (const j of [...(d.jobs || []), ...(d.history || [])]) {
      const key = d.device + ":" + j.id;
      j.rate = previous.has(key)
        ? (Math.max(0, j.done - previous.get(key)) * 1000) / Math.max(1, time - lastTime)
        : 0;
      rate += j.rate;
      current.set(key, j.done);
    }
  }
  if (!lastTime || time - lastTime > 1000) {
    previous = current;
    lastTime = time;
    series.push(rate / 1e6);
    series = series.slice(-30);
  }
  const busy = devices.some((d) => d.count > 0);
  if (wasBusy && !busy && !devices.some((d) => d.offline) && prefs().notify) {
    completionSound();
    notify("Upload queue is empty. Check History for verified files.");
    if (window.Notification?.permission === "granted")
      new Notification("Jalantol", { body: "Queue empty. Review completed files in History." });
  }
  wasBusy = busy;
  $("error").textContent = "";
  render();
}
function report(e) {
  $("error").textContent = e.message;
}
function sanitizeOwnerKey(raw) {
  return raw.trim().replace(/^(?:owner|access)\s+key:\s*/i, "").trim().replace(/^["']|["']$/g, "").trim();
}
function hideOwnerKey() {
  if ($("owner")) $("owner").type = "password";
  if ($("toggleOwner")) {
    $("toggleOwner").textContent = "Show";
    $("toggleOwner").setAttribute("aria-pressed", "false");
    $("toggleOwner").setAttribute("aria-label", "Show owner key");
  }
}
if ($("toggleOwner")) {
  $("toggleOwner").onclick = () => {
    const show = $("owner").type === "password";
    $("owner").type = show ? "text" : "password";
    $("toggleOwner").textContent = show ? "Hide" : "Show";
    $("toggleOwner").setAttribute("aria-pressed", String(show));
    $("toggleOwner").setAttribute("aria-label", show ? "Hide owner key" : "Show owner key");
  };
}
addEventListener("blur", hideOwnerKey);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) hideOwnerKey();
});
if ($("quick")?.querySelector("kbd") && /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent)) {
  $("quick").querySelector("kbd").textContent = "⌘K";
}
$("login").onsubmit = (e) => {
  e.preventDefault();
  hideOwnerKey();
  return signIn(sanitizeOwnerKey($("owner").value));
};
let signingIn = false;
async function signIn(credential) {
  // One attempt at a time: a click during a retry's wait replaces the wait.
  if (signingIn) return;
  signingIn = true;
  clearTimeout(nativeTimer);
  owner = credential;
  $("gate").classList.add("loading");
  $("failure").textContent = "Connecting…";
  try {
    owner = (await api("login")).session;
    lastInput=Date.now();
    await refresh();
    $("owner").value = "";
    $("gate").hidden = true;
    $("menu").hidden = $("main").hidden = $("prefs").hidden = false;
    document.body.classList.add("ready");
    for (const id of ["quick", "bell", "collapse"]) $(id).hidden = false;
    events();
    prefill();
  } catch (err) {
    owner = "";
    $("gate").classList.remove("loading");
    if (nativeDrive) return nativeRetry(err);
    $("failure").textContent = err.message;
  } finally {
    signingIn = false;
  }
}
// The desktop app has no owner key to type: while its agent starts or
// restarts, say so and try again by itself, a little later each time.
let nativeTries = 0,
  nativeTimer = null;
function nativeRetry(err) {
  clearTimeout(nativeTimer);
  const wait = Math.min(30, 2 ** Math.min(nativeTries++, 5));
  $("failure").textContent = "Waiting for the Drive agent (" + err.message + "). Trying again in " + wait + " s.";
  nativeTimer = setTimeout(() => signIn("desktop"), wait * 1000);
}
if (!nativeDrive) {
  const params = new URLSearchParams(location.hash.slice(1));
  const launch = params.get("launch");
  if (launch && /^[a-f0-9]{64}$/.test(launch)) {
    params.delete("launch");
    history.replaceState(null, "", location.pathname + (params.toString() ? "#" + params : ""));
    window.addEventListener("DOMContentLoaded", () => signIn(launch), { once: true });
  }
}
function go(t) {
  if (projectQueue && t !== "Transfers") {
    projectQueue = null;
    refresh().catch(report);
  }
  selected.clear();
  if (t === "Storage" && tab !== t) lastScan = 0;
  if (tab === "Storage" && t !== "Storage") dropStorageCache();
  if (tab === "Activity log" && t !== "Activity log") onlyWarnLogs = false;
  if (["Files", "History"].includes(tab) && !["Files", "History"].includes(t)) clearThumbnails();
  // Another page starts at its first page, not where the last one was left.
  const paged = tab !== t && offset !== 0;
  if (tab !== t) offset = 0;
  tab = t;
  document.body.classList.remove("mobileMenu");
  $("collapse")?.setAttribute("aria-expanded", "false");
  filter = "All";
  render();
  if (paged && overview) refreshSoon();
}
if (nativeDrive) {
  document.addEventListener("click", (e) => {
    const a = e.target.closest?.('a[href^="https://drive.google.com/"],a[href^="https://console.cloud.google.com/"]');
    if (!a) return;
    e.preventDefault();
    nativeDrive("open_external", { url: a.href }).catch(report);
  });
}
document.querySelectorAll("[data-tab]").forEach((b) => (b.onclick = () => {
  if (b.dataset.tab === "Activity log") onlyWarnLogs = false;
  go(b.dataset.tab);
}));
// The desktop app can also share or sync a folder; a browser dashboard cannot.
if (nativeDrive) {
  $("shareFolder").hidden = false;
  $("shareFolder").onclick = () => location.assign("share.html");
  // Files dropped on the window open the send window.
  window.__TAURI__.webview?.getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type === "drop") window.__TAURI__.core.invoke("open_send_window", { paths: payload.paths });
  });
  if ($("syncFolder")) {
    $("syncFolder").hidden = false;
    $("syncFolder").onclick = () => location.assign("sync.html");
  }
}
$("filters").onclick = (e) => {
  if (e.target.dataset.filter) {
    filter = e.target.dataset.filter;
    render();
  }
};
let locking = false;
$("reset").onclick = async () => {
  if (locking) return;
  locking = true;
  window.jtSound?.cancelSpeech?.();
  if (typeof stream !== "undefined") stream?.abort();
  if (typeof eventsAbort !== "undefined") eventsAbort?.abort();
  if ($("dialog")?.open) $("dialog").close();
  $("menu").hidden = $("main").hidden = $("prefs").hidden = true;
  for (const id of ["quick", "bell", "collapse", "notice"]) {
    if ($(id)) $(id).hidden = true;
  }
  for (const id of ["rows", "machines", "stats", "toolbar"]) {
    if ($(id)) $(id).replaceChildren();
  }
  for (const id of ["who", "used", "error", "notice", "capacity", "free", "roadState", "spent", "budget", "budgetNote", "speed", "online"]) {
    if ($(id)) $(id).textContent = "";
  }
  if ($("notice")) $("notice").hidden = true;
  if (Array.isArray(notices)) notices.length = 0;
  if ($("search")) $("search").value = "";
  if ($("logSearch")) $("logSearch").value = "";
  if (typeof clearThumbnails === "function") clearThumbnails();
  if (typeof dropStorageCache === "function") dropStorageCache();
  try { sessionStorage.removeItem("jtClear"); } catch {}
  // Favorites and Recent stay: they are device:id pairs, no paths or names.
  try {
    await api("lock", {}, { timeout: 10000 });
  } catch {
  } finally {
    owner = "";
    if (nativeDrive) location.replace("setup.html?locked");
    else location.reload();
  }
};
$("prev").onclick = () => {
  offset = Math.max(0, offset - 50);
  refresh().catch(report);
};
$("next").onclick = () => {
  offset += 50;
  refresh().catch(report);
};
let delay;
$("search").oninput = () => {
  clearTimeout(delay);
  delay = setTimeout(() => {
    offset = 0;
    refresh().catch(report);
  }, 300);
};
$("pause").onclick = () =>
  guard($("pause"), async () => {
    try {
      await saveSettings({ paused: !(prefs().paused || prefs().drain), pause_until: 0, drain: false });
      await refresh();
    } catch (e) {
      report(e);
    }
  });
let dialogSearchTimer = null;
$("close").onclick = () => $("dialog").close();
$("dialog").addEventListener("close", () => {
  if ($("dialog").open) return;
  clearTimeout(dialogSearchTimer);
  dialogSearchTimer = null;
  $("form").onclick = null;
  $("form").onsubmit = null;
  $("form").replaceChildren();
});
function modal(title, html, label, submit) {
  $("form").onclick = null;
  $("dialog").classList.toggle("drawer", title.includes("details"));
  $("dialogTitle").textContent = title;
  $("form").innerHTML =
    html +
    '<span role="alert" id="problem"></span><button class="primary" id="submit">' +
    label +
    "</button>";
  const send = $("submit"),
    msg = $("problem");
  let sending = false;
  dialogIdem = new Map();
  $("form").onsubmit = async (e) => {
    e.preventDefault();
    if (sending) return;
    sending = true;
    send.disabled = true;
    msg.textContent = "Working…";
    try {
      const stay = await submit();
      if (!send.isConnected) return;
      if (stay) {
        msg.textContent = "";
        return;
      }
      $("dialog").close();
      await refresh();
    } catch (err) {
      msg.textContent = err.message;
    } finally {
      sending = false;
      send.disabled = false;
    }
  };
  if (!$("dialog").open) $("dialog").showModal();
  const firstField = $("form").querySelector("input:not([type=hidden]):not(:disabled), select:not(:disabled), textarea:not(:disabled)");
  if (firstField) firstField.focus();
}
function settings() {
  const p = prefs();
  const toggles = {
    awake: "Prevent sleep during transfers",
    drain: "Finish active files before pausing",
    quiet: "Quiet mode · maximum 2 MB/s",
    battery: "Pause on battery power",
    metered: "Pause on detected metered networks",
    notify: "Notify when the queue empties",
    adaptive: "Adapt transfer speed, buffering and concurrency to resource pressure",
    heal: "Automatically repair damaged backups from verified content. May download or upload entire files.",
    monthly: "Verify a random backup each month",
    autokit: "Keep a recovery kit on Drive, encrypted with the recovery key, after new snapshots",
    dedup: "Reuse verified content across paired devices. Duplicate paths share one Drive object; a small marker keeps each path restorable.",
  };
  modal(
    "Upload settings",
    '<label>Combined speed limit (MB/s)<input required id="speedInput" type="number" min="1" max="1000" value="' +
      p.speed +
      '"></label>' +
      '<label>Daily budget (GB)<input required id="daily" type="number" min="1" max="20000" value="' +
      p.budget +
      '"></label><small>Resets at coordinator midnight. This cap is separate from Google’s limits.</small><div class="settings">' +
      Object.entries(toggles)
        .map(
          ([k, v]) =>
            '<label><input type="checkbox" id="opt' +
            k +
            '" ' +
            (p[k] ? "checked" : "") +
            ">" +
            v +
            "</label>",
        )
        .join("") +
      "</div>" +
      settingsFields(p),
    "Apply to all devices",
    async () => {
      const values = {
        ...readSettings(),
        speed: +$("speedInput").value,
        budget: +$("daily").value,
      };
      for (const k of Object.keys(toggles)) values[k] = $("opt" + k).checked;
      if (values.notify && !p.notify && window.Notification?.permission === "default")
        await Notification.requestPermission();
      try {
        await saveSettings(values, p);
      } catch (e) {
        if (!e.conflict) throw e;
        // Show the values that are current now; the user applies again.
        settings();
        $("problem").textContent = e.message;
        return true;
      }
    },
  );
}
$("limit").onclick = $("cap").onclick = $("prefs").onclick = settings;
$("new").onclick = () => {
  const online = devices.filter((d) => !d.offline && !d.info.readonly);
  if (!online.length) return notify("Waiting for a source device");
  let plan = null;
  modal(
    tab === "Schedules" ? "New schedule" : "New upload",
    '<label>Source device<select id="device">' +
      online.map((d) => '<option translate="no">' + esc(d.device) + "</option>").join("") +
      "</select></label>" +
      '<label>File or folder<select id="source"></select></label><div class="tools" id="browseTools"><button type="button" class="outline tiny" id="rootSource">Root</button><input type="search" placeholder="Filter this folder" aria-label="Filter folder" id="filterSource"><button type="button" class="outline tiny" id="sourceBack">Back</button><button type="button" class="outline tiny" id="sourceNext">More</button></div><label>Destination under Jalantol / <span id="prefix"></span><input required id="destination" maxlength="200"></label>' +
      '<label>When<select id="when">' +
      (tab === "Schedules" ? "" : '<option value="once">Now</option>') +
      '<option value="watch">Watch for changes</option><option value="daily">Every day</option><option value="sunday">Sundays</option></select></label><input id="time" aria-label="Time on source device" type="time" value="01:00">' +
      '<div class="info" id="preview"></div>',
    "Preview",
    async () => {
      if (!plan) {
        if ($("source").disabled) throw Error("Wait for the file list.");
        const when = $("when").value;
        const args = {
          device: $("device").value,
          source: $("source").value,
          dest: $("destination").value.trim(),
          rule: when + ($("time").hidden ? "" : "@" + $("time").value),
        };
        const res = await api("preview", args);
        if (!$("dialog").open || !$("preview")) return true;
        if (
          args.device !== $("device").value ||
          args.source !== $("source").value ||
          args.dest !== $("destination").value.trim() ||
          args.rule !== $("when").value + ($("time").hidden ? "" : "@" + $("time").value)
        )
          throw Error("Selection changed. Preview again.");
        plan = { ...args, token: res.token };
        const q = overview.drive.storageQuota || {};
        $("preview").innerHTML =
          "<strong>" +
          res.count +
          " files · " +
          bytes(res.bytes) +
          "</strong><small>" +
          res.identical +
          " identical · " +
          bytes(res.saved) +
          " skipped · " +
          res.excluded +
          " excluded or pending</small><small>My Drive / Jalantol / " +
          esc(args.device) +
          " / " +
          esc(args.dest) +
          " / " +
          esc(args.source) +
          "</small>" +
          (q.limit && res.bytes > Number(q.limit) - Number(q.usage)
            ? "<small>Warning: insufficient reported storage</small>"
            : "") +
          (res.bytes > prefs().budget * 1e9 - overview.spent
            ? "<small>Exceeds today’s remaining budget. Some uploads may wait.</small>"
            : "");
        $("preview").insertAdjacentHTML("beforeend", planDetails(res));
        // Kept per folder: Strict for documents that rarely change, Off for
        // folders an app rewrites whole (renders, builds).
        $("preview").insertAdjacentHTML(
          "beforeend",
          '<label>Ransomware guard<select id="guardmode">' +
            [
              ["normal", "Normal: hold when much changes at once"],
              ["strict", "Strict: hold on smaller changes too"],
              ["off", "Off: never hold this folder"],
            ]
              .map(([v, t]) => '<option value="' + v + '"' + (res.guard_mode === v ? " selected" : "") + ">" + t + "</option>")
              .join("") +
            "</select></label>",
        );
        if (res.guard) {
          $("preview").insertAdjacentHTML("afterbegin", '<small class="warn">' + esc(res.guard) + "</small>");
          plan.allow = true;
        }
        if (when === "once" && q.limit && res.bytes > Number(q.limit) - Number(q.usage)) {
          plan = null;
          throw Error(
            "Your latest reported Google storage is too low. Choose a smaller source or refresh the account.",
          );
        }
        $("submit").textContent = res.guard ? "Upload anyway" : when === "once" ? "Queue upload" : "Save schedule";
        return true;
      }
      // Only a changed setting: turning the guard off asks for the OS sign-in.
      const guard = $("guardmode");
      plan.guard = guard && !guard.selectedOptions[0].defaultSelected ? guard.value : undefined;
      await api("queue", plan);
      go(plan.rule === "once" ? "Transfers" : "Schedules");
      notify("Saved on " + plan.device);
    },
  );
  const reset = () => {
    plan = null;
    $("submit").textContent = "Preview";
    $("time").hidden = ["watch", "once"].includes($("when").value);
    const d = online.find((d) => d.device === $("device").value);
    $("prefix").textContent = d.device;
    $("preview").textContent =
      (d.encrypted ? "Encrypted" : "Unencrypted") +
      " · Originals stay on the source. Schedules use its local time and replace a matching folder rule.";
  };
  let browseSeq = 0,
    page = 0,
    folder = "",
    searchTimer;
  async function browse(source, offset = 0, filter = "") {
    folder = source;
    page = offset;
    $("filterSource").value = filter;
    reset();
    const device = $("device").value,
      sourceEl = $("source"),
      version = ++browseSeq;
    $("submit").disabled = true;
    sourceEl.disabled = true;
    try {
      const { dirs, files, more } = await api("browse", { device, source, offset, filter });
      if (version !== browseSeq || !sourceEl.isConnected || device !== $("device").value) return;
      const choices = source
        ? [
            source,
            "",
            ...source
              .split("/")
              .slice(0, -1)
              .map((_, i) =>
                source
                  .split("/")
                  .slice(0, i + 1)
                  .join("/"),
              ),
          ]
        : [""];
      sourceEl.replaceChildren(
        ...choices.concat(dirs).map((dir) => new Option(dir || "Entire approved folder", dir)),
        ...files.map((path) => new Option("File · " + path, path)),
      );
      $("sourceNext").disabled = !more;
      $("sourceBack").disabled = offset === 0;
      $("submit").disabled = false;
      sourceEl.disabled = false;
      $("problem").textContent = "";
    } catch (e) {
      if (sourceEl.isConnected && version === browseSeq) {
        sourceEl.disabled = false;
        $("problem").textContent = e.message + " · Choose Root to start again.";
      }
    }
  }
  $("device").onchange = () => {
    const d = online.find((d) => d.device === $("device").value);
    $("destination").value = d.last;
    browse(initialSource ?? d.info.source ?? "");
    initialSource = null;
  };
  $("source").onchange = () => browse($("source").value);
  $("rootSource").onclick = () => browse("");
  $("sourceNext").onclick = () => browse(folder, page + 250, $("filterSource").value);
  $("sourceBack").onclick = () => browse(folder, Math.max(0, page - 250), $("filterSource").value);
  $("filterSource").oninput = () => {
    clearTimeout(searchTimer);
    clearTimeout(dialogSearchTimer);
    const inputEl = $("filterSource");
    searchTimer = dialogSearchTimer = setTimeout(() => {
      if (inputEl.isConnected && $("dialog").open) browse(folder, 0, inputEl.value);
    }, 300);
  };
  for (const id of ["when", "time", "destination"]) $(id).oninput = reset;
  $("device").onchange();
};
$("rows").onclick = async (e) => {
  const btn = e.target.closest("[data-op]");
  if (!btn) return;
  const holder = btn.closest("[data-id]");
  if (!holder) return;
  const { device, id } = holder.dataset,
    params = { device, id: +id };
  const op = btn.dataset.op;
  const act = async (name) => {
    await api(name, params);
    notify("Request accepted on " + device);
  };
  if (op === "inspect") {
    inspect(device, +id);
    return;
  }
  if (op === "allow") {
    const s = devices.find((d) => d.device === device)?.schedules?.find((s) => s.id === +id),
      h = s && heldFor({ ...s, device });
    if (!h) return refreshSoon();
    return modal(
      "Upload anyway",
      "<p>" +
        esc(device + " · " + h.dest + (h.source ? " / " + h.source : "")) +
        " · The files as they are now become the newest snapshot. Earlier snapshots stay, so you can still restore from them.</p>",
      "Upload anyway",
      async () => {
        await api("allow", { device, source: h.source, dest: h.dest });
        notify("Upload allowed once · " + h.dest + " runs again shortly");
        refreshSoon();
      },
    );
  }
  if (op === "details") {
    const j = devices.find((d) => d.device === device)?.jobs?.find((j) => j.id === +id);
    if (!j) {
      notify("This transfer has finished or moved. Refreshing the queue.");
      refreshSoon();
      return;
    }
    const canRemove = j.state === "review" || (j.hold && j.state !== "uploading");
    modal(
      "Transfer details",
      '<div class="info">' +
        esc(j.path) +
        "<small>My Drive / Jalantol / " +
        esc(device) +
        " / " +
        esc(j.dest) +
        "</small><small>" +
        bytes(j.done) +
        " / " +
        bytes(j.total) +
        (j.encrypted ? " · Encrypted" : "") +
        "</small></div><p>" +
        esc(j.error || "The source stays in place.") +
        "</p>" +
        "<small>SHA-256 · " +
        esc(j.hash) +
        '</small><button type="button" class="outline" id="priority">Move to front</button>' +
        (canRemove
          ? '<small>For changed files, remove this job and preview the current source again. Removing a job keeps existing Drive files.</small><button type="button" class="outline" id="discard">Remove from queue</button>'
          : ""),
      j.state === "review" ? "Retry" : j.hold ? "Resume" : "Pause",
      () => act(j.state === "review" || j.hold ? "resume" : "pause"),
    );
    $("priority").disabled = j.state !== "queued";
    $("priority").onclick = (ev) =>
      guard(ev.currentTarget, async () => {
        try {
          await act("priority");
          $("dialog").close();
          refreshSoon();
        } catch (err) {
          $("problem").textContent = err.message;
        }
      });
    if (canRemove)
      $("discard").onclick = (ev) =>
        guard(ev.currentTarget, async () => {
          try {
            await act("cancel");
            $("dialog").close();
            await refresh();
          } catch (err) {
            $("problem").textContent = err.message;
          }
        });
  } else if (["restore", "verify", "remove"].includes(op)) {
    modal(
      op === "restore" ? "Restore a copy" : op === "verify" ? "Verify this version" : "Remove schedule",
      "<p>" +
        esc(device) +
        " · " +
        (op === "restore"
          ? "Download to a new path in the configured restore folder. Existing files stay unchanged."
          : op === "verify"
            ? "Download this version and check the original checksum. No local copy will be kept."
            : "Stop future runs. Already queued files stay in place.") +
        "</p>",
      "Confirm",
      () => act(op),
    );
  } else {
    // Run now, Pause and Resume act immediately: one request per click.
    await guard(btn, async () => {
      try {
        await act(op);
        await refresh();
      } catch (err) {
        report(err);
      }
    });
  }
};
