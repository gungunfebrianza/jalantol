"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
let busy = false, windows = false, filled = false;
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
  // Coming back after a restart needs the same key, or nobody could connect.
  el("resume").disabled = busy || !el("keep").checked;
  if (!el("keep").checked) el("resume").checked = false;
  el("start").disabled = busy || !el("folder").value;
  el("missing").textContent = el("folder").value ? "" : "To continue: choose a folder.";
}
const base = path => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
function firewall() {
  el("firewall").hidden = !(windows && el("tailscale").checked);
}
function show(state) {
  const share = state.running;
  windows = !!state.windows;
  el("status").textContent = state.locked ? "Locked" : share ? (share.tailscale ? "Sharing on Tailscale" : "Sharing on this computer")
    : state.starting ? "Starting…" : "Not sharing";
  el("locked").hidden = !state.locked;
  if (state.locked) {
    // Never keep the key in the page while locked.
    el("setup").hidden = el("running").hidden = true;
    el("url").value = el("key").value = "";
    el("key").type = "password";
    el("reveal").textContent = "Show";
    if (el("qrBox")) { el("qrBox").hidden = true; el("qr").innerHTML = ""; el("toggleQr")?.setAttribute("aria-expanded", "false"); }
    if (el("serviceNotice")) { el("serviceNotice").hidden = true; if (el("serviceNoticeText")) el("serviceNoticeText").textContent = ""; cliServiceName = null; }
    el("lockedStop").hidden = !share;
    el("lockedText").textContent = share
      ? `${base(share.folder)} is still shared. Unlock to see its address and key, or stop sharing now.`
      : "Unlock with this computer's sign-in to share a folder.";
    return;
  }
  el("setup").hidden = !!share;
  el("running").hidden = !share;
  firewall();
  if (el("shareStartup") && typeof state.startup === "boolean") el("shareStartup").checked = state.startup;
  if (!share) {
    if (el("qrBox")) { el("qrBox").hidden = true; el("qr").innerHTML = ""; el("toggleQr")?.setAttribute("aria-expanded", "false"); }
    if (state.notice) el("message").textContent = state.notice;
    return;
  }
  el("name").textContent = base(share.folder);
  el("mode").textContent = (share.write ? "Read and write" : "Read only") + " · " + share.folder;
  el("url").value = share.url;
  el("key").value = share.key;
  if (el("qrHint")) {
    el("qrHint").textContent = share.tailscale
      ? "Scan to open the address on your phone. Send the access key separately."
      : "Local preview address (127.0.0.1). Turn on Tailscale to open this from your phone.";
  }
  if (el("qrBox") && !el("qrBox").hidden && typeof window.qrSvg === "function") {
    const svg = window.qrSvg(share.url);
    el("qr").innerHTML = svg || "<small>Address is too long for a QR code. Use Copy instead.</small>";
  }
  el("keyHint").textContent = share.keep
    ? "Send the address and key separately. This share keeps its key when it restarts; on another computer, jalantol key save stores it for scheduled syncs."
    : "Send the address and key separately. A new key is made each time the share starts, so stopping it locks everyone out.";
  el("firewallRunning").hidden = !(windows && share.tailscale);
}
async function refresh() {
  const state = await invoke("share_status");
  if (!state.available) throw Error("Place the Jalantol agent executable next to the desktop app.");
  // Offer the last folder once, as soon as the page is unlocked.
  if (!filled && !state.locked) filled = true;
  else state.saved = null;
  if (state.saved && !state.running) {
    el("folder").value = state.saved.folder;
    el("write").checked = !!state.saved.write;
    el("tailscale").checked = !!state.saved.tailscale;
    el("keep").checked = !!state.saved.keep;
    el("resume").checked = !!state.saved.resume;
    ready();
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
  const path = await invoke("pick", { client: false, purpose: "share" });
  if (path) el("folder").value = path;
});
el("start").onclick = () => task("Starting the share…", async () => {
  const options = { folder: el("folder").value, write: el("write").checked, tailscale: el("tailscale").checked, keep: el("keep").checked, resume: el("resume").checked };
  await invoke("start_share", { options });
  await refresh();
});
el("stop").onclick = el("lockedStop").onclick = () => task("Letting open transfers finish…", async () => {
  await invoke("stop_share");
  await refresh();
});
el("unlock").onclick = () => task("Waiting for this computer's sign-in…", async () => {
  await invoke("unlock");
  await refresh();
  await checkCliServices();
});
el("tailscale").onchange = firewall;
el("keep").onchange = ready;
// Using this page counts as activity for the dashboard's inactivity lock.
let pinged = 0;
for (const type of ["pointerdown", "keydown"]) addEventListener(type, () => {
  if (Date.now() - pinged < 30000) return;
  pinged = Date.now();
  invoke("share_activity").catch(() => {});
}, { passive: true });
el("open").onclick = () => task("", () => invoke("open_share"));
el("copyUrl").onclick = () => copy("url");
el("copyKey").onclick = () => copy("key");
if (el("toggleQr")) {
  el("toggleQr").onclick = () => {
    const showQr = el("qrBox").hidden;
    el("qrBox").hidden = !showQr;
    el("toggleQr").setAttribute("aria-expanded", String(showQr));
    if (showQr && typeof window.qrSvg === "function") {
      const svg = window.qrSvg(el("url").value);
      el("qr").innerHTML = svg || "<small>Address is too long for a QR code. Use Copy instead.</small>";
    }
  };
}
if (el("shareStartup")) {
  el("shareStartup").onchange = () => task("", () => invoke("startup", { enable: el("shareStartup").checked }));
}
let cliServiceName = null;
async function checkCliServices() {
  if (!el("serviceNotice") || !el("locked").hidden) return;
  try {
    const list = await invoke("cli_services");
    const conflict = Array.isArray(list) && list.find(s => s.port === 7433);
    cliServiceName = conflict ? conflict.name : null;
    el("serviceNotice").hidden = !conflict;
    if (el("serviceNoticeText")) {
      el("serviceNoticeText").textContent = conflict
        ? `A CLI share service (${conflict.name}) is configured for ${conflict.folder} on port 7433.`
        : "";
    }
    if (el("stopCliService")) el("stopCliService").hidden = !conflict;
  } catch {
    el("serviceNotice").hidden = true;
  }
}
if (el("stopCliService")) {
  el("stopCliService").onclick = () => {
    if (!cliServiceName) return;
    const name = cliServiceName;
    if (!confirm(`Uninstall CLI service "${name}"? Its fixed access key will be removed and remote devices syncing from it will lose access.`)) return;
    task(`Removing CLI service ${name}…`, async () => {
      await invoke("stop_cli_service", { name });
      await checkCliServices();
    });
  };
}
el("reveal").onclick = () => {
  const hidden = el("key").type === "password";
  el("key").type = hidden ? "text" : "password";
  el("reveal").textContent = hidden ? "Hide" : "Show";
  el("reveal").setAttribute("aria-pressed", String(hidden));
};
// Notice a share that stopped on its own (folder removed, Tailscale down).
setInterval(() => { if (!busy && !document.hidden) refresh().catch(() => {}); }, 5000);
// The window may come back from the tray after the desktop locked: hide the
// key while away, and ask again the moment the page is seen, not 5 s later.
function away() {
  el("key").type = "password";
  el("reveal").textContent = "Show";
  el("reveal").setAttribute("aria-pressed", "false");
}
function back() { if (!busy) refresh().catch(() => {}); }
document.addEventListener("visibilitychange", () => document.hidden ? away() : back());
addEventListener("blur", away);
addEventListener("focus", back);
task("", async () => { await refresh(); await checkCliServices(); });
