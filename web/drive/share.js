"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
let busy = false, windows = false, filled = false, refreshing = false, lastNotice = "", asked = "", starting = false;
// The send window opens this page with a folder to share or a file to link.
const wanted = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname);
// The message as set, or as lang.js translated it: either one is still ours.
const still = (now, text) => now === text || now === (window.jtSay || (t => t))(text);
async function task(text, run) {
  if (busy) return;
  busy = true;
  document.querySelectorAll("button,input,select").forEach(b => b.disabled = true);
  el("message").textContent = text;
  try { await run(); if (still(el("message").textContent, text)) el("message").textContent = ""; }
  catch (e) { el("message").textContent = String(e); }
  finally {
    busy = false;
    document.querySelectorAll("button,input,select").forEach(b => b.disabled = false);
    ready();
  }
}
function ready() {
  // Coming back after a restart needs the same key, or nobody could connect.
  el("resume").disabled = busy || !el("keep").checked;
  if (!el("keep").checked) el("resume").checked = false;
  if (el("dropOnly") && el("write")) {
    const drop = el("dropOnly").checked;
    if (drop) {
      el("write").checked = true;
      if (el("autoStop")?.value === "once") el("autoStop").value = "";
    }
    el("askRow").hidden = !drop;
    el("write").disabled = busy || drop;
    const onceOpt = el("autoStop")?.querySelector('option[value="once"]');
    if (onceOpt) onceOpt.disabled = drop;
  }
  el("start").disabled = busy || !el("folder").value;
  el("missing").textContent = el("folder").value ? "" : "To continue: choose a folder.";
}
const base = path => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
function firewall() {
  el("firewall").hidden = !(windows && el("tailscale").checked);
}
let current = null;
function show(state) {
  const share = state.running;
  current = share || null;
  windows = !!state.windows;
  starting = !!state.starting;
  el("status").textContent = state.locked ? "Locked" : share ? (share.tailscale ? "Sharing on Tailscale" : "Sharing on this computer")
    : state.starting ? "Starting…" : "Not sharing";
  el("locked").hidden = !state.locked;
  if (state.locked) {
    // Never keep the key, local paths, or messages in the page while locked.
    window.jtSound?.cancelSpeech?.();
    el("setup").hidden = el("running").hidden = true;
    forget();
    if (el("folder")) el("folder").value = "";
    if (el("name")) el("name").textContent = "";
    if (el("mode")) el("mode").textContent = "";
    if (el("message")) el("message").textContent = "";
    if (el("qrBox")) { el("qrBox").hidden = true; el("qr").innerHTML = ""; el("toggleQr")?.setAttribute("aria-expanded", "false"); }
    if (el("shareStats")) { el("shareStats").hidden = true; el("shareStats").textContent = ""; }
    resetShareTelemetry();
    if (el("serviceNotice")) { el("serviceNotice").hidden = true; if (el("serviceNoticeText")) el("serviceNoticeText").textContent = ""; cliServiceName = null; }
    if (el("sharePresets")) { el("sharePresets").replaceChildren(); el("sharePresets").hidden = true; }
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
    hideKeyQr();
    el("url").value = el("key").value = "";
    el("key").type = "password";
    el("reveal").textContent = "Show";
    el("reveal").setAttribute("aria-pressed", "false");
    if (el("qrBox")) { el("qrBox").hidden = true; el("qr").innerHTML = ""; el("toggleQr")?.setAttribute("aria-expanded", "false"); }
    if (el("shareStats")) { el("shareStats").hidden = true; el("shareStats").textContent = ""; }
    resetShareTelemetry();
    if (state.notice && state.notice !== lastNotice) {
      lastNotice = state.notice;
      el("message").textContent = state.notice;
    } else if (!state.notice) {
      lastNotice = "";
    }
    return;
  }
  lastNotice = "";
  el("name").textContent = base(share.folder);
  const modeLabel = share.drop_only ? "Drop-only inbox" : share.write ? "Read and write" : "Read only";
  el("mode").dataset.access = share.drop_only ? "drop" : share.write ? "write" : "read";
  const extras = [
    share.once && "stops after 1 download",
    share.auto_stop && `stops after ${share.auto_stop}`,
    share.limit_mb_s && `limit ${share.limit_mb_s} MB/s`,
  ].filter(Boolean);
  el("mode").textContent = modeLabel + (extras.length ? " · " + extras.join(" · ") : "") + " · " + share.folder;
  desk(share);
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
  pollStats();
}
function fmtBytes(n) {
  n = Number(n) || 0;
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return (i ? n.toFixed(1) : String(n)) + " " + u[i];
}
function fmtCountdown(expiresAt) {
  const left = Math.max(0, Math.floor(expiresAt - Date.now() / 1000));
  if (left <= 0) return "stopping soon";
  if (left < 60) return "stops in <1m";
  if (left < 3600) return `stops in ${Math.ceil(left / 60)}m`;
  const h = Math.floor(left / 3600), m = Math.ceil((left % 3600) / 60);
  return m ? `stops in ${h}h ${m}m` : `stops in ${h}h`;
}
let shareRateSamples = [], lastShareBytes = null, lastShareAt = 0, lastShareUploads = null, pollingStats = false;
function resetShareTelemetry() {
  shareRateSamples = [];
  lastShareBytes = null;
  lastShareAt = 0;
  lastShareUploads = null;
  if (el("shareSpark")) el("shareSpark").hidden = true;
}
async function pollStats() {
  const pill = el("shareStats");
  if (!pill || pollingStats || el("running").hidden || !el("locked").hidden) return;
  pollingStats = true;
  try {
    const s = await invoke("share_stats");
    if (!s || el("running").hidden || !el("locked").hidden) { pill.hidden = true; resetShareTelemetry(); return; }
    const dl = Number(s.downloads) || 0, ul = Number(s.uploads) || 0;
    const totalBytes = (Number(s.bytes_sent) || 0) + (Number(s.bytes_received) || 0);
    const now = Date.now();
    if (lastShareUploads !== null && ul > lastShareUploads) {
      const diff = ul - lastShareUploads;
      window.jtSound?.play("complete", `${diff} new ${diff === 1 ? "file" : "files"} received on your Jalantol share.`);
    }
    lastShareUploads = ul;
    let speedNote = "";
    if (lastShareBytes !== null && now > lastShareAt) {
      const dt = (now - lastShareAt) / 1000;
      const mbps = Math.max(0, (totalBytes - lastShareBytes) / 1e6 / dt);
      shareRateSamples.push(mbps);
      if (shareRateSamples.length > 24) shareRateSamples.shift();
      if (shareRateSamples.some(v => v > 0.05)) {
        window.jtSparkline?.(el("shareSpark"), shareRateSamples);
        if (mbps >= 0.1) speedNote = `${mbps.toFixed(1)} MB/s`;
      }
    }
    lastShareBytes = totalBytes;
    lastShareAt = now;
    const isDrop = el("mode").dataset.access === "drop";
    const parts = [];
    if (!isDrop) {
      parts.push(`${dl} download${dl === 1 ? "" : "s"}${s.bytes_sent ? " (" + fmtBytes(s.bytes_sent) + ")" : ""}`);
    }
    if (isDrop || ul > 0 || el("mode").dataset.access !== "read") {
      parts.push(`${ul} upload${ul === 1 ? "" : "s"}${s.bytes_received ? " (" + fmtBytes(s.bytes_received) + ")" : ""}`);
    }
    if (speedNote) parts.push(speedNote);
    if (s.downloads_remaining != null) {
      const rem = Number(s.downloads_remaining) || 0;
      parts.push(`${rem} ${rem === 1 ? "download" : "downloads"} left`);
    } else if (s.once) {
      parts.push("1 download left");
    }
    if (s.expires_at) parts.push(fmtCountdown(s.expires_at));
    pill.textContent = "Live activity · " + parts.join(" · ");
    pill.hidden = false;
  } catch {
    pill.hidden = true;
  } finally {
    pollingStats = false;
  }
}
// Leaves no address, key or link in the page.
function forget() {
  for (const id of ["url", "key", "link", "newKey"]) el(id).value = "";
  asked = "";
  for (const id of ["qr", "linkQr", "keys", "log", "received", "offers", "alerts"]) el(id).replaceChildren();
  el("linkMade").hidden = el("keyMade").hidden = true;
  el("accessBox").open = false;
  away();
}
const tr = window.jtSay || (text => text);
const plain = text => { const e = make("span", text); e.translate = false; return e; };
const make = (tag, text) => { const e = document.createElement(tag); e.textContent = text; return e; };
const count = n => n + (n === 1 ? " file" : " files");
function size(n) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; }
  return (i && n < 100 ? n.toFixed(1) : Math.round(n)) + " " + units[i];
}
/* Offers, arrivals and warnings. Offers are redrawn only when they change, so
   a button never moves while it is pressed. */
