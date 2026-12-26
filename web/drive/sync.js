"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
let busy = false, watching = null, hasResult = false;
async function task(text, run) {
  if (busy) return;
  busy = true;
  // Stop stays usable while a sync runs.
  document.querySelectorAll("button:not(#stop),input,select").forEach(b => b.disabled = true);
  el("message").textContent = text;
  try { await run(); el("message").textContent = ""; }
  catch (e) { el("message").textContent = String(e); }
  finally {
    busy = false;
    document.querySelectorAll("button,input,select").forEach(b => b.disabled = false);
    ready();
  }
}
const mode = () => document.querySelector("input[name=mode]:checked").value;
function options() {
  const mc = el("maxChange") ? Number(el("maxChange").value) : 30;
  return { host: el("host").value.trim(), folder: el("folder").value, mode: mode(),
    delete: mode() === "two-way" && el("delete").checked, replace: mode() !== "two-way" && el("replace").checked,
    max_change: mc > 0 ? mc : null, interval: el("interval") ? el("interval").value : "1h" };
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
  if (el("checkTrash")) el("checkTrash").disabled = busy || !el("folder").value;
  el("saveKey").disabled = busy || !el("host").value.trim() || !el("key").value;
}
function show(title, result, banner = "") {
  hasResult = true;
  el("result").hidden = false;
  el("resultTitle").textContent = title;
  if (el("safetyBanner")) {
    el("safetyBanner").textContent = banner;
    el("safetyBanner").hidden = !banner;
  }
  el("output").textContent = [result.out, result.err].filter(t => t && t.trim()).join("\n").trim() || "Nothing to report.";
  const list = el("conflicts");
  list.replaceChildren();
  for (const path of result.conflicts || []) {
    const item = document.createElement("li");
    const name = document.createElement("code");
    name.textContent = path;
    item.append(name);
    for (const [side, label] of [["local", "Keep mine"], ["remote", "Keep theirs"]]) {
      const button = document.createElement("button");
      button.textContent = label;
      button.title = side === "local" ? "Use this computer's version on both sides" : "Use the share's version on both sides";
      button.onclick = () => task(`Keeping ${side === "local" ? "this computer's" : "the share's"} version…`, async () => {
        watch();
        try { report(await invoke("run_sync", { options: options(), dry: false, keep: side, path }), false); }
        finally { unwatch(); }
      });
      item.append(button);
    }
    list.append(item);
  }
}
function report(result, dry) {
  const conflicts = (result.conflicts || []).length;
  const stoppedByLimit = !dry && !result.ok && (result.code === 5 || /more than --max-change/.test(result.err || ""));
  const title = dry ? "What a sync would do"
    : result.ok ? "Synced"
    : stoppedByLimit ? "Stopped by safety limit"
    : conflicts ? (conflicts === 1 ? "1 conflict to choose" : `${conflicts} conflicts to choose`)
    : "The sync did not finish";
  const banner = stoppedByLimit
    ? "Stopped before writing anything: too many files would be overwritten or deleted at once (possible ransomware or folder damage). Click Preview and open a few files first; if the change is expected, raise Safety limit or set it to Off for one run."
    : "";
  show(title, result, banner);
  el("status").textContent = dry ? "Preview" : result.ok ? "In sync" : stoppedByLimit ? "Stopped by safety limit" : conflicts ? "Needs a choice" : "Sync failed";
}
// While a sync runs, its latest output line, and Stop; after, its result.
function watch() {
  if (watching) return;
  el("working").hidden = false;
  watching = setInterval(async () => {
    const state = await invoke("sync_status").catch(() => null);
    if (!state) return;
    el("progress").textContent = state.progress || "Syncing…";
    if (!state.running) {
      unwatch();
      if (state.last) report(state.last, !!state.last.dry);
    }
  }, 1000);
}
function unwatch() {
  clearInterval(watching);
  watching = null;
  el("working").hidden = true;
}
let keySeq = 0, scheduleSeq = 0;
async function keyState() {
  const seq = ++keySeq;
  const host = el("host").value.trim();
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
  if (state.locked) { el("status").textContent = "Locked"; return; }
  if (state.running) watch();
  else if (state.last && !shown) { shown = true; report(state.last, !!state.last.dry); }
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
    await scheduleState();
    await keyState();
  }
  if (el("status").textContent.startsWith("Checking")) el("status").textContent = "Ready";
}
async function scheduleState() {
  const seq = ++scheduleSeq;
  el("hourly").checked = false;
  if (el("viewLog")) el("viewLog").hidden = true;
  committed = snapshot();
  const defaultHint = "Runs while you are signed in, even with Jalantol closed. Needs the key saved above.";
  if (!el("host").value.trim() || !el("folder").value) {
    el("scheduleState").textContent = defaultHint;
    return;
  }
  try {
    const text = await invoke("sync_schedule", { options: options(), action: "status" });
    if (seq !== scheduleSeq) return;
    el("hourly").checked = true;
    committed = snapshot();
    if (el("viewLog")) el("viewLog").hidden = false;
    const last = text.split("\n").find(l => l.startsWith("Last sync:"));
    el("scheduleState").textContent = "Runs in the background while you are signed in. " + (last || "");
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
    if (el("trashList")) el("trashList").replaceChildren();
    if (el("trashActions")) el("trashActions").replaceChildren();
    await scheduleState();
  }
});
el("saveKey").onclick = () => task("Checking the key with the share…", async () => {
  keySeq++;
  const said = await invoke("save_sync_key", { host: el("host").value.trim(), key: el("key").value });
  el("key").value = "";
  el("keyState").textContent = said;
});
el("host").addEventListener("change", () => {
  keyState().catch(() => {});
  scheduleState().catch(() => {});
});
// The run reports its result through `watch`, also after leaving the page.
async function sync(dry) {
  watch();
  try { report(await invoke("run_sync", { options: options(), dry }), dry); }
  finally { shown = true; unwatch(); }
}
el("preview").onclick = () => task("Asking the share what would change…", () => sync(true));
el("run").onclick = () => task("Syncing… Large folders take a while.", () => sync(false));
el("stop").onclick = () => invoke("cancel_sync").catch(e => { el("message").textContent = String(e); });
el("hourly").onchange = () => task("", async () => {
  scheduleSeq++;
  const on = el("hourly").checked;
  try {
    const said = await invoke("sync_schedule", { options: options(), action: on ? "on" : "off" });
    if (on) committed = snapshot();
    if (el("viewLog")) el("viewLog").hidden = !on;
    el("scheduleState").textContent = on ? said.split("\n").slice(0, 2).join(" ") : "Not synced in the background.";
  } catch (e) {
    el("hourly").checked = !on;
    throw e;
  }
});
let committed = null;
function snapshot() {
  return { mode: mode(), delete: el("delete").checked, replace: el("replace").checked,
    maxChange: el("maxChange")?.value || "30", interval: el("interval")?.value || "1h" };
}
function restoreSnapshot(snap) {
  if (!snap) return;
  const radio = document.querySelector(`input[name=mode][value="${snap.mode}"]`);
  if (radio) radio.checked = true;
  el("delete").checked = snap.delete;
  el("replace").checked = snap.replace;
  if (el("maxChange")) el("maxChange").value = snap.maxChange;
  if (el("interval")) el("interval").value = snap.interval;
  ready();
}
function updateScheduleIfOn() {
  ready();
  if (!el("hourly").checked) { committed = snapshot(); return; }
  const prev = committed;
  task("Updating schedule…", async () => {
    try {
      const said = await invoke("sync_schedule", { options: options(), action: "on" });
      el("scheduleState").textContent = said.split("\n").slice(0, 2).join(" ");
      committed = snapshot();
    } catch (e) {
      restoreSnapshot(prev);
      throw e;
    }
  });
}
if (el("interval")) el("interval").onchange = updateScheduleIfOn;
if (el("maxChange")) el("maxChange").onchange = updateScheduleIfOn;
el("delete").onchange = updateScheduleIfOn;
el("replace").onchange = updateScheduleIfOn;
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
        btn.onclick = () => {
          if (!confirm(`Restore all ${count} deleted ${count === 1 ? "file" : "files"} from ${day}? Existing files in this folder will not be overwritten.`)) return;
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
document.querySelectorAll("input[name=mode]").forEach(r => r.onchange = updateScheduleIfOn);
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
    if (!Array.isArray(list)) return;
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
      opt.label = `${d.name} (${d.ip})${d.online ? "" : " · offline"}`;
      return opt;
    }));
  }).catch(() => {}).finally(() => { loadingDevices = false; });
}
if (el("host")) {
  el("host").addEventListener("focus", () => {
    if (el("tailscaleHosts") && !el("tailscaleHosts").children.length) loadTailscaleDevices();
  });
}
loadTailscaleDevices();
task("", refresh);
