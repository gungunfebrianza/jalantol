"use strict";
const selected = new Set(),
  notices = [],
  cache = new Map();
let initialSource = null, projectQueue = null;
function prefill() {
  const args = new URLSearchParams(location.hash.slice(1));
  if (!args.has("source")) return;
  history.replaceState(null, "", location.pathname);
  const source = args.get("source");
  if (/^Baper-[a-f0-9]{24}-[a-f0-9]{16}$/i.test(source)) {
    projectQueue = source;
    go("Transfers");
    refresh().catch(report);
    return;
  }
  initialSource = source;
  $("new").click();
}
let view = localStorage.jtView || "list",
  logFilter = "",
  onlyFav = false;
const remembered = (k) => JSON.parse(localStorage.getItem("jt" + k) || "[]");
const remember = (k, items) => localStorage.setItem("jt" + k, JSON.stringify(items.slice(0, 100)));
const idFor = (j) => j.device + ":" + j.id;
const onlineDevices = () => devices.filter((d) => !d.offline);
const allJobs = (key) => devices.flatMap((d) => (d[key] || []).map((j) => ({ ...j, device: d.device })));
const picker = (j) =>
  '<input type="checkbox" aria-label="Select ' +
  esc(j.path) +
  '" data-pick="' +
  esc(idFor(j)) +
  '" ' +
  (selected.has(idFor(j)) ? "checked" : "") +
  ">";
const button = (op, label, attr = "") =>
  '<button type="button" class="tiny outline" data-do="' + op + '" ' + attr + ">" + esc(label) + "</button>";
const entry = (title, detail, tools = "", style = "") =>
  '<section class="entry ' +
  style +
  '"><strong>' +
  esc(title) +
  "</strong><small>" +
  esc(detail) +
  "</small>" +
  tools +
  "</section>";
const options = (items, val) =>
  items.map((x) => "<option " + (x === val ? "selected" : "") + ">" + esc(x) + "</option>").join("");
const actionButtons = (names) =>
  '<div class="tools">' +
  Object.entries(names)
    .map(([k, v]) => button(k, v))
    .join("") +
  "</div>";
const duration = (s) =>
  s >= 3600 ? Math.ceil(s / 3600) + " h" : s >= 60 ? Math.ceil(s / 60) + " min" : Math.ceil(s) + " sec";