function desk(share) {
  const { offers = [], received = [], alerts = [] } = share.desk || {};
  const ids = offers.map(o => o.id).join();
  if (ids !== asked) {
    asked = ids;
    el("offers").replaceChildren(...offers.map(o => {
      const box = make("div", ""), row = make("div", ""), names = make("p", o.names.join(", ") + (o.files > o.names.length ? " …" : ""));
      names.translate = false;
      box.className = "notice";
      row.className = "row";
      box.append(make("strong", o.from + " wants to send " + count(o.files) + " (" + size(o.bytes) + ")"),
        names, row);
      for (const [text, answer] of [["Accept", "accept"], ["Always from this device", "always"], ["Decline", "decline"]]) {
        const b = make("button", text);
        b.onclick = () => task("", async () => { await invoke("answer_offer", { id: o.id, answer }); await refresh(); });
        row.append(b);
      }
      return box;
    }));
  }
  el("alerts").hidden = !alerts.length;
  el("alerts").replaceChildren(...alerts.slice(0, 3).map(a => make("p", a)));
  el("receivedBox").hidden = !share.drop_only;
  el("received").replaceChildren(...(received.length
    ? received.slice(0, 8).map(f => { const li = make("li", ""); li.append(plain(f.path + " · " + size(f.bytes) + " · " + f.from)); return li; })
    : [make("li", "Nothing yet.")]));
}
const day = at => new Date(at * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
const may = { read: "read", drop: "send only", write: "read and write" };
const did = { open: "opened the share", download: "downloaded", part: "downloaded part of", preview: "looked at", upload: "sent", refused: "used a wrong key", offer: "asked to send", accepted: "was accepted", declined: "was declined" };
async function people() {
  const all = await invoke("access_list");
  const off = (text, name) => {
    const li = make("li", ""), b = make("button", "Turn off");
    li.append(plain(text), " ");
    b.setAttribute("aria-label", "Turn off " + name);
    b.onclick = () => task("", async () => { await invoke("access_revoke", { name }); await people(); });
    li.append(b);
    return li;
  };
  const rows = all.keys.map(k => off(k.name + " · " + (k.path ? tr("link to") + " " + k.path : tr(may[k.role] || k.role))
    + (k.left ? " · " + tr(k.left + (k.left === 1 ? " download left" : " downloads left")) : "")
    + (k.expired ? " · " + tr("expired") : k.expires ? " · " + tr("until") + " " + day(k.expires) : ""), k.name))
    .concat(all.trusted.map(t => off(t.name + " · " + tr("files accepted without asking"), t.name)));
  el("keys").replaceChildren(...(rows.length ? rows : [make("li", "No device keys yet. Everyone uses the key above.")]));
  const seen = [...all.log].sort((a, b) => b.at - a.at).slice(0, 20);
  el("log").replaceChildren(...(seen.length ? seen.map(e => make("li", day(e.at) + " · " + e.device + " " + tr(did[e.what] || e.what)
    + (e.path ? " " + e.path : ""))) : [make("li", tr("Nobody has used this share yet."))]));
}
async function refresh() {
  if (refreshing) return;
  refreshing = true;
  try {
    const state = await invoke("share_status");
    if (!state.available) throw Error("Place the Jalantol agent executable next to the desktop app.");
    // Offer the last folder once, as soon as the page is unlocked.
    if (!filled && !state.locked) filled = true;
    else state.saved = null;
    if (state.saved && !state.running) {
      el("folder").value = state.saved.folder;
      el("write").checked = !!state.saved.write;
      if (el("dropOnly")) el("dropOnly").checked = !!state.saved.drop_only;
      el("ask").checked = !!state.saved.ask;
      if (el("autoStop")) el("autoStop").value = state.saved.once ? "once" : (state.saved.auto_stop || "");
      if (el("shareLimit")) el("shareLimit").value = state.saved.limit_mb_s ? String(state.saved.limit_mb_s) : "0";
      el("tailscale").checked = !!state.saved.tailscale;
      el("keep").checked = !!state.saved.keep;
      el("resume").checked = !!state.saved.resume;
      ready();
    }
    if (!state.locked) want(state);
    show(state);
  } finally {
    refreshing = false;
  }
}
// Once: what the send window asked for.
function want(state) {
  const folder = wanted.get("folder"), link = wanted.get("link");
  wanted.delete("folder");
  wanted.delete("link");
  if (folder && !state.running) el("folder").value = folder;
  if (folder && state.running && folder !== state.running.folder) el("message").textContent = "Stop the current share to share another folder.";
  if (!link) return;
  el("linkFile").value = link;
  el("linkBox").open = true;
  if (state.running) return;
  el("folder").value = link.replace(/[\\/][^\\/]*$/, "") || "/";
  el("message").textContent = "Start sharing this file's folder, then make the link. The link opens only this file.";
}
async function copy(id) {
  const text = el(id).value, secret = id !== "url";
  try { await (secret ? invoke("copy_secret", { text }) : navigator.clipboard.writeText(text)); }
  catch {
    const field = el(id), type = field.type;
    field.type = "text";
    field.select();
    document.execCommand("copy");
    field.type = type;
  }
  el("message").textContent = secret ? "Copied. The clipboard is cleared after a minute." : "Address copied.";
}
el("choose").onclick = () => task("", async () => {
  const path = await invoke("pick", { client: false, purpose: "share" });
  if (path) el("folder").value = path;
});
el("start").onclick = () => task("Starting the share…", async () => {
  const options = { folder: el("folder").value, write: el("write").checked, tailscale: el("tailscale").checked, keep: el("keep").checked, resume: el("resume").checked };
  if (el("dropOnly")?.checked) { options.drop_only = true; options.ask = el("ask").checked; }
  const stopVal = el("autoStop")?.value || "";
  if (stopVal === "once" && !options.drop_only) options.once = true;
  else if (stopVal && stopVal !== "once") options.auto_stop = stopVal;
  const lim = Number(el("shareLimit")?.value || 0);
  if (lim > 0) options.limit_mb_s = lim;
  await invoke("start_share", { options });
  await refresh();
  await loadSharePresets();
});
el("stop").onclick = el("lockedStop").onclick = async () => {
  // Without a kept key, the next share has a new one: everybody is locked out.
  if (!current?.keep && !await jtAsk(tr("Stop sharing? The next share gets a new key, so every device that has this one loses access."))) return;
  task("Letting open transfers finish…", async () => {
    await invoke("stop_share");
    await refresh();
  });
};
el("unlock").onclick = () => task("Waiting for this computer's sign-in…", async () => {
  await invoke("unlock");
  await refresh();
  await checkCliServices();
  await loadSharePresets();
});
el("tailscale").onchange = firewall;
el("keep").onchange = ready;
if (el("dropOnly")) el("dropOnly").onchange = ready;
el("sendFiles").onclick = () => invoke("open_send_window", { paths: [] });
el("openFolder").onclick = () => task("", () => invoke("open_shared_folder"));
el("chooseLink").onclick = () => task("", async () => { const f = await invoke("pick_file"); if (f) el("linkFile").value = f; });
el("makeLink").onclick = () => task("", async () => {
  if (!el("linkFile").value) throw "Choose a file first.";
  el("link").value = await invoke("make_link", { file: el("linkFile").value, expires: el("linkFor").value, downloads: Number(el("linkCount").value) || null });
  el("linkQr").innerHTML = window.qrSvg?.(el("link").value, "QR code of the link") || "<small>Link is too long for a QR code. Use Copy instead.</small>";
  el("linkMade").hidden = false;
});
el("copyLink").onclick = () => copy("link");
el("accessBox").ontoggle = () => {
  if (el("accessBox").open) people().catch(e => (el("message").textContent = String(e)));
  else { el("newKey").value = ""; el("keyMade").hidden = true; }
};
el("addKey").onclick = () => task("", async () => {
  if (!el("keyName").value.trim()) throw "Give the key a name, such as the device it is for.";
  el("newKey").value = await invoke("access_add", { key: { name: el("keyName").value, role: el("keyRole").value, device: el("keyDevice").value, expires: el("keyFor").value } });
  el("keyMade").hidden = false;
  el("keyName").value = el("keyDevice").value = "";
  await people();
});
el("copyNew").onclick = () => copy("newKey");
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
if (el("copyInvite")) {
  el("copyInvite").onclick = async () => {
    const url = el("url").value.trim();
    if (!url) return;
    const isDrop = el("mode").dataset.access === "drop";
    const folderName = el("name").textContent.trim();
    const invite = isDrop
      ? `Drop files into "${folderName}" at ${url} — I'll send the access key in a separate message.`
      : `Open "${folderName}" at ${url} — I'll send the access key in a separate message.`;
    try { await navigator.clipboard.writeText(invite); }
    catch {
      const ta = document.createElement("textarea");
      ta.value = invite;
      ta.style.cssText = "position:fixed;opacity:0;pointer-events:none";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      ta.remove();
    }
    const localNote = /^https?:\/\/127\.0\.0\.1\b/i.test(url)
      ? " Note: 127.0.0.1 is local-only; turn on Tailscale to share this with another device."
      : "";
    el("message").textContent = "Invite message copied (access key is kept separate)." + localNote;
  };
}
if (el("copySync")) {
  el("copySync").onclick = async () => {
    const raw = el("url").value.trim().replace(/^https?:\/\//i, "").replace(/\/+$/, "");
    if (!raw) return;
    const isDrop = el("mode").dataset.access === "drop";
    const cmd = isDrop ? `jalantol send ${raw} ./file` : `jalantol sync ${raw} ./local-folder`;
    try { await navigator.clipboard.writeText(cmd); }
    catch {
      const ta = document.createElement("textarea");
      ta.value = cmd;
      ta.style.cssText = "position:fixed;opacity:0;pointer-events:none";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      ta.remove();
    }
    const localNote = raw.startsWith("127.0.0.1") ? " Note: 127.0.0.1 is local-only; turn on Tailscale to use this from another computer." : "";
    el("message").textContent = (isDrop ? "Send" : "Sync") + " command copied (access key is kept separate)." + localNote;
  };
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
if (window.__TAURI__?.webview?.getCurrentWebview) {
  trackUnlisten(window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(async e => {
    if (!el("locked").hidden || busy) return;
    // A folder dropped here is the one to share; anything else is to send.
    const canDrop = !el("setup").hidden;
    el("folder").style.outline = canDrop && (e.payload?.type === "over" || e.payload?.type === "enter") ? "2px dashed var(--accent)" : "";
    const paths = e.payload?.paths || [];
    if (e.payload?.type !== "drop" || !paths.length) return;
    const send = () => invoke("open_send_window", { paths });
    if (!canDrop || paths.length > 1) return send();
    try {
      const folder = await invoke("check_folder", { path: paths[0] });
      el("folder").value = folder;
      ready();
      el("message").textContent = "Folder selected from drag and drop.";
    } catch {
      send();
    }
  }));
}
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
let keyQrTimer = null;
function hideKeyQr() {
  clearTimeout(keyQrTimer);
  keyQrTimer = null;
  if (el("keyQrBox")) el("keyQrBox").hidden = true;
  if (el("keyQr")) el("keyQr").innerHTML = "";
  el("toggleKeyQr")?.setAttribute("aria-expanded", "false");
}
if (el("toggleKeyQr")) {
  el("toggleKeyQr").onclick = () => {
    const showQr = el("keyQrBox").hidden;
    if (!showQr) { hideKeyQr(); return; }
    const val = el("key").value && el("url").value.replace(/\/$/, "") + "/#k=" + el("key").value;
    if (!val || !el("locked").hidden) return;
    el("keyQrBox").hidden = false;
    el("toggleKeyQr").setAttribute("aria-expanded", "true");
    if (typeof window.qrSvg === "function") {
      const svg = window.qrSvg(val, "QR code that opens this share with its key");
      el("keyQr").innerHTML = svg || "<small>Key is too long for a QR code. Use Copy instead.</small>";
    }
    clearTimeout(keyQrTimer);
    keyQrTimer = setTimeout(hideKeyQr, 30000);
  };
}
if (el("shareStartup")) {
  el("shareStartup").onchange = () => task("", () => invoke("startup", { enable: el("shareStartup").checked }));
}
if (el("shareRecipes")) {
  const recipes = {
    send:  { tailscale: true, write: false, dropOnly: false, autoStop: "2h", keep: false, resume: false, msg: "Preset: 2-hour read-only share over Tailscale." },
    inbox: { tailscale: true, write: true,  dropOnly: true,  autoStop: "",   keep: false, resume: false, msg: "Preset: Drop-only inbox — others can upload files without seeing existing ones." },
    sync:  { tailscale: true, write: true,  dropOnly: false, autoStop: "",   keep: true,  resume: true,  msg: "Preset: Persistent read/write share with a saved key for scheduled sync." },
  };
  el("shareRecipes").addEventListener("click", e => {
    const btn = e.target.closest?.("button[data-recipe]");
    if (!btn || busy) return;
    const r = recipes[btn.dataset.recipe];
    if (!r) return;
    el("tailscale").checked = r.tailscale;
    el("write").checked = r.write;
    if (el("dropOnly")) el("dropOnly").checked = r.dropOnly;
    if (el("autoStop")) el("autoStop").value = r.autoStop;
    el("keep").checked = r.keep;
    el("resume").checked = r.resume;
    el("shareRecipes").querySelectorAll("button").forEach(b => b.classList.toggle("active", b === btn));
    firewall();
    ready();
    el("message").textContent = r.msg;
  });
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
  el("stopCliService").onclick = async () => {
    if (!cliServiceName) return;
    const name = cliServiceName;
    if (!await jtAsk(tr(`Uninstall CLI service "${name}"? Its fixed access key will be removed and remote devices syncing from it will lose access.`))) return;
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
// Notice a share that stopped on its own (folder removed, Tailscale down),
// and sample live transfer stats every 2 s while a share is actively visible.
const refreshTimer = setInterval(() => {
  if (!busy && !document.hidden && el("locked").hidden && (!el("running").hidden || starting)) {
    refresh().catch(() => {});
  }
}, 3000);
const statsTimer = setInterval(() => {
  if (!busy && !document.hidden && !el("running").hidden && el("locked").hidden) pollStats().catch(() => {});
}, 2000);
// The window may come back from the tray after the desktop locked: hide the
// key while away, and ask again the moment the page is seen, not 5 s later.
function away() {
  el("key").type = "password";
  el("reveal").textContent = "Show";
  el("reveal").setAttribute("aria-pressed", "false");
  hideKeyQr();
}
function back() { if (!busy) refresh().catch(() => {}); }
document.addEventListener("visibilitychange", () => document.hidden ? away() : back());
addEventListener("blur", away);
addEventListener("focus", back);
addEventListener("pagehide", () => {
  disposed = true;
  away();
  clearInterval(refreshTimer);
  clearInterval(statsTimer);
  while (unlisteners.length) {
    try { unlisteners.pop()(); } catch {}
  }
});
async function loadSharePresets() {
  const bar = el("sharePresets");
  if (!bar || !el("locked").hidden) return;
  const list = await invoke("share_presets").catch(() => []);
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
    pick.textContent = base(p.folder || "");
    pick.onclick = () => {
      el("folder").value = p.folder || "";
      el("write").checked = !!p.write;
      if (el("dropOnly")) el("dropOnly").checked = !!p.drop_only;
      if (el("autoStop")) el("autoStop").value = p.once ? "once" : (p.auto_stop || "");
      if (el("shareLimit")) el("shareLimit").value = p.limit_mb_s ? String(p.limit_mb_s) : "0";
      el("tailscale").checked = !!p.tailscale;
      el("keep").checked = !!p.keep;
      el("resume").checked = !!p.resume;
      firewall();
      ready();
    };
    const del = document.createElement("button");
    del.type = "button";
    del.className = "preset-del";
    del.title = "Remove preset";
    del.setAttribute("aria-label", "Remove preset " + base(p.folder || ""));
    del.textContent = "×";
    del.onclick = async () => {
      try { await invoke("delete_share_preset", { folder: p.folder }); }
      catch (e) { el("message").textContent = String(e); return; }
      loadSharePresets();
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
invoke("desktop_summary").then(paintNavBadges).catch(() => {});
trackUnlisten(window.__TAURI__?.event?.listen?.("jalantol:status", ({ payload }) => {
  paintNavBadges(payload);
  if (payload?.locked) {
    away();
    for (const id of ["key", "url", "folder"]) { if (el(id)) el(id).value = ""; }
    for (const id of ["name", "mode", "shareStats", "missing", "message"]) { if (el(id)) el(id).textContent = ""; }
    if (el("shareStats")) el("shareStats").hidden = true;
    if (el("qr")) el("qr").replaceChildren();
    if (el("sharePresets")) { el("sharePresets").replaceChildren(); el("sharePresets").hidden = true; }
    if (el("setup")) el("setup").hidden = true;
    if (el("running")) el("running").hidden = true;
    if (el("locked")) el("locked").hidden = false;
    if (!busy) refresh().catch(() => {});
    return;
  }
  if (!busy && !document.hidden) refresh().catch(() => {});
}));
task("", async () => { await refresh(); await checkCliServices(); await loadSharePresets(); });
