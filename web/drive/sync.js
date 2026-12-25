"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
let busy = false, watching = null;
async function task(text, run) {
  if (busy) return;
  busy = true;
  // Stop stays usable while a sync runs.
  document.querySelectorAll("button:not(#stop),input").forEach(b => b.disabled = true);
  el("message").textContent = text;
  try { await run(); el("message").textContent = ""; }
  catch (e) { el("message").textContent = String(e); }
  finally {
    busy = false;
    document.querySelectorAll("button,input").forEach(b => b.disabled = false);
    ready();
  }
}
const mode = () => document.querySelector("input[name=mode]:checked").value;
function options() {
  return { host: el("host").value.trim(), folder: el("folder").value, mode: mode(),
    delete: mode() === "two-way" && el("delete").checked, replace: mode() !== "two-way" && el("replace").checked };
}
function ready() {
  const twoWay = mode() === "two-way";
  el("deleteRow").hidden = !twoWay;
  el("replaceRow").hidden = twoWay;
  const missing = !el("host").value.trim() ? "To continue: enter the share's address."
    : !el("folder").value ? "To continue: choose a folder here." : "";
  el("missing").textContent = missing;
  for (const id of ["preview", "run", "hourly"]) el(id).disabled = busy || !!missing;
  el("saveKey").disabled = busy || !el("host").value.trim() || !el("key").value;
}
function show(title, result) {
  el("result").hidden = false;
  el("resultTitle").textContent = title;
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
  const title = dry ? "What a sync would do" : result.ok ? "Synced" : conflicts ? (conflicts === 1 ? "1 conflict to choose" : `${conflicts} conflicts to choose`) : "The sync did not finish";
  show(title, result);
  el("status").textContent = dry ? "Preview" : result.ok ? "In sync" : conflicts ? "Needs a choice" : "Sync failed";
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
async function keyState() {
  const host = el("host").value.trim();
  if (!host) { el("keyState").textContent = ""; return; }
  el("keyState").textContent = await invoke("sync_key_status", { host }).catch(e => String(e));
}
let shown = false;
async function refresh() {
  const state = await invoke("sync_status");
  if (!state.available) throw Error("Place the Jalantol agent executable next to the desktop app.");
  el("locked").hidden = !state.locked;
  el("setup").hidden = el("result").hidden = state.locked;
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
    await scheduleState();
    await keyState();
  }
  if (el("status").textContent.startsWith("Checking")) el("status").textContent = "Ready";
}
async function scheduleState() {
  if (!el("host").value.trim() || !el("folder").value) return;
  try {
    const text = await invoke("sync_schedule", { options: options(), action: "status" });
    el("hourly").checked = true;
    const last = text.split("\n").find(l => l.startsWith("Last sync:"));
    el("scheduleState").textContent = "Runs every hour while you are signed in. " + (last || "");
  } catch {
    el("hourly").checked = false;
  }
}
el("choose").onclick = () => task("", async () => {
  const path = await invoke("pick", { client: false, purpose: "sync" });
  if (path) el("folder").value = path;
});
el("saveKey").onclick = () => task("Checking the key with the share…", async () => {
  const said = await invoke("save_sync_key", { host: el("host").value.trim(), key: el("key").value });
  el("key").value = "";
  el("keyState").textContent = said;
});
el("host").addEventListener("change", () => keyState().catch(() => {}));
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
  const on = el("hourly").checked;
  try {
    const said = await invoke("sync_schedule", { options: options(), action: on ? "on" : "off" });
    el("scheduleState").textContent = on ? said.split("\n").slice(0, 2).join(" ") : "Not synced in the background.";
  } catch (e) {
    el("hourly").checked = !on;
    throw e;
  }
});
el("unlock").onclick = () => task("Waiting for this computer's sign-in…", async () => {
  await invoke("unlock");
  await refresh();
});
for (const id of ["host", "key"]) el(id).addEventListener("input", ready);
document.querySelectorAll("input[name=mode]").forEach(r => r.onchange = ready);
// Using this page counts as activity for the inactivity lock, as on Share.
let pinged = 0;
for (const type of ["pointerdown", "keydown"]) addEventListener(type, () => {
  if (Date.now() - pinged < 30000) return;
  pinged = Date.now();
  invoke("share_activity").catch(() => {});
}, { passive: true });
addEventListener("focus", () => { if (!busy) refresh().catch(() => {}); });
task("", refresh);