const run = (fn) => async (e) => {
  try {
    await fn(e);
  } catch (err) {
    if ($("dialog").open) $("problem").textContent = err.message;
    else report(err);
  }
};
function appearance() {
  document.documentElement.dataset.theme = localStorage.jtTheme || "system";
  document.body.classList.toggle("compact", localStorage.jtCompact === "1");
  document.body.classList.toggle("collapsed", localStorage.jtRail === "1");
}
appearance();
$("collapse").onclick = () => {
  if (innerWidth < 1100) document.body.classList.toggle("mobileMenu");
  else {
    localStorage.jtRail = localStorage.jtRail === "1" ? "0" : "1";
    appearance();
  }
};
$("options").onclick = settings;
$("quick").onclick = palette;
$("bell").onclick = () => {
  logFilter = "";
  go("Activity log");
};
async function events() {
  if (nativeDrive) {
    while (owner) {
      await new Promise(resolve => setTimeout(resolve, 4000));
      try { await refresh(); }
      catch (err) { report(err); }
    }
    return;
  }
  let backoff = 1000;
  while (owner) {
    try {
      const r = await fetch("/api", {
        method: "POST",
        headers: { Authorization: "Bearer " + owner, "Content-Type": "application/json" },
        body: '{"op":"events"}',
      });
      if (r.status === 401) return location.reload();
      if (!r.ok) throw Error("Connection lost");
      const reader = r.body.getReader();
      backoff = 1000;
      for (;;) {
        const { value, done } = await reader.read();
        if (done) throw Error("Agent disconnected");
        if (new TextDecoder().decode(value).includes("data:")) await refresh();
      }
    } catch (e) {
      report(Error("Dashboard disconnected · Reconnecting…"));
      $("road").classList.add("offline");
      await new Promise((r) => setTimeout(r, backoff));
      backoff = Math.min(backoff * 2, 30000);
      try {
        await refresh();
      } catch {}
    }
  }
}
const protectionFields = [
  ["idle_minutes","Lock dashboard after inactivity (minutes)",1440,1],
  ["scrub_files","Full download checks per day (0 turns off scheduled checks)",1000,0],
  ["temp_mb","Temporary upload and scan budget (MiB)",65536,128],
  ["metadata_mb","Metadata cache budget (MiB)",4096,8],
  ["catalog_mb","Catalog growth limit (MiB)",1048576,128],
  ["log_mb","Log budget (MiB)",1024,1],
  ["stale_hours","Remove abandoned working files after (hours)",720,1],
  ["keep_daily","Daily snapshot buckets",3650,1],
  ["keep_weekly","Weekly snapshot buckets",3650,1],
  ["keep_monthly","Monthly snapshot buckets",3650,1],
  ["keep_versions","Minimum versions per path",3650,1],
];
function settingsFields(p) {
  const number = (id, label, max, min = 1) =>
    "<label>" +
    label +
    '<input required type="number" id="' +
    id +
    '" min="' +
    min +
    '" max="' +
    max +
    '" value="' +
    p[id] +
    '"></label>';
  return (
    '<label>Bandwidth profile<select id="profile">' +
    options(["Custom", "Home · 40 MB/s", "Overnight · 100 MB/s", "Travel · 2 MB/s"], "Custom") +
    "</select></label>" +
    number("workers", "Concurrent uploads per device", 8) +
    number("readers", "Concurrent disk readers per stage", 8) +
    number("hashers", "Scan workers", 8) +
    number("settle", "Skip files written in the last N seconds", 86400, 0) +
    number("gpu", "Pause at GPU usage (%) · 0 disables", 100, 0) +
    number("archive_days", "Review files unchanged for this many days", 3650) +
    number("keep_models", "Keep newest checkpoints per folder", 1000) +
    '<details class="protection"><summary>Protection, storage and session limits</summary><small>Daily checks download full objects. History and Drive cleanup always require a preview and local approval.</small>'+
    protectionFields.map(args=>number(...args)).join("")+"</details>"+
    '<label>Exclude path fragments, comma separated<input id="excludes" value="' +
    esc(p.excludes.join(", ")) +
    '" placeholder="build/, scratch/, .bak"></label>' +
    '<label>Appearance on this browser<select id="theme">' +
    options(["system", "light", "dark"], localStorage.jtTheme || "system") +
    '</select></label><div class="settings">' +
    ["Compact", "Sound"]
      .map(
        (x) =>
          '<label><input type="checkbox" id="' +
          x +
          '" ' +
          (localStorage["jt" + x] === "1" ? "checked" : "") +
          ">" +
          x +
          (x === "Sound" ? " on completion" : " layout") +
          "</label>",
      )
      .join("") +
    "</div>"
  );
}
document.addEventListener("change", (e) => {
  if (e.target.id === "profile" && e.target.selectedIndex) {
    $("speedInput").value = [0, 40, 100, 2][e.target.selectedIndex];
    $("optquiet").checked = false;
  }
  if (e.target.dataset.pick) {
    const k = e.target.dataset.pick;
    e.target.checked ? selected.add(k) : selected.delete(k);
    $("bulk").textContent = "Selected (" + selected.size + ")";
  }
});
function readSettings() {
  localStorage.jtTheme = $("theme").value;
  for (const key of ["Compact", "Sound"]) localStorage["jt" + key] = $(key).checked ? "1" : "0";
  appearance();
  return {
    ...Object.fromEntries(["workers", "readers", "hashers", "gpu", "settle", "archive_days", "keep_models", ...protectionFields.map(([k])=>k)].map((k) => [k, +$(k).value])),
    excludes: $("excludes")
      .value.split(",")
      .map((x) => x.trim())
      .filter(Boolean),
  };
}
function completionSound() {
  if (localStorage.jtSound !== "1" || !window.AudioContext) return;
  const ctx = new AudioContext(),
    tone = ctx.createOscillator(),
    gain = ctx.createGain();
  gain.gain.value = 0.04;
  tone.connect(gain).connect(ctx.destination);
  tone.frequency.value = 660;
  tone.start();
  tone.stop(ctx.currentTime + 0.22);
  tone.onended = () => ctx.close();
}
function planDetails(r) {
  const p = prefs(),
    secs = r.bytes / 1e6 / (p.quiet ? Math.min(2, p.speed) : p.speed);
  return (
    (r.reused ? "<small>" + r.reused + " verified references · " + bytes(r.avoided) + " of upload traffic and Drive space avoided</small>" : "") +
    "<small>At least " +
    duration(secs) +
    " at the configured limit · " +
    (r.examples || []).length +
    " files shown</small><pre>" +
    esc((r.examples || []).map((f) => f.path + "  ·  " + bytes(f.size)).join("\n")) +
    "</pre>" +
    r.reasons.map((x) => "<small>" + esc(x) + "</small>").join("")
  );
}
function road() {
  document.title = tab + " · Jalantol Drive";
  const jobs = allJobs("jobs"),
    waiting = prefs().paused || prefs().drain || onlineDevices().some((d) => d.power),
    failed =
      jobs.some((j) => j.state === "review") || onlineDevices().some((d) => d.info.invalid || d.info.health);
  const offline = devices.some((d) => d.offline);
  const hour = new Date().getHours();
  const [state, label] = offline
    ? ["offline", "Device offline"]
    : failed
      ? ["caution", "Needs review"]
      : waiting
        ? [
            "parked",
            prefs().drain
              ? "Finishing active files"
              : prefs().pause_until
                ? "Paused until " + date(prefs().pause_until)
                : "Paused",
          ]
        : jobs.some((j) => j.state === "uploading")
          ? ["moving", "Uploading"]
          : jobs.length
            ? ["parked", "Waiting for upload"]
            : allJobs("history").length
              ? ["arrived", "Queue complete"]
              : ["parked", "Ready for backup"];
  $("road").className = "hero " + state + (hour < 6 || hour >= 18 ? " night" : "");
  $("roadState").textContent = label;
  const warnings = devices.filter(
    (d) =>
      d.offline ||
      d.info.invalid ||
      d.info.health ||
      (d.info.latest && Date.now() / 1000 - d.info.latest > 604800),
  ).length;
  $("bell").textContent = "Alerts" + (warnings ? " · " + warnings : "");
  $("budgetNote").textContent +=
    " " +
    bytes(overview.accounting.ack) +
    " acknowledged · " +
    bytes(overview.accounting.pending) +
    " unconfirmed.";
}
function workspace(list) {
  road();
  const history = ["Files", "History"].includes(tab),
    queue = tab === "Transfers",
    rows = $("rows"),
    toolbar = $("toolbar");
  $("road").hidden = !["Transfers", "Overview", "Storage", "Schedules"].includes(tab);
  rows.classList.toggle("tiles", history && view === "grid");
  toolbar.innerHTML = "";
  if (queue && projectQueue) {
    $("pause").hidden = true;
    $("road").hidden = true;
    $("subtitle").textContent = projectQueue;
    $("section").textContent = "Baper project queue";
    toolbar.innerHTML = '<button id="allProjects">All uploads</button><button id="watchProject">Watch folder</button>';
    $("allProjects").onclick = () => {
      projectQueue = null;
      refresh().catch(report);
    };
    $("watchProject").onclick = () => {
      initialSource = projectQueue;
      $("new").click();
    };
    return;
  }
  if (history || queue) {
    toolbar.innerHTML =
      button("bulk", "Selected (" + selected.size + ")", 'id="bulk"') +
      button("select", "Select page") +
      (queue
        ? button("retryAll", "Retry failed") + button("timer", "Pause options")
        : button("layout", view === "list" ? "Grid" : "List") +
          button("fav", onlyFav ? "All files" : "Favorites") +
          button("csv", "Export CSV"));
    if (history) {
      if (tab === "Files") toolbar.insertAdjacentHTML("afterbegin", button("source", "Browse source"));
      $("searchbar").hidden = false;
      $("subtitle").textContent = "Search previous versions, inspect checksums and restore a copy.";
      if (onlyFav)
        rows.innerHTML =
          list
            .filter((j) => remembered("Fav").includes(idFor(j)))
            .map(row)
            .join("") || '<p class="empty">No favorites on this page.</p>';
      if (view === "grid") thumbnails();
    } else {
      const n = onlineDevices().reduce((n, d) => n + d.info.remaining, 0),
        rate = (series.slice(-8).reduce((a, b) => a + b, 0) * 1e6) / Math.max(1, series.slice(-8).length);
      if (n)
        toolbar.insertAdjacentHTML(
          "afterbegin",
          "<small>" +
            bytes(n) +
            " remaining" +
            (rate && !prefs().paused
              ? " · About " + duration(n / rate) + " · Finish near " + date(Date.now() / 1000 + n / rate)
              : "") +
            "</small>",
        );
    }
    return;
  }
  if (tab === "Schedules") return;
  $("subtitle").textContent = {
    Overview: "Backup health across your devices.",
    Devices: "Approved sources and restore destinations.",
    Backups: "Folder snapshots by date. Compare files before restoring.",
    Recovery: "Verify Drive copies and export an encrypted recovery catalog.",
    Analytics: "Storage growth and transfer accounting.",
    Storage: "Explore managed files and review space savings.",
    "Activity log": "Recent operations, alerts and verification results.",
  }[tab];
  $("section").textContent = tab;
  const q = overview.drive.storageQuota || {},
    acc = overview.accounting;
  let parts = [];
  if (tab==="Recovery" || tab==="Overview") {
    const online=onlineDevices(), issues=online.reduce((n,d)=>n+d.info.invalid,0);
    const health=online.map(d=>{
      const r=d.info.scrub, limits=d.info.limits;
      return '<div><strong>'+esc(d.device)+'</strong><small>'+esc(r ?
        date(r.at)+" / "+r.checked+" checked / "+r.bad+" failed / "+bytes(r.bytes)+" verified" :
        "No full scrub recorded")+'</small><small>'+esc(limits?limits[0]+" workers / up to "+(limits[1]*8)+" MiB buffers / "+limits[2]+" MB/s":"")+'</small></div>';
    }).join("");
    parts.push('<section class="entry st health"><div class="st-row"><h3>Backup health</h3><strong>'+
      online.reduce((n,d)=>n+(d.info.verified||0),0)+' verified / '+issues+' flagged versions</strong></div><div class="st-stats">'+health+'</div><small>'+
      (devices.length-online.length)+" offline / "+(prefs().scrub_files?prefs().scrub_files+" objects per daily check":"Scheduled scrubbing off")+
      ' / '+(prefs().heal?"Automatic repair on":"Manual repair")+'</small></section>');
  }
  if(tab==="Devices")parts.push(entry("Peer authentication",overview.tls?"Mutual TLS / certificate SHA-256 "+overview.tls:"Pairing keys / mutual TLS not configured"));
  if (["Overview", "Devices", "Recovery"].includes(tab)) {
    devices.forEach((d, i) => {
      const z = d.info || {},
        attr = 'data-index="' + i + '"';
      let controls = button("reconnect", "Reconnect", attr) + button("audit", "Check Drive copies", attr);
      if (tab === "Recovery") controls += button("scrub","Verify contents",attr)+button("kit","Export recovery kit",attr)+(i===0?button("repair","Repair damaged versions",attr):"");
      if (tab === "Devices" && i) controls += button("permissions","Permissions",attr)+button("revoke", "Revoke access", attr);
      parts.push(
        entry(
          d.device + (z.platform ? " · " + z.platform : ""),
          d.offline ||
            [
              tab==="Devices" && i ? overview.grants?.[d.device] : "",
              z.readonly ? "Status only" : "",
              d.power,
              d.encrypted ? "Encrypted" : "Standard",
              z.health || "Connected",
              z.congested ? "Reduced concurrency" : "",
              bytes(z.available || 0) + " restore space",
              z.latest ? "Last backup " + date(z.latest) : "No verified copies",
              z.checked ? "Checked " + date(z.checked) : "",
              z.audit,
              z.invalid ? z.invalid + " missing or changed copies" : "",
            ]
              .filter(Boolean)
              .join(" · "),
          '<div class="tools">' + controls + "</div>",
          d.offline || z.invalid || z.health ? "warn" : "",
        ),
      );
      if (z.latest && Date.now() / 1000 - z.latest > 604800)
        parts.push(entry("Backup older than a week", d.device + " · Review scheduled folders."));
    });
    if (tab === "Recovery")
      parts.push(
        entry(
          "Recover after device loss",
          "Store the .jtkit file off this machine. Keep JALANTOL_RECOVERY_KEY and the backup key separately. Use drive unpack to recover file IDs and checksums.",
          '<div class="tools">' + button("backups", "Browse snapshots") + "</div>",
        ),
      );
    if (tab === "Overview")
      parts.push(
        entry(
          "Queue",
          bytes(onlineDevices().reduce((v, d) => v + d.info.remaining, 0)) + " remaining",
          actionButtons({ transfers: "View transfers", backups: "Snapshots" }),
        ),
      );
    if (tab === "Devices")
      toolbar.innerHTML =
        button("speedTest", "Dashboard speed test") + button("diagnostics", "Redacted diagnostics");
  }
  if (tab === "Storage" || tab === "Analytics") {
    if (tab === "Storage") {
      parts.push(storagePanel());
      parts.push(entry("Reviewed cleanup","Local coordinator only. Prune history first. Unreferenced managed objects become eligible for Drive Trash after 24 hours.",
        '<div class="tools">'+button("retention","Review history")+button("cleanup","Review Drive Trash")+'</div>'));
    }
    const left = Math.max(0, +q.limit - q.usage);
    parts.push(
      entry(
        "Google account",
        q.limit
          ? bytes(left) +
              " free" +
              (overview.growth > 0
                ? " · " + Math.ceil(left / overview.growth) + " days at recent growth"
                : "")
          : "No reported storage limit",
        "",
        left < q.limit * 0.1 ? "warn" : "",
      ),
    );
    const samples = acc.samples.slice().reverse(),
      max = Math.max(1, ...samples.map((x) => x[1]));
    const estimate = days => bytes(Math.max(0, Number(q.usage) + overview.growth * days));
    parts.push(entry("Projected account usage", samples.length < 2 || q.usage == null
      ? "Collecting daily quota readings. Check again after a second day."
      : "30 days · " + estimate(30) + "   /   90 days · " + estimate(90)
        + "   /   Based on the recent daily change across your Google account."));
    parts.push(
      entry(
        "Storage history",
        samples.length + " daily samples",
        '<div class="chart">' +
          samples
            .map(
              ([t, n]) =>
                '<i title="' +
                esc(t + " · " + bytes(n)) +
                '" style="height:' +
                Math.max(1, (n * 100) / max) +
                '%"></i>',
            )
            .join("") +
          "</div>",
      ),
    );
    parts.push(
      entry(
        "Today’s upload traffic",
        bytes(overview.spent) +
          " reserved · " +
          bytes(acc.ack) +
          " acknowledged · " +
          bytes(acc.retry) +
          " retry reservations · " +
          bytes(acc.pending) +
          " unconfirmed",
      ),
    );
    if (tab === "Analytics") for (const d of onlineDevices())
      parts.push(
        entry(
          d.device + " · retention preview",
          bytes(d.older) + " older than three versions. No files will be deleted.",
          d.folders
            .map(
              (f) =>
                "<small>" +
                esc(f.dest) +
                " · " +
                bytes(f.bytes) +
                " · " +
                f.files +
                ' versions</small><div class="track"><div style="width:' +
                (f.bytes * 100) / Math.max(1, d.folders[0].bytes) +
                '%"></div></div>',
            )
            .join(""),
        ),
      );
  }
  if (tab === "Backups") {
    devices.forEach((d, i) => {
      for (const s of d.info?.snapshots || []) {
        const attr = 'data-index="' + i + '" data-snap="' + s.id + '"';
        parts.push(
          entry(
            "#" + s.id + " · " + d.device + " / " + (s.source || "Entire source"),
            date(s.at) + " · " + s.files + " files · " + s.excluded + " excluded or pending · " + s.dest,
            '<div class="tools">' +
              button("snapshot", "Restore folder", attr) +
              button("diff", "Compare", attr) +
              "</div>",
          ),
        );
      }
    });
  }
  if (tab === "Activity log") {
    toolbar.innerHTML =
      '<input type="search" id="logSearch" placeholder="Find time, operation or error" value="' +
      esc(logFilter) +
      '">' +
      button("clear", "Clear view") +
      button("logs", "Export CSV");
    parts = logs().map((e) => entry(e.op || "Notification", date(e.at) + " · " + e.detail));
  }
  $("number").textContent = parts.length;
  rows.innerHTML = parts.join("") || '<p class="empty">Nothing here yet.</p>';
}
function logs() {
  const items = [
    ...notices,
    ...devices.flatMap((d) =>
      d.offline
        ? [{ at: Date.now() / 1000, op: d.device, detail: d.offline }]
        : [
            ...d.info.events.map((x) => ({ ...x, op: d.device + " · " + x.op })),
            ...(d.info.invalid || d.info.health
              ? [
                  {
                    op: d.device,
                    at: Date.now() / 1000,
                    detail: d.info.health || d.info.invalid + " Drive copies need review",
                  },
                ]
              : []),
          ],
    ),
  ];
  return items
    .filter(
      (e) =>
        e.at > Number(sessionStorage.jtClear || 0) &&
        [date(e.at), e.op, e.detail].join(" ").toLowerCase().includes(logFilter.toLowerCase()),
    )
    .sort((a, b) => b.at - a.at);
}
document.addEventListener("input", (e) => {
  if (e.target.id === "logSearch") {
    logFilter = e.target.value;
    const items = logs();
    $("number").textContent = items.length;
    $("rows").innerHTML = items
      .map((e) => entry(e.op || "Notification", date(e.at) + " · " + e.detail))
      .join("");
  }
});

