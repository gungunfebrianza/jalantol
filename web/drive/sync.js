"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
const tr = window.jtSay || (text => text);
let busy = false, watching = null, hasResult = false;
// The options and kind of the result on screen: its conflict buttons act on
// exactly what was previewed or run, not on whatever the form says now.
let resultOptions = null, resultDry = false;
// The message as set, or as lang.js translated it: either one is still ours.
const still = (now, text) => now === text || now === tr(text);
async function task(text, run) {
  if (busy) return;
  busy = true;
  // Stop stays usable while a sync runs.
  document.querySelectorAll("button:not(#stop),input,select").forEach(b => b.disabled = true);
  el("message").textContent = text;
  try { await run(); if (still(el("message").textContent, text)) el("message").textContent = ""; }
  catch (e) { el("message").textContent = String(e); }
  finally {
    busy = false;
    document.querySelectorAll("button,input,select").forEach(b => b.disabled = false);
    ready();
  }
}
const mode = () => document.querySelector("input[name=mode]:checked").value;
function normalizeHost(raw) {
  return raw.trim().replace(/^https?:\/\//i, "").replace(/\/+$/, "");
}
function options() {
  const mc = el("maxChange") ? Number(el("maxChange").value) : 30;
  const out = { host: normalizeHost(el("host").value), folder: el("folder").value, mode: mode(),
    delete: mode() === "two-way" && el("delete").checked, replace: mode() !== "two-way" && el("replace").checked,
    max_change: mc > 0 ? mc : null, interval: el("interval") ? el("interval").value : "1h", watch: el("onChange").checked };
  const lim = Number(el("syncLimit")?.value || 0);
  if (el("excludeJunk")?.checked) out.exclude_junk = true;
  if (lim > 0) out.limit_mb_s = lim;
  return out;
}
function updateSyncExplain() {
  const box = el("syncExplain");
  if (!box) return;
  if (!el("locked").hidden) { box.textContent = ""; return; }
  const m = mode();
  const host = normalizeHost(el("host").value) || "the share";
  const folder = el("folder").value ? (el("folder").value.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || el("folder").value) : "your folder";
  if (m === "two-way") {
    box.textContent = el("delete").checked
      ? `Two-way sync between "${folder}" and ${host}. Newer edits copy both ways; deletions move to .jalantol-trash for 30 days; conflicts keep both versions.`
      : `Two-way sync between "${folder}" and ${host}. Edits copy both ways; deleted files stay safe (Sync deletions is off); conflicts keep both versions.`;
  } else if (m === "get") {
    box.textContent = el("replace").checked
      ? `One-way download from ${host} into "${folder}". Missing and changed files are updated here — ${host} is never modified.`
      : `One-way safe download from ${host} into "${folder}". Only missing files are copied — existing files here and on ${host} stay untouched.`;
  } else {
    box.textContent = el("replace").checked
      ? `One-way upload from "${folder}" to ${host}. Missing and changed files are updated on ${host} — files here are never modified.`
      : `One-way safe upload from "${folder}" to ${host}. Only new files are sent — existing files on ${host} are never overwritten.`;
  }
}
function ready() {
  const twoWay = mode() === "two-way";
  el("deleteRow").hidden = !twoWay;
  el("replaceRow").hidden = twoWay;
  if (el("maxChangeRow")) el("maxChangeRow").hidden = !(twoWay || el("replace").checked);
  const missing = !el("host").value.trim() ? "To continue: enter the share's address."
    : !el("folder").value ? "To continue: choose a folder here." : "";
  el("missing").textContent = missing;
  for (const id of ["preview", "run", "hourly"]) el(id).disabled = busy || !!missing;
  if (el("interval")) el("interval").disabled = busy || !!missing;
  el("onChange").disabled = busy || !!missing;
  if (el("testLink")) el("testLink").disabled = busy || !el("host").value.trim();
  if (el("checkTrash")) el("checkTrash").disabled = busy || !el("folder").value;
  el("saveKey").disabled = busy || !el("host").value.trim() || !el("key").value;
  updateSyncExplain();
}
function sanitizeKey(raw) {
  return raw.trim().replace(/^access key:\s*/i, "").trim().replace(/^["']|["']$/g, "").trim();
}
function clearStaleResult() {
  hasResult = false;
  resultOptions = null;
  resultDry = false;
  el("result").hidden = true;
  el("conflicts").replaceChildren();
  if (el("bulkConflicts")) { el("bulkConflicts").replaceChildren(); el("bulkConflicts").hidden = true; }
  if (el("syncChips")) { el("syncChips").replaceChildren(); el("syncChips").hidden = true; }
}
function renderChips(outText, conflictsCount, dry = false) {
  const box = el("syncChips");
  if (!box) return;
  const lines = (outText || "").split(/\r?\n/);
  let gets = 0, sends = 0, dels = 0, updates = 0, deltas = 0;
  for (const l of lines) {
    if (/^\s*(GET|COPY)\s+/.test(l)) gets++;
    else if (/^\s*SEND\s+/.test(l)) sends++;
    else if (/^\s*(ADD|UPDATE)\s+/.test(l)) updates++;
    else if (/^\s*(DELETE|TRASH)\s+/.test(l)) dels++;
    else if (/^\s*DELTA\s+/.test(l)) deltas++;
  }
  const chips = [];
  if (gets) chips.push({ text: dry ? `+${gets} to receive` : `+${gets} received` });
  if (sends) chips.push({ text: dry ? `↑${sends} to send` : `↑${sends} sent` });
  if (updates) chips.push({ text: dry ? `↻${updates} to sync` : `↻${updates} synced` });
  if (deltas) chips.push({ text: `⚡${deltas} delta` });
  if (dels) chips.push({ text: dry ? `−${dels} to trash` : `−${dels} trashed`, warn: true });
  if (conflictsCount) chips.push({ text: `${conflictsCount} ${conflictsCount === 1 ? "conflict" : "conflicts"}`, warn: true });
  box.replaceChildren(...chips.map(c => {
    const s = document.createElement("span");
    s.textContent = c.text;
    if (c.warn) s.className = "warn";
    return s;
  }));
  box.hidden = !chips.length;
}
function renderPreviewBuckets(outText, dry) {
  const box = el("previewBuckets");
  if (!box) return;
  if (!dry || !outText) {
    box.replaceChildren();
    box.hidden = true;
    return;
  }
  const buckets = {
    receive: { title: "Receiving to this computer", items: [] },
    send: { title: "Sending to the share", items: [] },
    delta: { title: "Fast delta updates", items: [] },
    trash: { title: "Moving to .jalantol-trash", items: [] },
    rename: { title: "Renamed to match the other side", items: [] },
    conflict: { title: "Conflicts (both versions kept)", items: [] },
  };
  for (const raw of outText.split(/\r?\n/)) {
    const l = raw.trim();
    if (/^(GET|COPY)\s+/.test(l)) buckets.receive.items.push(l.replace(/^(GET|COPY)\s+/, ""));
    else if (/^SEND\s+/.test(l)) buckets.send.items.push(l.replace(/^SEND\s+/, ""));
    else if (/^DELTA\s+/.test(l)) buckets.delta.items.push(l.replace(/^DELTA\s+/, ""));
    else if (/^(DELETE|TRASH)\s+/.test(l)) buckets.trash.items.push(l.replace(/^(DELETE|TRASH)\s+/, ""));
    else if (/^RENAME\s+/.test(l)) buckets.rename.items.push(l.replace(/^RENAME\s+/, ""));
    else if (/^CONFLICT\s+/.test(l)) buckets.conflict.items.push(l.replace(/^CONFLICT\s+/, ""));
  }
  const nodes = [];
  for (const b of Object.values(buckets)) {
    if (!b.items.length) continue;
    const det = document.createElement("details");
    det.open = b.items.length <= 12;
    const sum = document.createElement("summary");
    sum.textContent = `${b.title} (${b.items.length})`;
    const ul = document.createElement("ul");
    for (const item of b.items.slice(0, 200)) {
      const li = document.createElement("li");
      li.textContent = item;
      ul.append(li);
    }
    if (b.items.length > 200) {
      const more = document.createElement("li");
      more.textContent = `… and ${b.items.length - 200} more`;
      ul.append(more);
    }
    det.append(sum, ul);
    nodes.push(det);
  }
  box.replaceChildren(...nodes);
  box.hidden = !nodes.length;
}
function show(title, result, banner = "", dry = false, showChips = false, opts = options()) {
  hasResult = true;
  resultOptions = opts;
  resultDry = dry;
  el("result").hidden = false;
  el("resultTitle").textContent = title;
  if (el("safetyBanner")) {
    el("safetyBanner").textContent = banner;
    el("safetyBanner").hidden = !banner;
  }
  const combined = [result.out, result.err].filter(t => t && t.trim()).join("\n").trim() || "Nothing to report.";
  el("output").textContent = combined;
  if (showChips) {
    renderChips(result.out, (result.conflicts || []).length, dry);
    renderPreviewBuckets(result.out, dry);
  } else {
    if (el("syncChips")) { el("syncChips").replaceChildren(); el("syncChips").hidden = true; }
    renderPreviewBuckets("", false);
  }
  const bulk = el("bulkConflicts");
  const conflictList = result.conflicts || [];
  if (bulk) {
    bulk.replaceChildren();
    bulk.hidden = conflictList.length < 2;
    if (conflictList.length >= 2) {
      for (const side of ["local", "remote"]) {
        const btn = document.createElement("button");
        btn.textContent = keepLabel(side, true);
        btn.onclick = () => settle(side, conflictList);
        bulk.append(btn);
      }
    }
  }
  const list = el("conflicts");
  list.replaceChildren();
  for (const path of conflictList) {
    const item = document.createElement("li");
    const name = document.createElement("code");
    name.textContent = path;
    item.append(name);
    if (el("folder").value) {
      const cmpBtn = document.createElement("button");
      cmpBtn.textContent = "Compare";
      cmpBtn.onclick = () => openCompare(path);
      item.append(cmpBtn);
      const openBtn = document.createElement("button");
      openBtn.textContent = "Show in folder";
      openBtn.onclick = () => invoke("reveal_path", { path: el("folder").value, rel: path }).catch(e => { el("message").textContent = String(e); });
      item.append(openBtn);
    }
    for (const side of ["local", "remote"]) {
      const button = document.createElement("button");
      button.textContent = keepLabel(side, false);
      button.title = side === "local" ? "Use this computer's version on both sides" : "Use the share's version on both sides";
      button.onclick = () => settle(side, [path]);
      item.append(button);
    }
    list.append(item);
  }
}
// On a preview, choosing a version runs the real sync: the buttons say so.
function keepLabel(side, all) {
  const label = (all ? "Keep all " : "Keep ") + (side === "local" ? "mine" : "theirs");
  return resultDry ? label + " and run the sync now" : label;
}
// Asks first when the result was a preview: settling runs the whole sync,
// with everything the preview listed, not only the chosen files.
async function runsWholeSync() {
  return !resultDry || jtAsk(tr("This runs the whole sync now, not only the conflicts: everything the preview lists is also sent, received or moved to the trash. Continue?"));
}
// The command line of one run has room for this many characters of paths
// (Windows allows about 32,000 in all); longer lists run in turns.
const KEEP_ROOM = 24000;
function keepBatches(paths) {
  const batches = [];
  let batch = [], used = 0;
  for (const p of paths) {
    const cost = p.length + 20;
    if (batch.length && used + cost > KEEP_ROOM) { batches.push(batch); batch = []; used = 0; }
    batch.push(p);
    used += cost;
  }
  if (batch.length) batches.push(batch);
  return batches;
}
async function keepRun(opts, side, paths) {
  let result = null;
  for (const batch of keepBatches(paths)) {
    result = await invoke("run_sync", { options: opts, dry: false, keep: side, ...(batch.length === 1 ? { path: batch[0] } : { paths: batch }) });
    // Conflicts left for later turns end a run with code 7; anything else stops.
    if (!result.ok && result.code !== 7) break;
  }
  return result;
}
async function settle(side, paths) {
  const opts = resultOptions || options();
  if (!paths.length || !await runsWholeSync()) return;
  const whose = side === "local" ? "this computer's" : "the share's";
  return task(paths.length === 1 ? `Keeping ${whose} version…` : `Keeping ${whose} versions for all conflicts…`, async () => {
    watch();
    try { report(await keepRun(opts, side, paths), false, opts); }
    finally { unwatch(); }
  });
}
function report(result, dry, opts = options()) {
  const conflicts = (result.conflicts || []).length;
  const stoppedByLimit = !dry && !result.ok && (result.code === 5 || /more than --max-change/.test(result.err || ""));
  const title = dry ? "What a sync would do"
    : result.ok ? "Synced"
    : stoppedByLimit ? "Stopped by safety limit"
    : conflicts ? (conflicts === 1 ? "1 conflict to choose" : `${conflicts} conflicts to choose`)
    : "The sync did not finish";
  const unread = /, (\d+) could not be read/.exec(result.out || "")?.[1];
  const banner = stoppedByLimit
    ? "Stopped before writing anything: too many files would be overwritten or deleted at once (possible ransomware or folder damage). Click Preview and open a few files first; if the change is expected, raise Safety limit or set it to Off for one run."
    : unread ? `${unread} files or folders could not be read. Both sides keep what they have of them.`
    : "";
  show(title, result, banner, dry, true, opts);
  el("status").textContent = dry ? "Preview" : result.ok ? "In sync" : stoppedByLimit ? "Stopped by safety limit" : conflicts ? "Needs a choice" : "Sync failed";
  if (!dry) {
    if (result.ok) window.jtSound?.play("complete", "Jalantol sync completed.");
    else if (conflicts) window.jtSound?.play("attention", `Jalantol sync found ${conflicts} conflicts to review.`);
    else window.jtSound?.play("alert", "Jalantol sync did not finish.");
  }
}
// While a sync runs, its latest output line, and Stop; after, its result.
let watchBusy = false, syncRateSamples = [];
function parseRateMb(line) {
  const m = (line || "").match(/\(([\d.]+)\s*(B|kB|KB|MB|GB)\/s/i);
  if (!m) return null;
  const v = Number(m[1]);
  const u = m[2].toUpperCase();
  return u === "GB" ? v * 1000 : u === "MB" ? v : u === "KB" ? v / 1000 : v / 1e6;
}
function updateSyncTelemetry(line) {
  const bar = el("syncBar");
  const filesMatch = (line || "").match(/(\d+)\s+of\s+(\d+)\s+files done/i);
  if (bar && filesMatch) {
    const done = Number(filesMatch[1]), tot = Number(filesMatch[2]);
    if (tot > 0) { bar.value = Math.min(1, done / tot); bar.hidden = false; }
  }
  const mbps = parseRateMb(line);
  if (mbps !== null) {
    syncRateSamples.push(mbps);
    if (syncRateSamples.length > 24) syncRateSamples.shift();
    window.jtSparkline?.(el("syncSpark"), syncRateSamples);
  }
}
function watch() {
  if (watching) return;
  syncRateSamples = [];
  if (el("syncBar")) { el("syncBar").value = 0; el("syncBar").hidden = true; }
  if (el("syncSpark")) el("syncSpark").hidden = true;
  el("working").hidden = false;
  watching = setInterval(async () => {
    if (watchBusy || document.hidden) return;
    watchBusy = true;
    try {
      const state = await invoke("sync_status").catch(() => null);
      if (!state || !watching) return;
      if (state.locked) {
        unwatch();
        refresh().catch(() => {});
        return;
      }
      el("progress").textContent = state.progress || "Syncing…";
      updateSyncTelemetry(state.progress);
      if (!state.running) {
        unwatch();
        if (state.last && !busy) report(state.last, !!state.last.dry);
      }
    } finally {
      watchBusy = false;
    }
  }, 1000);
}
function unwatch() {
  clearInterval(watching);
  watching = null;
  el("working").hidden = true;
  if (el("syncBar")) el("syncBar").hidden = true;
  if (el("syncSpark")) el("syncSpark").hidden = true;
}
let keySeq = 0, scheduleSeq = 0;
async function keyState() {
  const seq = ++keySeq;
  const host = normalizeHost(el("host").value);
  if (!host) { el("keyState").textContent = ""; return; }
  const text = await invoke("sync_key_status", { host }).catch(e => String(e));
  if (seq !== keySeq) return;
  el("keyState").textContent = text;
}
let shown = false;
async function refresh() {
  const state = await invoke("sync_status");
  if (!state.available) throw Error("Place the Jalantol agent executable next to the desktop app.");
  el("locked").hidden = !state.locked;
  el("setup").hidden = state.locked;
  el("result").hidden = state.locked || !hasResult;
  if (state.locked) {
    unwatch();
    syncedFolders();
    window.jtSound?.cancelSpeech?.();
    el("status").textContent = "Locked";
    el("key").value = "";
    hideSyncKey();
    if (el("host")) el("host").value = "";
    if (el("folder")) el("folder").value = "";
    if (el("message")) el("message").textContent = "";
    if (el("output")) el("output").textContent = "";
    if (el("resultTitle")) el("resultTitle").textContent = "";
    if (el("safetyBanner")) { el("safetyBanner").textContent = ""; el("safetyBanner").hidden = true; }
    if (el("conflicts")) el("conflicts").replaceChildren();
    if (el("bulkConflicts")) { el("bulkConflicts").replaceChildren(); el("bulkConflicts").hidden = true; }
    if (el("syncChips")) { el("syncChips").replaceChildren(); el("syncChips").hidden = true; }
    if (el("previewBuckets")) { el("previewBuckets").replaceChildren(); el("previewBuckets").hidden = true; }
    if (el("syncExplain")) el("syncExplain").textContent = "";
    if (el("missing")) el("missing").textContent = "";
    syncRateSamples = [];
    if (el("syncSpark")) { el("syncSpark").replaceChildren(); el("syncSpark").hidden = true; }
    committed = null;
    if (el("trashList")) el("trashList").replaceChildren();
    if (el("trashActions")) el("trashActions").replaceChildren();
    if (el("progress")) el("progress").textContent = "";
    if (el("keyState")) el("keyState").textContent = "";
    if (el("scheduleState")) el("scheduleState").textContent = "";
    if (el("linkState")) el("linkState").textContent = "";
    if (el("compareModal")?.open) el("compareModal").close();
    if (el("compareTitle")) el("compareTitle").textContent = "";
    if (el("compareLocal")) el("compareLocal").textContent = "";
    if (el("compareRemote")) el("compareRemote").textContent = "";
    if (el("compareMeta")) el("compareMeta").replaceChildren();
    if (el("compareOnlyDiff")) el("compareOnlyDiff").onchange = null;
    for (const id of ["compareKeepBoth", "compareKeepLocal", "compareKeepRemote", "comparePrevDiff", "compareNextDiff"]) {
      if (el(id)) el(id).onclick = null;
    }
    if (el("compareDiffPos")) el("compareDiffPos").textContent = "";
    if (el("syncPresets")) { el("syncPresets").replaceChildren(); el("syncPresets").hidden = true; }
    if (el("tailscaleHosts")) el("tailscaleHosts").replaceChildren();
    hasResult = false;
    resultOptions = null;
    resultDry = false;
    shown = false;
    return;
  }
  loadSyncPresets();
  syncedFolders();
  if (el("tailscaleHosts") && !el("tailscaleHosts").children.length) loadTailscaleDevices();
  if (state.saved && !el("host").value && !el("folder").value) {
    const s = state.saved;
    el("host").value = s.host;
    el("folder").value = s.folder;
    const radio = document.querySelector(`input[name=mode][value="${s.mode}"]`);
    if (radio) radio.checked = true;
    el("delete").checked = !!s.delete;
    el("replace").checked = !!s.replace;
    if (el("maxChange") && s.max_change !== undefined) el("maxChange").value = s.max_change ? String(s.max_change) : "0";
    if (el("interval") && s.interval) el("interval").value = s.interval;
    el("onChange").checked = s.watch !== false;
    if (el("excludeJunk")) el("excludeJunk").checked = !!s.exclude_junk;
    if (el("syncLimit")) el("syncLimit").value = s.limit_mb_s ? String(s.limit_mb_s) : "0";
    await scheduleState();
    await keyState();
  }
  if (state.running) watch();
  else if (state.last && !shown) { shown = true; report(state.last, !!state.last.dry); }
  if (still(el("status").textContent, "Checking this computer…")) el("status").textContent = "Ready";
}
async function scheduleState() {
  const seq = ++scheduleSeq;
  el("hourly").checked = false;
  if (el("viewLog")) el("viewLog").hidden = true;
  committed = null;
  paintDraft();
  const defaultHint = "Runs while you are signed in, even with Jalantol closed. Needs the key saved above.";
  if (!el("host").value.trim() || !el("folder").value) {
    el("scheduleState").textContent = defaultHint;
    return;
  }
  try {
    const text = await invoke("sync_schedule", { options: options(), action: "status" });
    if (seq !== scheduleSeq) return;
    el("hourly").checked = true;
    committed = keptCommitted() || snapshot();
    if (el("viewLog")) el("viewLog").hidden = false;
    const last = text.split("\n").find(l => l.startsWith("Last sync:"));
    el("scheduleState").textContent = "Runs in the background while you are signed in. " + (last || "");
    paintDraft();
  } catch {
    if (seq !== scheduleSeq) return;
    el("hourly").checked = false;
    if (el("viewLog")) el("viewLog").hidden = true;
    el("scheduleState").textContent = defaultHint;
  }
}
el("choose").onclick = () => task("", async () => {
  const path = await invoke("pick", { client: false, purpose: "sync" });
  if (path) {
    el("folder").value = path;
    clearStaleResult();
    if (el("trashList")) el("trashList").replaceChildren();
    if (el("trashActions")) el("trashActions").replaceChildren();
    await scheduleState();
  }
});
if (el("toggleSyncKey")) {
  el("toggleSyncKey").onclick = () => {
    const show = el("key").type === "password";
    el("key").type = show ? "text" : "password";
    el("toggleSyncKey").textContent = show ? "Hide" : "Show";
    el("toggleSyncKey").setAttribute("aria-pressed", String(show));
  };
}
function hideSyncKey() {
  el("key").type = "password";
  if (el("toggleSyncKey")) {
    el("toggleSyncKey").textContent = "Show";
    el("toggleSyncKey").setAttribute("aria-pressed", "false");
  }
}
addEventListener("blur", hideSyncKey);
document.addEventListener("visibilitychange", () => { if (document.hidden) hideSyncKey(); });
el("saveKey").onclick = () => task("Checking the key with the share…", async () => {
  keySeq++;
  const host = normalizeHost(el("host").value);
  if (host !== el("host").value) el("host").value = host;
  const key = sanitizeKey(el("key").value);
  const said = await invoke("save_sync_key", { host, key });
  el("key").value = "";
  hideSyncKey();
  el("keyState").textContent = said;
});
el("host").addEventListener("change", () => {
  clearStaleResult();
  if (el("linkState")) el("linkState").textContent = "";
  keyState().catch(() => {});
  scheduleState().catch(() => {});
});
if (el("testLink")) {
  el("testLink").onclick = () => task("Testing connection speed…", async () => {
    if (el("linkState")) el("linkState").textContent = "";
    const host = normalizeHost(el("host").value);
    if (host !== el("host").value) el("host").value = host;
    const res = await invoke("test_sync_link", { host });
    const rtt = res.rtt_ms != null ? `${res.rtt_ms} ms` : "reachable";
    const speed = res.throughput_mb_s != null ? ` · ${res.throughput_mb_s} MB/s` : "";
    const note = res.relay_suspected
      ? " (slow — may be relayed via Tailscale DERP)"
      : res.throughput_mb_s != null ? " (direct link)" : "";
    if (el("linkState")) el("linkState").textContent = (res.relay_suspected ? "⚠ " : "✓ ") + rtt + speed + note;
  });
}
function fmtSize(n) {
  if (n == null) return "unknown";
  let v = Number(n), i = 0;
  while (v >= 1024 && i < 4) { v /= 1024; i++; }
  return (i ? v.toFixed(1) : String(v)) + " " + ["B", "KB", "MB", "GB", "TB"][i];
}
function computeLineDiff(aText, bText) {
  const a = (aText || "").split(/\r?\n/);
  const b = (bText || "").split(/\r?\n/);
  // Trim common prefix & suffix before applying the 300x300 LCS cap so large files
  // with localized edits still get accurate LCS alignment.
  let pre = 0;
  const minLen = Math.min(a.length, b.length);
  while (pre < minLen && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < minLen - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const aMid = a.slice(pre, a.length - suf);
  const bMid = b.slice(pre, b.length - suf);
  const left = [], right = [];
  for (let i = 0; i < pre; i++) {
    left.push({ kind: "same", num: i + 1, text: a[i] });
    right.push({ kind: "same", num: i + 1, text: b[i] });
  }
  if (aMid.length <= 300 && bMid.length <= 300) {
    const m = aMid.length, n = bMid.length;
    const dp = Array.from({ length: m + 1 }, () => new Uint16Array(n + 1));
    for (let i = m - 1; i >= 0; i--) {
      for (let j = n - 1; j >= 0; j--) {
        dp[i][j] = aMid[i] === bMid[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
      }
    }
    let i = 0, j = 0;
    while (i < m || j < n) {
      if (i < m && j < n && aMid[i] === bMid[j]) {
        left.push({ kind: "same", num: pre + i + 1, text: aMid[i] });
        right.push({ kind: "same", num: pre + j + 1, text: bMid[j] });
        i++; j++;
      } else if (j < n && (i === m || dp[i][j + 1] >= dp[i + 1][j])) {
        left.push({ kind: "gap", num: "", text: "" });
        right.push({ kind: "add", num: pre + j + 1, text: bMid[j] });
        j++;
      } else {
        left.push({ kind: "del", num: pre + i + 1, text: aMid[i] });
        right.push({ kind: "gap", num: "", text: "" });
        i++;
      }
    }
  } else {
    const max = Math.max(aMid.length, bMid.length);
    for (let i = 0; i < max; i++) {
      const same = aMid[i] === bMid[i];
      left.push({ kind: same ? "same" : aMid[i] === undefined ? "gap" : "del", num: aMid[i] === undefined ? "" : pre + i + 1, text: aMid[i] ?? "" });
      right.push({ kind: same ? "same" : bMid[i] === undefined ? "gap" : "add", num: bMid[i] === undefined ? "" : pre + i + 1, text: bMid[i] ?? "" });
    }
  }
  for (let i = 0; i < suf; i++) {
    left.push({ kind: "same", num: a.length - suf + i + 1, text: a[a.length - suf + i] });
    right.push({ kind: "same", num: b.length - suf + i + 1, text: b[b.length - suf + i] });
  }
  return { left, right };
}
function appendInlineDiff(line, text, otherText) {
  if (typeof otherText !== "string" || !text || !otherText || text === otherText) {
    line.append(text + "\n");
    return;
  }
  let pre = 0, maxPre = Math.min(text.length, otherText.length);
  while (pre < maxPre && text[pre] === otherText[pre]) pre++;
  let suf = 0, maxSuf = Math.min(text.length - pre, otherText.length - pre);
  while (suf < maxSuf && text[text.length - 1 - suf] === otherText[otherText.length - 1 - suf]) suf++;
  const midEnd = text.length - suf;
  if (pre > 0) line.append(text.slice(0, pre));
  if (midEnd > pre) {
    const mark = document.createElement("span");
    mark.className = "diff-word";
    mark.textContent = text.slice(pre, midEnd);
    line.append(mark);
  }
  if (suf > 0) line.append(text.slice(midEnd));
  line.append("\n");
}
function renderDiffPane(pre, rows, onlyDiff, otherRows = null) {
  const frag = document.createDocumentFragment();
  let shownRows = 0;
  for (let i = 0; i < rows.length; i++) {
    const r = rows[i];
    if (onlyDiff && r.kind === "same") continue;
    shownRows++;
    const line = document.createElement("span");
    line.className = "diff-line" + (r.kind === "del" ? " diff-del" : r.kind === "add" ? " diff-add" : r.kind === "gap" ? " diff-gap" : "");
    const ln = document.createElement("span");
    ln.className = "ln";
    ln.textContent = r.num ? String(r.num) : "";
    line.append(ln);
    // Pair adjacent del/add lines (or same-index modified lines) for inline highlight.
    let peerText = null;
    if (otherRows && (r.kind === "del" || r.kind === "add")) {
      const opp = r.kind === "del" ? "add" : "del";
      if (otherRows[i]?.kind === opp) peerText = otherRows[i].text;
      else if (r.kind === "del" && rows[i + 1]?.kind === "gap" && otherRows[i + 1]?.kind === "add") peerText = otherRows[i + 1].text;
      else if (r.kind === "add" && i > 0 && rows[i - 1]?.kind === "gap" && otherRows[i - 1]?.kind === "del") peerText = otherRows[i - 1].text;
    }
    appendInlineDiff(line, r.text, peerText);
    frag.append(line);
  }
  if (!shownRows) {
    const line = document.createElement("span");
    line.className = "diff-line diff-gap";
    line.textContent = "No differing lines in preview.";
    frag.append(line);
  }
  pre.replaceChildren(frag);
}
let compareHunks = 0;
async function openCompare(path) {
  const dlg = el("compareModal");
  if (!dlg) return;
  await task(`Comparing ${path}…`, async () => {
    const info = await invoke("compare_conflict", { options: resultOptions || options(), path });
    el("compareTitle").textContent = "Compare · " + info.path;
    const fmtAhead = (sec) => {
      const a = Math.abs(Math.round(sec));
      if (a < 60) return `${a}s ahead`;
      if (a < 3600) return `${Math.round(a / 60)}m ahead`;
      if (a < 86400) return `${Math.round(a / 3600)}h ahead`;
      return `${Math.round(a / 86400)}d ahead`;
    };
    const mkBadge = (text, muted = false) => {
      const s = document.createElement("span");
      s.className = "cmp-badge" + (muted ? " muted" : "");
      s.textContent = text;
      return s;
    };
    const localTime = info.local_modified ? " · modified " + new Date(info.local_modified * 1000).toLocaleString() : "";
    const remoteTime = info.remote_modified ? " · modified " + new Date(info.remote_modified * 1000).toLocaleString() : "";
    const meta = el("compareMeta");
    meta.replaceChildren();
    const left = document.createElement("div");
    left.textContent = `This computer: ${fmtSize(info.local_size)}${localTime}`;
    const right = document.createElement("div");
    right.textContent = `Share: ${fmtSize(info.remote_size)}${remoteTime}` + (info.text_preview || info.image_preview ? "" : " (binary or >256 KB — preview skipped)");
    if (info.local_modified && info.remote_modified && info.local_modified !== info.remote_modified) {
      const diffSec = info.local_modified - info.remote_modified;
      (diffSec > 0 ? left : right).append(mkBadge(`Newer · ${fmtAhead(diffSec)}`));
    }
    if (info.local_size != null && info.remote_size != null && info.local_size !== info.remote_size) {
      const diffB = info.local_size - info.remote_size;
      (diffB > 0 ? left : right).append(mkBadge(`+${fmtSize(Math.abs(diffB))}`, true));
    }
    meta.append(left, right);
    const grid = el("compareGrid");
    const diffBar = el("compareDiffBar");
    if (info.text_preview) {
      const diff = computeLineDiff(info.local_text, info.remote_text);
      let hunkLines = [], hunkIdx = -1;
      const updateDiffPos = () => {
        compareHunks = hunkLines.length;
        if (el("compareDiffPos")) {
          el("compareDiffPos").textContent = hunkLines.length
            ? (hunkIdx >= 0 ? `${hunkIdx + 1} / ${hunkLines.length}` : `${hunkLines.length} diff${hunkLines.length === 1 ? "" : "s"}`)
            : "Identical preview";
        }
        if (el("comparePrevDiff")) el("comparePrevDiff").disabled = !hunkLines.length;
        if (el("compareNextDiff")) el("compareNextDiff").disabled = !hunkLines.length;
      };
      const jumpHunk = (dir) => {
        if (!hunkLines.length) return;
        hunkIdx = hunkIdx < 0 ? (dir > 0 ? 0 : hunkLines.length - 1) : (hunkIdx + dir + hunkLines.length) % hunkLines.length;
        const rowIdx = hunkLines[hunkIdx];
        for (const pane of [el("compareLocal"), el("compareRemote")]) {
          pane.querySelectorAll(".diff-focus").forEach(n => n.classList.remove("diff-focus"));
          const node = pane.children[rowIdx];
          if (node) {
            node.classList.add("diff-focus");
            node.scrollIntoView({ block: "center" });
          }
        }
        updateDiffPos();
      };
      const drawDiff = () => {
        const only = !!el("compareOnlyDiff")?.checked;
        renderDiffPane(el("compareLocal"), diff.left, only, diff.right);
        renderDiffPane(el("compareRemote"), diff.right, only, diff.left);
        hunkLines = [];
        hunkIdx = -1;
        let inDiff = false, visIdx = 0;
        for (let i = 0; i < diff.left.length; i++) {
          const isSame = diff.left[i].kind === "same" && diff.right[i].kind === "same";
          if (only && isSame) continue;
          if (!isSame) {
            if (!inDiff) { hunkLines.push(visIdx); inDiff = true; }
          } else {
            inDiff = false;
          }
          visIdx++;
        }
        el("compareLocal").scrollTop = 0;
        el("compareRemote").scrollTop = 0;
        updateDiffPos();
      };
      if (el("compareOnlyDiff")) {
        el("compareOnlyDiff").checked = false;
        el("compareOnlyDiff").onchange = drawDiff;
      }
      if (el("comparePrevDiff")) el("comparePrevDiff").onclick = () => jumpHunk(-1);
      if (el("compareNextDiff")) el("compareNextDiff").onclick = () => jumpHunk(1);
      if (diffBar) diffBar.hidden = false;
      drawDiff();
      grid.hidden = false;
    } else {
      compareHunks = 0;
      el("compareLocal").textContent = "";
      el("compareRemote").textContent = "";
      if (diffBar) diffBar.hidden = true;
      grid.hidden = true;
    }
    const imgsBox = el("compareImgs");
    if (imgsBox) {
      if (info.image_preview && info.local_image && info.remote_image) {
        if (el("compareLocalImg")) el("compareLocalImg").src = info.local_image;
        if (el("compareRemoteImg")) el("compareRemoteImg").src = info.remote_image;
        imgsBox.hidden = false;
      } else {
        if (el("compareLocalImg")) el("compareLocalImg").removeAttribute("src");
        if (el("compareRemoteImg")) el("compareRemoteImg").removeAttribute("src");
        imgsBox.hidden = true;
      }
    }
    const resolve = async (side) => {
      const opts = resultOptions || options();
      if (!await runsWholeSync()) return;
      dlg.close();
      task(`Keeping ${side === "local" ? "this computer's" : "the share's"} version…`, async () => {
        watch();
        try { report(await invoke("run_sync", { options: opts, dry: false, keep: side, path }), false, opts); }
        finally { unwatch(); }
      });
    };
    el("compareKeepLocal").textContent = keepLabel("local", false);
    el("compareKeepRemote").textContent = keepLabel("remote", false);
    if (el("compareKeepBoth")) {
      el("compareKeepBoth").textContent = resultDry ? "Keep both and run the sync now" : "Keep both";
      el("compareKeepBoth").onclick = async () => {
        const opts = resultOptions || options();
        if (!await runsWholeSync()) return;
        dlg.close();
        task("Copying your version and keeping both…", async () => {
          const copyRel = await invoke("keep_both_conflict", { options: opts, path });
          watch();
          try {
            const res = await invoke("run_sync", { options: opts, dry: false, keep: "remote", path });
            report(res, false, opts);
            if (res?.ok && !(res.conflicts?.length)) {
              el("message").textContent = `Saved your copy as ${copyRel} and kept the share's version.`;
            } else {
              const prev = el("message").textContent;
              el("message").textContent = (prev ? prev + " " : "") + `(Your local copy was saved as ${copyRel}.)`;
            }
            loadSyncPresets().catch(() => {});
          } finally { unwatch(); }
        });
      };
    }
    el("compareKeepLocal").onclick = () => resolve("local");
    el("compareKeepRemote").onclick = () => resolve("remote");
    if (!dlg.open) dlg.showModal();
  });
  // Re-apply Prev/Next diff disabled state after `task()` re-enables page buttons.
  if (el("compareModal")?.open) {
    const empty = !compareHunks;
    if (el("comparePrevDiff")) el("comparePrevDiff").disabled = empty;
    if (el("compareNextDiff")) el("compareNextDiff").disabled = empty;
  }
}
async function loadSyncPresets() {
  const bar = el("syncPresets");
  if (!bar || !el("locked").hidden) return;
  const list = await invoke("sync_presets").catch(() => []);
  if (!el("locked").hidden) return;
  if (!Array.isArray(list) || list.length < 2) {
    bar.replaceChildren();
    bar.hidden = true;
    return;
  }
  const label = document.createElement("small");
  label.textContent = "Recent:";
  bar.replaceChildren(label, ...list.map(p => {
    const chip = document.createElement("span");
    chip.className = "preset-chip";
    const pick = document.createElement("button");
    pick.type = "button";
    const folderBase = (p.folder || "").replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p.folder;
    pick.textContent = `${p.host} · ${folderBase}`;
    pick.onclick = async () => {
      el("host").value = p.host || "";
      el("folder").value = p.folder || "";
      const radio = document.querySelector(`input[name=mode][value="${p.mode}"]`);
      if (radio) radio.checked = true;
      el("delete").checked = !!p.delete;
      el("replace").checked = !!p.replace;
      if (el("maxChange")) el("maxChange").value = p.max_change ? String(p.max_change) : "0";
      if (el("interval") && p.interval) el("interval").value = p.interval;
      el("onChange").checked = p.watch !== false;
      if (el("excludeJunk")) el("excludeJunk").checked = !!p.exclude_junk;
      if (el("syncLimit")) el("syncLimit").value = p.limit_mb_s ? String(p.limit_mb_s) : "0";
      clearStaleResult();
      ready();
      await keyState().catch(() => {});
      await scheduleState().catch(() => {});
    };
    const del = document.createElement("button");
    del.type = "button";
    del.className = "preset-del";
    del.title = "Remove preset";
    del.setAttribute("aria-label", `Remove preset ${p.host} ${folderBase}`);
    del.textContent = "×";
    del.onclick = async () => {
      try { await invoke("delete_sync_preset", { host: p.host, folder: p.folder }); }
      catch (e) { el("message").textContent = String(e); return; }
      loadSyncPresets();
    };
    chip.append(pick, del);
    return chip;
  }));
  bar.hidden = false;
}
function paintNavBadges(summary) {
  if (!summary) return;
  const map = {
    "setup.html": !!summary.drive_running,
    "share.html": !!summary.sharing,
    "sync.html": !!summary.syncing,
  };
  document.querySelectorAll("header nav a").forEach(a => {
    const on = !!map[a.getAttribute("href")];
    let dot = a.querySelector(".nav-dot");
    if (on && !dot) {
      dot = document.createElement("span");
      dot.className = "nav-dot";
      dot.title = "Active";
      a.append(dot);
    } else if (!on && dot) {
      dot.remove();
    }
  });
}
let disposed = false;
const unlisteners = [];
const trackUnlisten = p => {
  if (p && typeof p.then === "function") {
    p.then(fn => {
      if (typeof fn !== "function") return;
      if (disposed) { try { fn(); } catch {} }
      else unlisteners.push(fn);
    }).catch(() => {});
  }
};
function clearCompareModal() {
  if (el("compareTitle")) el("compareTitle").textContent = "";
  if (el("compareLocal")) el("compareLocal").replaceChildren();
  if (el("compareRemote")) el("compareRemote").replaceChildren();
  if (el("compareMeta")) el("compareMeta").replaceChildren();
  if (el("compareDiffPos")) el("compareDiffPos").textContent = "";
  if (el("compareOnlyDiff")) el("compareOnlyDiff").onchange = null;
  if (el("compareLocalImg")) el("compareLocalImg").removeAttribute("src");
  if (el("compareRemoteImg")) el("compareRemoteImg").removeAttribute("src");
  if (el("compareImgs")) el("compareImgs").hidden = true;
  for (const id of ["compareKeepBoth", "compareKeepLocal", "compareKeepRemote", "comparePrevDiff", "compareNextDiff"]) {
    if (el(id)) el(id).onclick = null;
  }
}
el("compareModal")?.addEventListener("keydown", e => {
  if (!el("compareModal")?.open) return;
  const tag = document.activeElement?.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA") return;
  if (e.key === "ArrowUp" && el("comparePrevDiff") && !el("comparePrevDiff").disabled) { e.preventDefault(); el("comparePrevDiff").click(); }
  else if (e.key === "ArrowDown" && el("compareNextDiff") && !el("compareNextDiff").disabled) { e.preventDefault(); el("compareNextDiff").click(); }
  // Choosing runs a sync: only with Alt, so a stray key does not.
  else if (!e.altKey || e.ctrlKey || e.metaKey) return;
  else if (e.code === "Digit1" && el("compareKeepLocal")) { e.preventDefault(); el("compareKeepLocal").click(); }
  else if (e.code === "Digit2" && el("compareKeepRemote")) { e.preventDefault(); el("compareKeepRemote").click(); }
  else if (e.code === "KeyB" && el("compareKeepBoth")) { e.preventDefault(); el("compareKeepBoth").click(); }
});
el("compareModal")?.addEventListener("close", () => {
  if (!el("compareModal")?.open) clearCompareModal();
});
{
  const leftPane = el("compareLocal"), rightPane = el("compareRemote");
  let scrollSync = false;
  const bindScroll = (src, dst) => src?.addEventListener("scroll", () => {
    if (scrollSync || !dst) return;
    scrollSync = true;
    dst.scrollTop = src.scrollTop;
    dst.scrollLeft = src.scrollLeft;
    requestAnimationFrame(() => { scrollSync = false; });
  }, { passive: true });
  bindScroll(leftPane, rightPane);
  bindScroll(rightPane, leftPane);
}
addEventListener("pagehide", () => {
  disposed = true;
  unwatch();
  hideSyncKey();
  if (el("key")) el("key").value = "";
  clearCompareModal();
  while (unlisteners.length) {
    try { unlisteners.pop()(); } catch {}
  }
});
invoke("desktop_summary").then(paintNavBadges).catch(() => {});
trackUnlisten(window.__TAURI__?.event?.listen?.("jalantol:status", ({ payload }) => {
  paintNavBadges(payload);
  if (payload?.locked && el("locked")?.hidden) refresh().catch(() => {});
}));
if (el("compareClose")) el("compareClose").onclick = () => el("compareModal")?.close();
// The run reports its result through `watch`, also after leaving the page.
async function sync(dry) {
  const opts = options();
  watch();
  try {
    report(await invoke("run_sync", { options: opts, dry }), dry, opts);
    loadSyncPresets().catch(() => {});
  } finally { shown = true; unwatch(); }
}
el("preview").onclick = () => task("Asking the share what would change…", () => sync(true));
el("run").onclick = () => task("Syncing… Large folders take a while.", () => sync(false));
el("stop").onclick = () => invoke("cancel_sync").catch(e => { el("message").textContent = String(e); });
el("hourly").onchange = () => task("", async () => {
  scheduleSeq++;
  const on = el("hourly").checked;
  try {
    const said = await invoke("sync_schedule", { options: options(), action: on ? "on" : "off" });
    syncedFolders();
    committed = on ? snapshot() : null;
    keepCommitted(committed);
    if (el("viewLog")) el("viewLog").hidden = !on;
    el("scheduleState").textContent = on ? said.split("\n").slice(0, 2).join(" ") : "Not synced in the background.";
  } catch (e) {
    el("hourly").checked = !on;
    throw e;
  } finally {
    paintDraft();
  }
});
// What the background sync of this host and folder runs with, as last saved
// from this page. Changing the form does not change it; Save does.
let committed = null;
function snapshot() {
  const m = mode();
  return { mode: m, delete: m === "two-way" && el("delete").checked, replace: m !== "two-way" && el("replace").checked,
    maxChange: el("maxChange")?.value || "30", interval: el("interval")?.value || "1h",
    watch: el("onChange").checked, excludeJunk: !!el("excludeJunk")?.checked, limitMb: el("syncLimit")?.value || "0" };
}
function restoreSnapshot(snap) {
  if (!snap) return;
  const radio = document.querySelector(`input[name=mode][value="${snap.mode}"]`);
  if (radio) radio.checked = true;
  el("delete").checked = !!snap.delete;
  el("replace").checked = !!snap.replace;
  if (el("maxChange")) el("maxChange").value = snap.maxChange;
  if (el("interval")) el("interval").value = snap.interval;
  el("onChange").checked = snap.watch;
  if (el("excludeJunk")) el("excludeJunk").checked = !!snap.excludeJunk;
  if (el("syncLimit")) el("syncLimit").value = snap.limitMb || "0";
  ready();
}
// The saved settings are kept per schedule under a hash of host and folder,
// so this page knows them again next time without keeping the path itself.
function scheduleKey() {
  let h = 0x811c9dc5;
  for (const c of normalizeHost(el("host").value) + "\n" + el("folder").value) h = Math.imul(h ^ c.codePointAt(0), 16777619) >>> 0;
  return "jtSchedule" + h.toString(16);
}
function keptCommitted() {
  try { const v = JSON.parse(localStorage.getItem(scheduleKey()) || "null"); return v && typeof v === "object" ? v : null; }
  catch { return null; }
}
function keepCommitted(snap) {
  try { snap ? localStorage.setItem(scheduleKey(), JSON.stringify(snap)) : localStorage.removeItem(scheduleKey()); } catch {}
}
const draftNames = {
  mode: "Mode", delete: "Sync deletions", replace: "Replace files that differ", maxChange: "Safety limit",
  interval: "How often", watch: "Also soon after a change", excludeJunk: "Skip OS & build junk", limitMb: "Speed limit",
};
const modeNames = { "two-way": "Two-way", get: "Copy from the share", push: "Send to the share" };
function draftValue(key, value) {
  if (key === "mode") return modeNames[value] || value;
  if (typeof value === "boolean") return value ? "On" : "Off";
  const select = { maxChange: "maxChange", interval: "interval", limitMb: "syncLimit" }[key];
  const option = select && [...(el(select)?.options || [])].find(o => o.value === String(value));
  // The option's own words, in English: lang.js translates them as it shows them.
  return option?.dataset.text || option?.textContent || String(value);
}
// What Save would change in the background sync.
function draftChanges() {
  if (!el("hourly").checked || !committed) return [];
  const now = snapshot();
  return Object.keys(draftNames).filter(k => String(now[k]) !== String(committed[k])).map(k => [k, committed[k], now[k]]);
}
function paintDraft() {
  const box = el("scheduleDraft");
  if (!box) return;
  const changes = draftChanges();
  box.hidden = !changes.length;
  el("scheduleDiff").replaceChildren(...changes.map(([k, was, now]) => {
    const li = document.createElement("li");
    const name = document.createElement("strong"), from = document.createElement("span"), to = document.createElement("span");
    name.textContent = draftNames[k];
    from.textContent = draftValue(k, was);
    to.textContent = draftValue(k, now);
    li.append(name, ": ", from, " → ", to);
    return li;
  }));
}
// Options that decide what a run does: a result shown for other ones is stale.
function outcomeChanged() {
  clearStaleResult();
  ready();
  paintDraft();
}
function timingChanged() {
  ready();
  paintDraft();
}
if (el("scheduleSave")) {
  el("scheduleSave").onclick = async () => {
    const changes = draftChanges();
    if (!changes.length) return;
    // These run unattended, without a preview: ask before they do.
    const risky = changes.some(([k]) => ["mode", "delete", "replace", "maxChange"].includes(k));
    if (risky && !await jtAsk(tr("The background sync will run with these settings, without a preview. Save them?"))) return;
    task("Updating schedule…", async () => {
      const said = await invoke("sync_schedule", { options: options(), action: "on" });
      syncedFolders();
      el("scheduleState").textContent = said.split("\n").slice(0, 2).join(" ");
      committed = snapshot();
      keepCommitted(committed);
      paintDraft();
    });
  };
}
if (el("scheduleUndo")) {
  el("scheduleUndo").onclick = () => {
    restoreSnapshot(committed);
    outcomeChanged();
  };
}
// The English words of each option, before lang.js translates them.
for (const id of ["maxChange", "interval", "syncLimit"]) for (const o of el(id)?.options || []) o.dataset.text = o.textContent;
if (el("interval")) el("interval").onchange = timingChanged;
el("onChange").onchange = timingChanged;
if (el("syncLimit")) el("syncLimit").onchange = timingChanged;
if (el("maxChange")) el("maxChange").onchange = outcomeChanged;
if (el("excludeJunk")) el("excludeJunk").onchange = outcomeChanged;
el("delete").onchange = outcomeChanged;
el("replace").onchange = outcomeChanged;
if (el("viewLog")) {
  el("viewLog").onclick = () => task("Reading background sync log…", async () => {
    const text = await invoke("sync_log", { options: options() });
    show("Background sync log", { out: text, err: "", conflicts: [] });
  });
}
if (el("checkTrash")) {
  const loadTrash = async () => {
    const text = await invoke("sync_trash_list", { folder: el("folder").value });
    const list = el("trashList");
    const actions = el("trashActions");
    list.replaceChildren();
    if (actions) actions.replaceChildren();
    const lines = text.split("\n").map(l => l.trim()).filter(Boolean);
    const items = lines.map(l => l.match(/^(\d{4}-\d{2}-\d{2})  (.+)  \(([^)]+)\)$/)).filter(Boolean);
    if (!items.length) {
      const li = document.createElement("li");
      li.textContent = text || "Trash is empty.";
      list.append(li);
      return;
    }
    if (actions) {
      const days = [...new Set(items.map(([, day]) => day))];
      for (const day of days) {
        const count = items.filter(([, d]) => d === day).length;
        const btn = document.createElement("button");
        btn.textContent = `Restore all from ${day} (${count})`;
        btn.onclick = async () => {
          if (!await jtAsk(tr(`Restore all ${count} deleted ${count === 1 ? "file" : "files"} from ${day}? Existing files in this folder will not be overwritten.`))) return;
          task(`Restoring files from ${day}…`, async () => {
            const res = await invoke("sync_trash_restore", { folder: el("folder").value, day });
            show("Restored from trash", { out: res, err: "", conflicts: [] });
            await loadTrash();
          });
        };
        actions.append(btn);
      }
    }
    for (const [full, , rel] of items) {
      const li = document.createElement("li");
      const code = document.createElement("code");
      code.textContent = full;
      const btn = document.createElement("button");
      btn.textContent = "Restore";
      btn.onclick = () => task(`Restoring ${rel}…`, async () => {
        const res = await invoke("sync_trash_restore", { folder: el("folder").value, path: rel });
        show("Restored from trash", { out: res, err: "", conflicts: [] });
        await loadTrash();
      });
      li.append(code, btn);
      list.append(li);
    }
  };
  el("checkTrash").onclick = () => task("Checking .jalantol-trash…", loadTrash);
}
el("unlock").onclick = () => task("Waiting for this computer's sign-in…", async () => {
  await invoke("unlock");
  await refresh();
});
for (const id of ["host", "key"]) el(id).addEventListener("input", ready);
document.querySelectorAll("input[name=mode]").forEach(r => r.onchange = outcomeChanged);
// Using this page counts as activity for the inactivity lock, as on Share.
let pinged = 0;
for (const type of ["pointerdown", "keydown"]) addEventListener(type, () => {
  if (Date.now() - pinged < 30000) return;
  pinged = Date.now();
  invoke("share_activity").catch(() => {});
}, { passive: true });
addEventListener("focus", () => { if (!busy) refresh().catch(() => {}); });
// Populate Tailscale device suggestions without blocking the page, and retry
// on host focus if Tailscale connected after Jalantol Desktop opened.
let loadingDevices = false;
function loadTailscaleDevices() {
  const dl = el("tailscaleHosts");
  if (!dl || loadingDevices) return;
  loadingDevices = true;
  invoke("tailscale_devices").then(list => {
    if (!Array.isArray(list) || !el("locked").hidden) return;
    const valid = list.filter(d => d && d.name && d.ip);
    const counts = new Map();
    for (const d of valid) {
      const k = d.name.toLowerCase();
      counts.set(k, (counts.get(k) || 0) + 1);
    }
    dl.replaceChildren(...valid.map(d => {
      const opt = document.createElement("option");
      const dup = (counts.get(d.name.toLowerCase()) || 0) > 1;
      // Use the IP directly when two Tailscale peers share the same short name.
      opt.value = dup ? d.ip : d.name;
      opt.label = `${d.name} (${d.ip})${d.sharing ? " · Jalantol share active" : d.online ? "" : " · offline"}`;
      return opt;
    }));
  }).catch(() => {}).finally(() => { loadingDevices = false; });
}
if (el("host")) {
  el("host").addEventListener("blur", () => {
    const clean = normalizeHost(el("host").value);
    if (clean !== el("host").value) { el("host").value = clean; ready(); }
  });
  el("host").addEventListener("focus", () => {
    if (el("tailscaleHosts") && !el("tailscaleHosts").children.length && !el("setup").hidden) loadTailscaleDevices();
  });
}
trackUnlisten(window.__TAURI__?.webview?.getCurrentWebview?.()?.onDragDropEvent?.(async ({ payload }) => {
  const canDrop = !el("setup").hidden && el("locked").hidden && !busy;
  el("folder").style.outline = canDrop && (payload?.type === "over" || payload?.type === "enter") ? "2px dashed var(--accent)" : "";
  if (payload?.type !== "drop" || !payload.paths?.length || !canDrop) return;
  try {
    const folder = await invoke("check_folder", { path: payload.paths[0] });
    el("folder").value = folder;
    clearStaleResult();
    if (el("trashList")) el("trashList").replaceChildren();
    if (el("trashActions")) el("trashActions").replaceChildren();
    ready();
    await scheduleState();
    el("message").textContent = "Folder selected from drag and drop.";
  } catch (err) {
    el("message").textContent = String(err);
  }
}));
task("", refresh);

el("sendFiles").onclick = () => invoke("open_send_window", { paths: [] });
/* Every folder this computer syncs on a schedule, however it was set up. */
let syncedSeq = 0;
// "ok at TIME", "ok at TIME: 1 file could not be read" or
// "exit code 2 (host unreachable) at TIME: CAUSE", in words.
function lastSync(text) {
  const e = document.createElement("small");
  const [, how, why, at, cause] = /^(ok|exit code \d+(?: \(([^)]*)\))?) at (\S+ \S+?)(?:: (.*))?$/.exec(text || "") || [];
  if (!at) { e.textContent = "Not synced yet"; return e; }
  const when = document.createElement("span"), what = document.createElement("span");
  when.textContent = new Date(at.replace(" ", "T")).toLocaleString(document.documentElement.lang, { dateStyle: "medium", timeStyle: "short" }) + " · ";
  when.translate = false;
  what.textContent = how === "ok" && !cause ? "Last sync went well" : how === "ok" ? "Some files could not be read" : "Last sync failed: " + (why || "failed");
  if (cause) e.title = cause;
  if (cause || how !== "ok") e.className = "sync-warn";
  e.append(when, what);
  if (cause) { const more = document.createElement("span"); more.className = "sync-cause"; more.textContent = cause; e.append(more); }
  return e;
}
async function syncedFolders() {
  const seq = ++syncedSeq;
  const all = el("locked").hidden ? await invoke("synced_folders").catch(() => []) : [];
  if (seq !== syncedSeq) return;
  const line = (tag, text, name) => { const e = document.createElement(tag); e.textContent = text; e.translate = !name; return e; };
  el("syncedBox").hidden = !all.length || !el("locked").hidden;
  el("synced").replaceChildren(...all.map(s => {
    const li = document.createElement("li"), stop = line("button", "Stop syncing");
    stop.type = "button";
    stop.setAttribute("aria-label", "Stop syncing " + s.folder);
    stop.onclick = () => task("Updating schedule…", async () => {
      await invoke("stop_synced", { host: s.host, folder: s.folder });
      await syncedFolders();
      await scheduleState();
    });
    li.append(line("strong", s.folder + " ↔ " + s.host, true), line("small", (s.watch ? "After a change and every " : "Every ") + s.interval + (s.state === null ? " · missing from the scheduler, set it up again" : "")), lastSync(s.last_sync), stop);
    return li;
  }));
}
