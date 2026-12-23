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
function bytes(n) {
  let unit = 0;
  n = Number(n);
  while (n >= 1000 && unit < 5) {
    n /= 1000;
    unit++;
  }
  return Number(n.toFixed(2)) + " " + ["B", "KB", "MB", "GB", "TB", "PB"][unit];
}
const date = (t) => new Date(t * 1000).toLocaleString();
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
async function api(op, params = {}) {
  if (nativeDrive) {
    const result = await nativeDrive("drive_request", { body: { ...params, op } }).catch(e => { if(String(e).includes("Desktop locked")) location.replace("setup.html?locked"); throw Error(String(e)); });
    if (result.error) throw Error(result.error);
    return result;
  }
  const res = await fetch("/api", {
    method: "POST",
    headers: { Authorization: "Bearer " + owner, "Content-Type": "application/json" },
    redirect: "error",
    body: JSON.stringify({ ...params, op }),
  });
  if (res.status === 401) {
    if (overview) location.reload();
    throw Error("Invalid key. Check the current Drive terminal.");
  }
  if (res.status === 429) throw Error("Too many login attempts. Wait a minute.");
  if (!res.ok) throw Error("Request failed. Check the agent.");
  const data = await res.json();
  if (data.error) throw Error(data.error);
  return data;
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
  $("machines").innerHTML = devices
    .map(
      (d) =>
        '<div class="device">' +
        icon(/spark/i.test(d.device) ? "spark" : /mac/i.test(d.device) ? "mac" : "pc") +
        '<div class="grow"><strong>' +
        esc(d.device) +
        "</strong><small>" +
        esc(d.offline || d.power || (d.encrypted ? "Encryption on" : "Connected")) +
        "</small></div>" +
        (d.offline ? "" : '<span class="dot"></span>') +
        "</div>",
    )
    .join("");
  let stats = "";
  if (limit && overview.growth > 0)
    stats +=
      "<p>At recent growth, about " +
      Math.ceil(Math.max(0, limit - used) / overview.growth) +
      " days of space left.</p>";
  for (const d of devices.filter((d) => !d.offline)) {
    stats += "<p><b>" + esc(d.device) + "</b> · " + bytes(d.saved) + " duplicate transfers avoided</p>";
    for (const f of d.folders)
      stats += "<p>" + esc(f.dest) + " · " + bytes(f.bytes) + " · " + f.files + " versions</p>";
    if (d.older)
      stats +=
        "<p>" +
        bytes(d.older) +
        " in versions older than the latest three per file. Preview only. Nothing is deleted.</p>";
  }
  $("stats").innerHTML = stats;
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
function row(j) {
  const start = '<div data-id="' + j.id + '" data-device="' + esc(j.device) + '" ';
  const sub = "<small>" + esc(j.device) + " · " + esc(j.dest) + "</small>";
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
      '<button class="grow file" data-op="inspect"><strong title="' +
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
    '<button class="grow file" data-op="details"><strong title="' +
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
    b.classList.toggle("active", b.dataset.tab === tab);
    b.setAttribute("aria-pressed", b.dataset.tab === tab);
  });
  $("title").textContent = queue ? "Drive uploads" : tab;
  $("subtitle").textContent = queue
    ? "Manage uploads from your devices to Google Drive."
    : scheduled
      ? "Schedules use the source device’s local time."
      : "Browse versions and restore to a separate folder on the source device.";
  $("section").textContent = queue ? "Upload queue" : scheduled ? "Scheduled folders" : "File versions";
  $("new").innerHTML = icon("plus") + (scheduled ? "New schedule" : "New upload");
  $("pause").hidden = !queue;
  $("pause").innerHTML =
    icon(prefs().paused || prefs().drain ? "play" : "pause") +
    (prefs().paused || prefs().drain ? "Resume all" : "Pause all");
  $("filters").hidden = !queue;
  $("searchbar").hidden = tab !== "History";
  $("filters").innerHTML = ["All", "Uploading", "Waiting", "Review"]
    .map(
      (f) =>
        '<button class="' + (filter === f ? "active" : "") + '" data-filter="' + f + '">' + f + "</button>",
    )
    .join("");
  if (!queue && !scheduled && !["Files", "History"].includes(tab)) {
    drawStats();
    workspace([]);
    return;
  }
  const key = queue ? "jobs" : scheduled ? "schedules" : "history";
  const list = devices
    .flatMap((d) => (d[key] || []).map((j) => ({ ...j, device: d.device, power: d.power })))
    .filter((j) => !queue || !projectQueue || j.path.startsWith(projectQueue + "/"))
    .filter((j) => !queue || filter === "All" || filter === state(j));
  $("prev").disabled = offset === 0;
  $("next").disabled = !devices.some((d) => d.history?.length === 50);
  const count = devices.reduce((sum, d) => sum + (d.count || 0), 0);
  $("number").textContent = queue && !projectQueue ? count : list.length;
  $("rows").innerHTML =
    list.map(row).join("") ||
    (queue
      ? '<div class="empty"><h3>Nothing in this view</h3><p>Select New upload to preview an approved folder.</p></div>'
      : '<p class="empty">Nothing here yet.</p>');
  if (queue && devices.some((d) => projectQueue ? d.jobs?.length === 100 : d.count > 100))
    $("rows").insertAdjacentHTML(
      "beforeend",
      '<p class="pad muted">Showing the first 100 jobs per device. More load as uploads finish.</p>',
    );
  drawStats();
  workspace(list);
}
async function refresh() {
  const seq = ++request,
    info = await api("overview");
  const data = await Promise.all(
    info.devices.map(async (device) => {
      try {
        return await api("status", { device, project: projectQueue, search: $("search").value, offset });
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
$("login").onsubmit = (e) => {
  e.preventDefault();
  return signIn($("owner").value.trim());
};
async function signIn(credential) {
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
    $("gate").classList.remove("loading");
    $("failure").textContent = err.message;
  }
}
if (!nativeDrive) {
  const params = new URLSearchParams(location.hash.slice(1));
  const launch = params.get("launch");
  if (launch && /^[a-f0-9]{64}$/.test(launch)) {
    params.delete("launch");
    history.replaceState(null, "", location.pathname + "#" + params);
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
  tab = t;
  document.body.classList.remove("mobileMenu");
  filter = "All";
  render();
}
document.querySelectorAll("[data-tab]").forEach((b) => (b.onclick = () => go(b.dataset.tab)));
$("filters").onclick = (e) => {
  if (e.target.dataset.filter) {
    filter = e.target.dataset.filter;
    render();
  }
};
$("reset").onclick = async () => {
  try {
    await api("lock");
  } finally {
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
$("pause").onclick = async () => {
  try {
    await api("settings", {
      prefs: { ...prefs(), paused: !(prefs().paused || prefs().drain), pause_until: 0, drain: false },
    });
    await refresh();
  } catch (e) {
    report(e);
  }
};
$("close").onclick = () => $("dialog").close();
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
  $("form").onsubmit = async (e) => {
    e.preventDefault();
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
      send.disabled = false;
    }
  };
  $("dialog").showModal();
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
    dedup: "Reuse verified content across paired devices. Duplicate paths share one Drive object and require the catalog for restore.",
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
        ...prefs(),
        ...readSettings(),
        speed: +$("speedInput").value,
        budget: +$("daily").value,
      };
      for (const k of Object.keys(toggles)) values[k] = $("opt" + k).checked;
      if (values.notify && !p.notify && window.Notification?.permission === "default")
        await Notification.requestPermission();
      await api("settings", { prefs: values });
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
      online.map((d) => "<option>" + esc(d.device) + "</option>").join("") +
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
        if (when === "once" && q.limit && res.bytes > Number(q.limit) - Number(q.usage)) {
          plan = null;
          throw Error(
            "Your latest reported Google storage is too low. Choose a smaller source or refresh the account.",
          );
        }
        $("submit").textContent = when === "once" ? "Queue upload" : "Save schedule";
        return true;
      }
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
    searchTimer = setTimeout(() => {
      if ($("filterSource")) browse(folder, 0, $("filterSource").value);
    }, 300);
  };
  for (const id of ["when", "time", "destination"]) $(id).oninput = reset;
  $("device").onchange();
};
$("rows").onclick = async (e) => {
  const btn = e.target.closest("[data-op]");
  if (!btn) return;
  const { device, id } = btn.closest("[data-id]").dataset,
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
  if (op === "details") {
    const j = devices.find((d) => d.device === device).jobs.find((j) => j.id === +id);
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
    $("priority").onclick = () =>
      act("priority")
        .then(() => $("dialog").close())
        .catch(report);
    if (canRemove)
      $("discard").onclick = async () => {
        try {
          await act("cancel");
          $("dialog").close();
          await refresh();
        } catch (e) {
          $("problem").textContent = e.message;
        }
      };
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
    try {
      await act(op);
      await refresh();
    } catch (err) {
      report(err);
    }
  }
};