async function thumbnails() {
  for (const el of document.querySelectorAll(".tiles [data-id]")) {
    if (!el.isConnected) return;
    const j = allJobs("history").find((j) => idFor(j) === el.dataset.device + ":" + el.dataset.id);
    if (!j || j.size > 524288 || !/\.(jpg|jpeg|webp|png)$/i.test(j.path)) continue;
    try {
      if (!cache.has(j.remote)) {
        if (cache.size >= 20) cache.delete(cache.keys().next().value);
        cache.set(j.remote, (await api("thumb", j)).src);
      }
      const img = new Image();
      img.alt = "";
      img.src = cache.get(j.remote);
      el.querySelector(".badge").replaceWith(img);
    } catch {}
  }
}
function download(name, data) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([data], { type: "text/plain" }));
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 2000);
}
function csv(items) {
  const format = (x) =>
    '"' +
    String(x ?? "")
      .replace(/^[=+@\-\t\r]/, "'$&")
      .replaceAll('"', '""') +
    '"';
  if (!items.length) return notify("No rows to export");
  const keys = Object.keys(items[0]);
  download(
    "jalantol.csv",
    [keys, ...items.map((i) => keys.map((k) => i[k]))].map((r) => r.map(format).join(",")).join("\r\n"),
  );
}
async function copy(text) {
  if (navigator.clipboard) await navigator.clipboard.writeText(text);
  else {
    const a = document.createElement("textarea");
    a.value = text;
    $("form").append(a);
    a.select();
    const copied = document.execCommand("copy");
    a.remove();
    if (!copied) throw Error("Select the value and copy it manually");
  }
  $("problem").textContent = "Copied";
}
function restoreDialog(device, id, folder) {
  modal(
    folder ? "Restore folder" : "Restore to a device",
    '<p>Download verified copies into a new restore directory. An encrypted backup requires the same backup key on the destination.</p><label>Destination<select id="target">' +
      options(
        onlineDevices()
          .filter((d) => !d.info.readonly)
          .map((d) => d.device),
        device,
      ) +
      "</select></label>",
    "Restore",
    async () => {
      const r = await api("restore_group", { device, id, target: $("target").value, folder });
      notify("Started " + r.run + " · See Activity log");
    },
  );
}
function inspect(device, id) {
  const j = allJobs("history").find((x) => x.device === device && x.id === id);
  if (!j) return notify("This version has moved to another page");
  const fav = remembered("Fav"),
    key = idFor(j);
  remember("Recent", [key, ...remembered("Recent").filter((x) => x !== key)]);
  modal(
    "File details",
    '<div class="info"><strong>' +
      esc(j.path) +
      "</strong><small>" +
      esc("#" + j.id + " · " + device + " / " + j.dest) +
      " · " +
      bytes(j.size) +
      "</small><small>" +
      date(j.finished) +
      "</small><small>SHA-256</small><pre>" +
      esc(j.hash) +
      "</pre><small>Drive ID</small><pre>" +
      esc(j.remote) +
      "</pre></div>" +
      actionButtons({
        star: fav.includes(key) ? "Unfavorite" : "Favorite",
        link: "Copy private Drive URL",
        unix: "Copy POSIX path",
        win: "Copy Windows path",
        checksum: "Copy SHA-256",
        open: "Open source folder",
        another: "Restore to device",
        version: "Upload new version",
      }),
    "Done",
    () => {},
  );
  $("form").onclick = run(async (e) => {
    const op = e.target.dataset.do;
    if (op === "star") {
      remember("Fav", fav.includes(key) ? fav.filter((x) => x !== key) : [key, ...fav]);
      $("dialog").close();
      render();
      return;
    }
    if (op === "another") return restoreDialog(device, id, false);
    if (op === "version")
      return modal(
        "Upload a new version",
        "<p>Upload the current source even if its contents are identical. The existing version stays available.</p>",
        "Queue version",
        async () => {
          await api("new_version", { device, id });
          go("Transfers");
        },
      );
    if (op === "open") {
      await api("open", { device, id });
      $("problem").textContent = "Opened on " + device;
      return;
    }
    const values = {
      link: "https://drive.google.com/open?id=" + j.remote,
      unix: j.path,
      win: j.path.replaceAll("/", "\\"),
      checksum: j.hash,
    };
    if (values[op]) await copy(values[op]);
  });
}
$("rows").oncontextmenu = (e) => {
  const row = e.target.closest("[data-id]");
  if (!row) return;
  e.preventDefault();
  row.querySelector("[data-op=inspect],[data-op=details]")?.click();
};
function palette() {
  modal(
    "Search Jalantol",
    '<input id="query" type="search" autocomplete="off" placeholder="Find pages, devices and files"><div id="results"></div>',
    "Search all history",
    async () => {
      $("search").value = $("query").value;
      offset = 0;
      onlyFav = false;
      go("History");
    },
  );
  const pages = [...document.querySelectorAll("[data-tab]")].map((b) => [b.textContent, () => b.click()]);
  const recent = remembered("Recent");
  const matches = [
    ...pages,
    ...devices.map((d) => [d.device, () => go("Devices")]),
    ...allJobs("history")
      .sort((a, b) => recent.includes(idFor(b)) - recent.includes(idFor(a)))
      .map((j) => [(recent.includes(idFor(j)) ? "Recent · " : "") + j.path, () => inspect(j.device, j.id)]),
    ...allJobs("jobs").map((j) => [j.path, () => go("Transfers")]),
  ];
  $("query").oninput = () => {
    $("results").replaceChildren(
      ...matches
        .filter(([s]) => s.toLowerCase().includes($("query").value.toLowerCase()))
        .slice(0, 40)
        .map(([label, fn]) => {
          const b = document.createElement("button");
          b.type = "button";
          b.textContent = label;
          b.onclick = () => {
            $("dialog").close();
            fn();
          };
          return b;
        }),
    );
  };
  $("query").oninput();
  $("query").focus();
}
document.addEventListener("keydown", (e) => {
  if (!overview || $("dialog").open) return;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
    e.preventDefault();
    palette();
  }
  if (e.target.matches("input,textarea,select")) return;
  if (e.key === "n") $("new").click();
  if (e.key === ",") settings();
  if (e.key === "/") {
    e.preventDefault();
    palette();
  }
});
function bulk() {
  const queue = tab === "Transfers",
    items = allJobs(queue ? "jobs" : "history").filter((j) => selected.has(idFor(j)));
  if (!items.length) return notify("Select files on the current page first");
  modal(
    "Manage " + items.length + " files",
    '<label>Action<select id="bulkOp">' +
      options(queue ? ["pause", "resume", "priority"] : ["verify", "restore"]) +
      "</select></label>",
    "Apply",
    async () => {
      for (const { device, id } of items) await api($("bulkOp").value, { device, id });
      selected.clear();
    },
  );
}
async function policy(patch) {
  await api("settings", { prefs: { ...prefs(), ...patch } });
  await refresh();
}
$("main").addEventListener(
  "click",
  run(async (e) => {
    const el = e.target.closest("[data-do]");
    if (!el) return;
    const op = el.dataset.do,
      d = devices[+el.dataset.index],
      device = d?.device,
      id = +el.dataset.snap;
    if (op === "source") $("new").click();
    if (op === "layout") {
      view = view === "list" ? "grid" : "list";
      localStorage.jtView = view;
      render();
    }
    if (op === "fav") {
      onlyFav = !onlyFav;
      render();
    }
    if (op === "select") {
      const marks = [...document.querySelectorAll("[data-pick]")];
      const all = marks.every((x) => x.checked);
      for (const x of marks) if (x.checked === all) x.click();
    }
    if (op === "bulk") bulk();
    if (op === "backups") go("Backups");
    if (op === "transfers") go("Transfers");
    if (op === "csv")
      csv(
        allJobs("history").map(({ device, path, size, dest, hash, remote, finished }) => ({
          device,
          path,
          size,
          dest,
          hash,
          remote,
          finished: date(finished),
        })),
      );
    if (op === "logs") csv(logs().map((x) => ({ time: date(x.at), operation: x.op, detail: x.detail })));
    if (op === "clear") {
      sessionStorage.jtClear = Date.now() / 1000;
      render();
    }
    if (op === "diagnostics")
      download(
        "jalantol-diagnostics.json",
        JSON.stringify(
          devices.map((d) => ({
            platform: d.info?.platform,
            offline: !!d.offline,
            encrypted: d.encrypted,
            issues: d.info?.invalid,
            queued: d.count,
            authError: !!d.info?.health,
            congested: d.info?.congested,
          })),
          null,
          2,
        ),
      );
    if (op === "speedTest") {
      const start = performance.now();
      await api("speed_test");
      notify((1048.576 / (performance.now() - start)).toFixed(1) + " MB/s · dashboard link only");
    }
    if (op === "timer")
      modal(
        "Pause options",
        '<select id="minutes">' +
          options(["15 minutes", "30 minutes", "60 minutes", "After active files", "Resume"]) +
          "</select>",
        "Apply",
        async () => {
          const n = parseInt($("minutes").value);
          await policy({
            paused: !!n,
            pause_until: n ? Math.floor(Date.now() / 1000) + n * 60 : 0,
            drain: $("minutes").value === "After active files",
          });
        },
      );
    if (op === "retryAll")
      modal(
        "Retry failed jobs",
        "<p>Retry all jobs marked for review on online devices.</p>",
        "Retry",
        async () => {
          for (const d of onlineDevices()) await api("retry_all", { device: d.device });
        },
      );
    if (op === "snapshot") restoreDialog(device, id, true);
    if (op === "diff") {
      const others = d.info.snapshots.filter((s) => s.id !== id);
      if (!others.length) return notify("Create another snapshot to compare.");
      modal(
        "Compare snapshots",
        '<label>Compare selected snapshot with<select id="compare">' +
          others
            .map((x) => '<option value="' + x.id + '">' + esc(x.dest + " · " + date(x.at)) + "</option>")
            .join("") +
          '</select></label><div class="info" id="delta"></div>',
        "Compare",
        async () => {
          const delta = await api("diff", { device, id, other: +$("compare").value });
          $("delta").innerHTML =
            delta
              .slice(0, 500)
              .map((x) => "<small>" + esc(x.change + " · " + x.path) + "</small>")
              .join("") || "No changes";
          if (delta.length > 500) $("delta").append("First 500 changes shown");
          return true;
        },
      );
    }
    if(op==="permissions"){
      const grants=(overview.grants?.[device]||"status").split(",");
      modal("Permissions for "+device, '<p>Uncheck everything for status only. Upload previews need browse access. These grants cannot raise a satellite permission ceiling.</p>'+
        ["browse","upload","restore","admin"].map(g=>'<label><input type="checkbox" name="grant" value="'+g+'" '+(grants.includes(g)?"checked":"")+"> "+g+"</label>").join(""),
        "Authenticate and save", async()=>{
          const allow=[...document.querySelectorAll('[name=grant]:checked')].map(x=>x.value).join(",")||"status";
          await api("permissions",{device,allow});
        });
      return;
    }
    if(op==="retention"||op==="cleanup")return cleanupDialog(op);
    if (["audit", "reconnect", "kit", "revoke","scrub","repair"].includes(op)) {
      const hints = {
        scrub:"Download and verify the next "+Math.max(1,prefs().scrub_files)+" objects. This can use significant bandwidth.",
        repair:"Check up to 32 flagged versions. Reuse verified copies or queue replacements from matching local files. Refresh recovery kits after repair.",
        audit:
          "Check size, location and checksum metadata for every version. Large catalogs can use many API requests.",
        reconnect:
          "Reload credentials from this device and verify the same Google account. If authorization expired, run drive login first.",
        kit: "Write an encrypted catalog to the restore folder on this device. Keep your keys separately.",
        revoke: "Block this satellite on the coordinator. Re-pairing requires a new device identity.",
      };
      modal(el.textContent, "<p>" + esc(device) + " · " + hints[op] + "</p>", "Confirm", async () => {
        const result = await api(op, { device });
        if(op==="repair")return notify(result.linked+" recovered / "+result.queued+" replacements queued");
        notify(result.file || "Request accepted · Check Activity log");
      });
    }
  }),
);
document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener(
  "drop",
  run(async (e) => {
    e.preventDefault();
    if (!overview || $("dialog").open) return;
    const item = e.dataTransfer.items[0]?.webkitGetAsEntry?.();
    if (!item) return notify("Drop a file or folder inside the approved source.");
    const d = onlineDevices().find((x) => !x.info.readonly);
    if (!d) return;
    const result = await api("browse", { device: d.device, source: "", filter: item.name });
    if (![...result.dirs, ...result.files].includes(item.name))
      return notify("Choose a folder inside the approved source.");
    $("new").click();
    $("source").replaceChildren(new Option(item.name, item.name));
    $("source").onchange();
    $("problem").textContent = "Matched by folder name on " + d.device + ". Confirm the path in Preview.";
  }),
);
