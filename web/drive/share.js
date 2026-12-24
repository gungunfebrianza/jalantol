"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
let busy = false;
async function task(text, run) {
  if (busy) return;
  busy = true;
  document.querySelectorAll("button,input").forEach(b => b.disabled = true);
  el("message").textContent = text;
  try { await run(); el("message").textContent = ""; }
  catch (e) { el("message").textContent = String(e); }
  finally {
    busy = false;
    document.querySelectorAll("button,input").forEach(b => b.disabled = false);
    ready();
  }
}
function ready() {
  el("start").disabled = busy || !el("folder").value;
  el("missing").textContent = el("folder").value ? "" : "To continue: choose a folder.";
}
const base = path => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
function show(state) {
  const share = state.running;
  el("setup").hidden = !!share;
  el("running").hidden = !share;
  el("status").textContent = share ? (share.tailscale ? "Sharing on Tailscale" : "Sharing on this computer")
    : state.starting ? "Starting…" : "Not sharing";
  if (!share) {
    if (state.notice) el("message").textContent = state.notice;
    return;
  }
  el("name").textContent = base(share.folder);
  el("mode").textContent = (share.write ? "Read and write" : "Read only") + " · " + share.folder;
  el("url").value = share.url;
  el("key").value = share.key;
}
async function refresh(initial = false) {
  const state = await invoke("share_status");
  if (!state.available) throw Error("Place the Jalantol agent executable next to the desktop app.");
  if (initial && state.saved && !state.running) {
    el("folder").value = state.saved.folder;
    el("write").checked = !!state.saved.write;
    el("tailscale").checked = !!state.saved.tailscale;
  }
  show(state);
}
async function copy(id) {
  const text = el(id).value;
  try { await navigator.clipboard.writeText(text); }
  catch {
    const field = el(id), type = field.type;
    field.type = "text";
    field.select();
    document.execCommand("copy");
    field.type = type;
  }
  el("message").textContent = (id === "url" ? "Address" : "Access key") + " copied.";
}
el("choose").onclick = () => task("", async () => {
  const path = await invoke("pick", { client: false });
  if (path) el("folder").value = path;
});
el("start").onclick = () => task("Starting the share…", async () => {
  const options = { folder: el("folder").value, write: el("write").checked, tailscale: el("tailscale").checked };
  await invoke("start_share", { options });
  await refresh();
});
el("stop").onclick = () => task("Letting open transfers finish…", async () => {
  await invoke("stop_share");
  await refresh();
});
el("open").onclick = () => task("", () => invoke("open_share"));
el("copyUrl").onclick = () => copy("url");
el("copyKey").onclick = () => copy("key");
el("reveal").onclick = () => {
  const hidden = el("key").type === "password";
  el("key").type = hidden ? "text" : "password";
  el("reveal").textContent = hidden ? "Hide" : "Show";
  el("reveal").setAttribute("aria-pressed", String(hidden));
};
// Notice a share that stopped on its own (folder removed, Tailscale down).
setInterval(() => { if (!busy && !document.hidden) refresh().catch(() => {}); }, 5000);
task("", () => refresh(true));
