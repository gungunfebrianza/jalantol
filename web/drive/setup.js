"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
const tr = window.jtSay || (text => text);
let busy = false, client = "", state;
async function task(text, run) {
  if (busy) return;
  busy=true;
  document.querySelectorAll("button,input,select").forEach(b=>b.disabled=true);
  el("message").textContent=text;
  // lang.js may have translated the message meanwhile; it is still this one.
  try {await run();const now=el("message").textContent;if(now===text||now===tr(text))el("message").textContent="";}
  catch(e){
    el("message").textContent=String(e);
    // The message is below a long form.
    el("message").scrollIntoView?.({block:"nearest"});
  }
  finally {busy=false;document.querySelectorAll("button,input,select").forEach(b=>b.disabled=false);ready();}
}
// "Open dashboard" stays off until everything it needs is there.
function fmtBytes(n) {
  let v = Number(n || 0), i = 0;
  while (v >= 1000 && i < 5) { v /= 1000; i++; }
  return (i ? v.toFixed(1) : String(v)) + " " + ["B", "KB", "MB", "GB", "TB", "PB"][i];
}
function checkFolderWarnings() {
  const warn = el("folderWarn");
  if (!warn) return false;
  const src = el("source").value, dst = el("restore").value;
  const norm = s => s.toLowerCase().replaceAll("\\", "/").replace(/\/+$/, "");
  const notes = [];
  let blocking = false;
  if (src && dst) {
    const ns = norm(src), nd = norm(dst);
    if (ns === nd || ns.startsWith(nd + "/") || nd.startsWith(ns + "/")) {
      notes.push("Backup source and restore destination must be separate folders (not the same or inside each other).");
      blocking = true;
    }
  }
  const cloudRe = /(?:^|\/)(onedrive|dropbox|google drive|icloud drive|mobile documents)(?:\/|$)/i;
  if (src && cloudRe.test(norm(src))) {
    notes.push("Note: your backup source appears to be inside a cloud-synced folder (OneDrive/Dropbox/iCloud). On-demand placeholder files may wake cloud downloads during scans.");
  }
  warn.textContent = notes.join(" ");
  warn.hidden = !notes.length;
  return blocking;
}
function ready() {
  const folderConflict = checkFolderWarnings();
  const missing = [
    !state?.signedIn && "connect Google Drive",
    !el("device").value.trim() && "name this device",
    !el("source").value && "choose a backup source",
    !el("restore").value && "choose a restore destination",
    folderConflict && "choose two separate folders",
  ].filter(Boolean);
  const step1Done = !!state?.signedIn;
  const step2Done = !!el("device").value.trim() && !!el("source").value && !!el("restore").value && !folderConflict;
  if (el("step1")) { el("step1").textContent = step1Done ? "✓" : "1"; el("step1").classList.toggle("done", step1Done); }
  if (el("step2")) { el("step2").textContent = step2Done ? "✓" : "2"; el("step2").classList.toggle("done", step2Done); }
  el("start").disabled = busy || missing.length > 0;
  el("kitSnapshot").disabled = busy || !el("kitSnapshot").value;
  el("runKit").disabled = busy || !el("kitSnapshot").value || !el("kitInto").value;
  el("missing").textContent = missing.length ? "To continue: " + missing.join(", ") + "." : "";
}
el("device").oninput = ready;
async function inspect(initial=false) {
  state=await invoke("diagnostics");
  el("status").textContent=state.port ? "Connected · 127.0.0.1:"+state.port : state.signedIn ? "Sign-in saved" : "Setup required";
  el("checks").replaceChildren(...["Agent executable · "+(state.available?"Found":"Missing"),"OS credential file · "+(state.signedIn?"Found":"Not connected"),"Automatic restarts · "+state.restarts,state.notice].filter(Boolean).map(t=>{
    const line=document.createElement("span");line.className="check-line";line.textContent=t;return line;
  }));
  // Why the backup is not running, before anything else on the page.
  const down=!!state.config&&state.signedIn&&!state.port&&!state.locked&&!!state.notice;
  el("problem").replaceChildren(...(down?["Your backup is not running.",state.notice,"Jalantol keeps trying."].map(t=>{
    const line=document.createElement("span");line.textContent=t+" ";return line;
  }):[]));
  el("problem").hidden=!down;
  el("setup").hidden=!!state.port || !!state.locked;
  el("running").hidden=!state.port && !state.locked;
  if (el("fromKit")) el("fromKit").hidden = !!state.locked;
  if (el("fromDrive")) el("fromDrive").hidden = !!state.locked;
  if (state.locked) {
    hideSecrets(true);
    client = "";
    if (el("vault")) el("vault").hidden = true;
    for (const id of ["device","source","restore","peers","tlsDir","pairPeer","kit","kitInto","kitPath","driveDevice","driveBefore","driveInto"]) {
      if (el(id)) el(id).value = "";
    }
    if (el("resumeKit")) el("resumeKit").hidden = true;
    if (el("resumeDriveRestore")) el("resumeDriveRestore").hidden = true;
    lastRestoreFolder = "";
    lastDriveRestoreFolder = "";
    if (el("kitSnapshot")) el("kitSnapshot").replaceChildren();
    if (el("kitDevice")) { el("kitDevice").replaceChildren(); el("kitDevice").hidden = true; }
    if (el("driveTimelineOut")) { el("driveTimelineOut").textContent = ""; el("driveTimelineOut").hidden = true; }
    for (const id of ["kitResult","kitProgress","driveProgress","folderWarn","missing","restoreFree","kitIntoFree","driveRestoreResult","keyStatus","checks","message"]) {
      if (el(id)) el(id).textContent = "";
    }
    for (const id of ["folderWarn","restoreFree","kitIntoFree"]) {
      if (el(id)) el(id).hidden = true;
    }
    kitPath = "";
  } else if (!state.available) {
    el("message").textContent = "Agent executable is missing. Place the Jalantol executable next to the desktop app.";
  }
  el("agentStatus").textContent=state.locked?"Dashboard locked. Reopen with your operating system keyring.":"The agent is running on port "+state.port+".";
  el("verified").hidden=!state.signedIn;
  el("drop").hidden=state.signedIn;
  el("hint").hidden=state.signedIn;
  el("startup").checked=el("launch").checked=state.startup;
  if(initial){
    el("device").value=state.config?.device||state.device;
    el("encrypt").checked=!!state.config?.encrypt;
    el("hideNames").checked=!!state.config?.hide_names;
    el("peers").value=(state.config?.peers||[]).join(", ");
    el("tlsDir").value=state.config?.tls_dir||"";
    el("individualKeys").checked=!!state.config?.individual_keys;
    for(const k of ["source","restore"])el(k).value=state.config?.[k]||"";
    if(state.config && state.signedIn && !state.port && !state.starting && !state.notice && !location.search) {
      try{await start();}
      // The reason goes to the top of the page; the app tries again by itself.
      catch{await inspect();el("message").textContent="";}
    }
  }
}
async function login(path) {
  if(!path)return;
  client=path;
  el("message").textContent="Approve Jalantol in your browser within five minutes…";
  const result=await invoke("connect_google",{path});
  await inspect();
  // The first sign-in made this computer's vault key: ask to write its code down.
  if(result?.first)el("vault").hidden=false;
}
// The vault recovery code, after local sign-in. It is shown, never stored,
// and cleared automatically after 2 minutes or when the window loses focus.
let codeTimer = null;
function clearCode(){
  clearTimeout(codeTimer);
  codeTimer = null;
  el("code").textContent = "";
  if(el("copyCode")) el("copyCode").hidden = true;
}
async function showCode(){
  el("vault").hidden=false;
  el("code").textContent=await invoke("recovery_code");
  if(el("copyCode")) el("copyCode").hidden = !el("code").textContent;
  clearTimeout(codeTimer);
  codeTimer = setTimeout(clearCode, 120000);
}
if(el("copyCode")) el("copyCode").onclick=async()=>{
  const text=el("code").textContent;
  if(!text)return;
  try{await navigator.clipboard.writeText(text);el("message").textContent="Vault recovery code copied. Store it offline and clear your clipboard after pasting.";}
  catch{el("message").textContent="Could not access clipboard. Write the code down from the box above.";}
};
el("revealCode").onclick=()=>task("Authenticate to show the recovery code…",showCode);
el("showCode").onclick=()=>task("Authenticate to show the recovery code…",showCode);
let genMaskTimer = null;
function hideSecrets(clearValues = false){
  clearCode();
  clearTimeout(genMaskTimer);
  genMaskTimer = null;
  for(const id of ["backupKey","recoveryKey","pairKey","kitRecovery","kitBackup","driveBackup"]){
    const f=el(id);
    if(!f) continue;
    f.type="password";
    if(clearValues) f.value="";
  }
}
el("codeSaved").onclick=()=>{clearCode();el("vault").hidden=true;};
addEventListener("blur", () => hideSecrets(false));
document.addEventListener("visibilitychange", () => { if (document.hidden) hideSecrets(false); });
async function keyStatus(){
  const text = await invoke("keys_status").catch(e=>String(e));
  if (state?.locked) return;
  el("keyStatus").textContent = text;
}
async function updateDiskFree(folderPath, badgeId) {
  const badge = el(badgeId);
  if (!badge) return;
  if (!folderPath) { badge.textContent = ""; badge.hidden = true; return; }
  const free = await invoke("disk_free", { path: folderPath }).catch(() => null);
  if (state?.locked || free == null) { badge.textContent = ""; badge.hidden = true; return; }
  badge.textContent = "Available disk space here: " + fmtBytes(free);
  badge.hidden = false;
}
function generateHexKey(){
  const bytes=new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return Array.from(bytes,b=>b.toString(16).padStart(2,"0")).join("");
}
for(const [genBtn,inputId,label] of [["genBackup","backupKey","backup key"],["genRecovery","recoveryKey","recovery key"],["genPair","pairKey","pairing key"]]){
  if(el(genBtn)) el(genBtn).onclick=async()=>{
    const key=generateHexKey();
    const field=el(inputId);
    field.value=key;
    field.type="text";
    clearTimeout(genMaskTimer);
    genMaskTimer=setTimeout(()=>hideSecrets(false),60000);
    let copied=false;
    try{await navigator.clipboard.writeText(key);copied=true;}catch{}
    el("message").textContent=copied
      ? "Generated a fresh 256-bit "+label+" and copied it to your clipboard. Save it in your password manager, then click Store."
      : "Generated a fresh 256-bit "+label+". Copy it from the field above and save it in your password manager before clicking Store.";
  };
}
for(const [name,id,btn] of [["backup","backupKey","storeBackup"],["recovery","recoveryKey","storeRecovery"],["pair","pairKey","storePair"]])
  el(btn).onclick=()=>task("Authenticate to store the key…",async()=>{
    const value=el(id).value;
    const peer=name==="pair"?el("pairPeer").value.trim():"";
    const payload=replace=>{
      const args={name,value,replace};
      if(peer)args.peer=peer;
      return args;
    };
    let done;
    try{done=await invoke("store_key",payload(false));}
    catch(e){
      // A different stored key, or not the key this computer's backups use.
      const why=String(e);
      if(!why.includes("--replace"))throw e;
      if(!await jtAsk(tr(why.replace(/\.? ?(Add --replace|Check it in your password manager, or add --replace).*$/,"."))+"\n\n"+tr("Store this key anyway?")))return;
      done=await invoke("store_key",payload(true));
    }
    clearTimeout(genMaskTimer);
    genMaskTimer = null;
    el(id).value="";
    el(id).type="password";
    if(name==="pair")el("pairPeer").value="";
    el("message").textContent=done;
    await keyStatus();
  });
el("forgetPair").onclick=()=>task("Authenticate to remove the pairing key…",async()=>{
  const peer=el("pairPeer").value.trim();
  const label=peer?"the stored pairing key for "+peer:"the stored shared pairing key";
  if(!await jtAsk(tr("Remove "+label+" from this computer?")))return;
  const done=await invoke("forget_key",peer?{name:"pair",peer}:{name:"pair"});
  el("pairKey").value="";
  el("pairPeer").value="";
  el("message").textContent=done;
  await keyStatus();
});
el("chooseTlsDir").onclick=()=>task("",async()=>{
  const path=await invoke("pick",{client:false,purpose:"tls_dir"});
  if(path)el("tlsDir").value=path;
});
el("clearTlsDir").onclick=()=>{el("tlsDir").value="";};
// Restoring from a recovery kit on a new computer.
let kitPath="";
let lastRestoreFolder = "";
function clearResumeFolder() {
  lastRestoreFolder = "";
  if (el("resumeKit")) el("resumeKit").hidden = true;
}
el("chooseKit").onclick=()=>task("",async()=>{
  const path=await invoke("pick",{client:false,purpose:"kit"});
  if(path){kitPath=path;el("kit").value=path;el("kitSnapshot")?.replaceChildren();clearResumeFolder();}
});
// Kits the lost computer kept on Drive ("Keep a recovery kit on Drive").
async function fetchKit(device){
  const nextKit=await invoke("fetch_drive_kit",{device});
  clearResumeFolder();
  el("kitSnapshot")?.replaceChildren();
  kitPath=nextKit;
  el("kit").value=kitPath;
  el("kitResult").textContent="Downloaded the newest kit of "+device+" from Drive. Select Show snapshots.";
}
el("driveKit").onclick=()=>task("Looking for recovery kits on Drive…",async()=>{
  const kits=await invoke("drive_kits");
  const list=el("kitDevice");
  if(!kits.length){list.hidden=true;throw Error("No recovery kits on Drive. Turn on \"Keep a recovery kit on Drive\" in the dashboard, or choose a .jtkit file.");}
  const opts = kits.map(k=>{
    const o=document.createElement("option");
    o.value=k.device;
    o.textContent=k.device+" · "+new Date(k.at).toLocaleString();
    return o;
  });
  if(kits.length>=2){
    const ph=document.createElement("option");
    ph.value="";
    ph.textContent="Choose a computer…";
    ph.disabled=true;
    ph.selected=true;
    opts.unshift(ph);
  }
  list.replaceChildren(...opts);
  list.hidden=kits.length<2;
  if(kits.length===1)await fetchKit(kits[0].device);
  else el("kitResult").textContent="Choose the computer to restore from.";
});
el("kitDevice").onchange=()=>{ if(!el("kitDevice").value) return; task("Downloading the recovery kit…",()=>fetchKit(el("kitDevice").value)); };
el("chooseKitInto").onclick=()=>task("",async()=>{
  const path=await invoke("pick",{client:false,purpose:"kit_out"});
  if(path){el("kitInto").value=path;clearResumeFolder();updateDiskFree(path,"kitIntoFree");}
});
el("kitSnapshot")?.addEventListener("change", clearResumeFolder);
el("kitPath")?.addEventListener("input", clearResumeFolder);
const day=t=>new Date(t*1000).toLocaleString();
el("readKit").onclick=()=>task("Opening the recovery kit…",async()=>{
  if(!kitPath)throw Error("Choose a recovery kit first.");
  clearResumeFolder();
  const summary=await invoke("kit_summary",{kit:kitPath,recovery:el("kitRecovery").value});
  const pick=el("kitSnapshot");
  pick.replaceChildren(...summary.snapshots.map(x=>{
    const o=document.createElement("option");
    o.value=x.snapshot;
    const sz = x.bytes != null ? " · " + fmtBytes(x.bytes) : "";
    o.textContent="#"+x.snapshot+" · "+day(x.at)+" · "+x.dest+(x.source?"/"+x.source:"")+" · "+x.files+" files"+sz;
    return o;
  }));
  if(!summary.snapshots.length)throw Error("This kit has no snapshots.");
  el("kitResult").textContent="Kit from "+summary.device+", exported "+day(summary.exported)+".";
});
async function executeKitRestore(resumeFolder = null) {
  const snapshot=+el("kitSnapshot").value;
  if(!kitPath||!snapshot||!el("kitInto").value)throw Error("Open a kit, choose a snapshot and a folder first.");
  // Progress and a way out while it runs: everything else stays disabled.
  const stop=el("cancelKit");
  stop.hidden=false;stop.disabled=false;
  let active = true, pollBusy = false;
  const timer=activeRestoreTimer=setInterval(async()=>{
    if(pollBusy || document.hidden || !active) return;
    pollBusy = true;
    try {
      const p=await invoke("restore_progress").catch(()=>"");
      if(active) el("kitProgress").textContent=p;
    } finally { pollBusy = false; }
  },1000);
  try{
    const onePath = el("kitPath")?.value?.trim() || "";
    const kitArgs = {kit:kitPath,into:el("kitInto").value,snapshot,
      recovery:el("kitRecovery").value,backup:el("kitBackup").value};
    if (onePath) kitArgs.path = onePath;
    if (resumeFolder) kitArgs.resumeFolder = resumeFolder;
    const r=await invoke("restore_from_kit",kitArgs);
    lastRestoreFolder = "";
    if (el("resumeKit")) el("resumeKit").hidden = true;
    el("kitResult").textContent=r.summary+" · "+r.folder;
  }catch(err){
    const m = String(err).match(/are in (.+)\.$/);
    if (m && m[1]) {
      lastRestoreFolder = m[1];
      if (el("resumeKit")) el("resumeKit").hidden = false;
      el("kitResult").textContent = "Partial files kept in " + m[1] + ". Re-enter any keys not stored in your vault, then select Resume.";
    }
    throw err;
  }finally{
    active = false;
    clearInterval(timer);
    if (activeRestoreTimer === timer) activeRestoreTimer = null;
    stop.hidden=true;
    el("kitProgress").textContent="";
    el("kitRecovery").value="";
    el("kitBackup").value="";
  }
}
el("runKit").onclick=()=>task("Restoring and verifying every file. Large snapshots can take a while…",()=>executeKitRestore(null));
if (el("resumeKit")) {
  el("resumeKit").onclick=()=>task("Resuming interrupted restore (skipping verified files)…",()=>executeKitRestore(lastRestoreFolder||null));
}
el("cancelKit").onclick=async()=>{
  el("cancelKit").disabled=true;
  await invoke("cancel_restore").catch(e=>{el("message").textContent=String(e);});
};
el("hideNames").onchange=()=>{if(el("hideNames").checked)el("encrypt").checked=true;};
el("encrypt").onchange=()=>{if(!el("encrypt").checked)el("hideNames").checked=false;};
el("sendFiles").onclick=()=>invoke("open_send_window",{paths:[]});
el("sign").onclick=el("change").onclick=()=>task("Select your Desktop OAuth client…",async()=>login(await invoke("pick",{client:true})));
if (el("quickReconnect")) {
  el("quickReconnect").onclick=()=>task("Opening Google sign-in in your browser…",async()=>{
    await invoke("reconnect_google");
    await inspect();
    el("message").textContent="Google Drive reconnected.";
  });
}
if (el("copyReport")) {
  el("copyReport").onclick=async()=>{
    const d = await invoke("diagnostics").catch(()=>state);
    const lines = [
      "Jalantol Desktop Diagnostics (redacted)",
      "Status: " + (d?.port ? "Connected on port " + d.port : d?.signedIn ? "Sign-in saved" : "Not connected"),
      "Agent executable: " + (d?.available ? "Found" : "Missing"),
      "Restarts: " + (d?.restarts ?? 0),
      d?.notice ? "Notice: " + d.notice : "",
      "",
      "Recent log:",
      ...((d?.log || []).slice(-80)),
    ].filter(s => s !== undefined);
    try {
      await navigator.clipboard.writeText(lines.join("\n"));
      el("message").textContent = "Copied redacted support report to clipboard.";
    } catch {
      el("message").textContent = "Could not access clipboard.";
    }
  };
}
let activeRestoreTimer = null, lastDriveRestoreFolder = "";
// A restore goes on while the app is locked. Unlocking then stays on this page,
// where its progress, Stop and result are, instead of opening the dashboard.
let lockedRestore = false;
function restoreLocked() {
  lockedRestore = true;
  el("running").hidden = false;
  el("agentStatus").textContent = "Jalantol is locked. The restore goes on. Unlock to follow or stop it.";
  el("open").textContent = "Unlock";
  el("open").disabled = false;
}
async function unlockRestore() {
  el("open").disabled = true;
  el("message").textContent = "Waiting for this computer's sign-in…";
  try { await invoke("unlock"); }
  catch (e) { el("message").textContent = String(e); return; }
  finally { el("open").disabled = false; }
  lockedRestore = false;
  el("message").textContent = "";
  el("open").textContent = "Open dashboard →";
  el("open").disabled = busy;
  el("agentStatus").textContent = state?.port ? "The agent is running on port " + state.port + "." : "";
  el("running").hidden = !state?.port;
  el("setup").hidden = !!state?.port;
  el("fromKit").hidden = el("fromDrive").hidden = false;
}
if (el("testBackup")) {
  el("testBackup").onclick = () => task("Checking backup key against this computer's backups…", async () => {
    const res = await invoke("test_backup_key", { key: el("backupKey")?.value || "" });
    el("message").textContent = res;
  });
}
if (el("compactCatalog")) {
  el("compactCatalog").onclick = () => task("Pausing agent, compacting & verifying catalog…", async () => {
    const dev = state?.config?.device || el("device")?.value?.trim() || state?.device || "";
    const res = await invoke("compact_catalog", { device: dev });
    el("message").textContent = res || "Catalog compacted.";
    await inspect();
  });
}
function clearDriveResume() {
  lastDriveRestoreFolder = "";
  if (el("resumeDriveRestore")) el("resumeDriveRestore").hidden = true;
}
if (el("chooseDriveInto")) {
  el("chooseDriveInto").onclick = () => task("", async () => {
    const path = await invoke("pick", { client: false, purpose: "kit_out" });
    if (path) {
      el("driveInto").value = path;
      clearDriveResume();
    }
  });
}
el("driveDevice")?.addEventListener("input", clearDriveResume);
el("driveBefore")?.addEventListener("input", clearDriveResume);
if (el("driveTimelineBtn")) {
  el("driveTimelineBtn").onclick = () => task("Scanning Google Drive backup runs…", async () => {
    if (!state?.signedIn) throw Error("Connect Google Drive in step 1 first.");
    const dev = el("driveDevice")?.value?.trim() || state?.config?.device || "";
    if (!dev) throw Error("Enter the backed-up computer's device name first.");
    const text = await invoke("drive_timeline", { device: dev });
    if (el("driveTimelineOut")) {
      el("driveTimelineOut").textContent = text || "No runs found.";
      el("driveTimelineOut").hidden = false;
    }
  });
}
async function executeDriveRestore(resumeFolder = null) {
  if (!state?.signedIn) throw Error("Connect Google Drive in step 1 first.");
  const dev = el("driveDevice")?.value?.trim() || "";
  const into = el("driveInto")?.value || "";
  if (!dev || !into) throw Error("Enter the device name and choose a destination folder first.");
  const stop = el("cancelDriveRestore");
  if (stop) { stop.hidden = false; stop.disabled = false; }
  let active = true, pollBusy = false;
  const timer = activeRestoreTimer = setInterval(async () => {
    if (pollBusy || document.hidden || !active) return;
    pollBusy = true;
    try {
      const p = await invoke("restore_progress").catch(() => "");
      if (active && el("driveProgress")) el("driveProgress").textContent = p;
    } finally { pollBusy = false; }
  }, 1000);
  try {
    const before = el("driveBefore")?.value?.trim() || "";
    const driveArgs = { device: dev, into, backup: el("driveBackup")?.value || "" };
    if (before) driveArgs.before = before;
    if (resumeFolder) driveArgs.resumeFolder = resumeFolder;
    const r = await invoke("restore_from_drive", driveArgs);
    clearDriveResume();
    if (el("driveRestoreResult")) el("driveRestoreResult").textContent = r.summary + " · " + r.folder;
  } catch (err) {
    const m = String(err).match(/are in (.+)\.$/);
    if (m && m[1]) {
      lastDriveRestoreFolder = m[1];
      if (el("resumeDriveRestore")) el("resumeDriveRestore").hidden = false;
      if (el("driveRestoreResult")) el("driveRestoreResult").textContent = "Partial files kept in " + m[1] + ". Re-enter your backup key if encrypted, then select Resume.";
    }
    throw err;
  } finally {
    active = false;
    clearInterval(timer);
    if (activeRestoreTimer === timer) activeRestoreTimer = null;
    if (stop) stop.hidden = true;
    if (el("driveProgress")) el("driveProgress").textContent = "";
    if (el("driveBackup")) el("driveBackup").value = "";
  }
}
if (el("cancelDriveRestore")) {
  el("cancelDriveRestore").onclick = async () => {
    el("cancelDriveRestore").disabled = true;
    await invoke("cancel_restore").catch(e => { el("message").textContent = String(e); });
  };
}
if (el("runDriveRestore")) el("runDriveRestore").onclick = () => task("Restoring files directly from Google Drive…", () => executeDriveRestore(null));
if (el("resumeDriveRestore")) el("resumeDriveRestore").onclick = () => task("Resuming direct Drive restore…", () => executeDriveRestore(lastDriveRestoreFolder || null));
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
addEventListener("pagehide", () => {
  disposed = true;
  clearInterval(activeRestoreTimer);
  activeRestoreTimer = null;
  hideSecrets(true);
  while (unlisteners.length) {
    try { unlisteners.pop()(); } catch {}
  }
});
trackUnlisten(window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(({payload})=>{
  const acceptOAuth = !state?.port && !state?.signedIn && !state?.locked;
  el("drop").classList.toggle("active",acceptOAuth && (payload.type==="over"||payload.type==="enter"));
  if(payload.type!=="drop" || !payload.paths?.length) return;
  // The sign-in file is expected only before Drive is connected.
  if(acceptOAuth && /\.json$/i.test(payload.paths[0])) task("Checking file…",()=>login(payload.paths[0]));
  else if(!state?.locked) invoke("open_send_window",{paths:payload.paths});
}));
for(const k of ["source","restore"]) el(k==="source"?"chooseSource":"chooseRestore").onclick=()=>task("",async()=>{
  const path=await invoke("pick",{client:false,purpose:k});
  if(path){
    el(k).value=path;
    if(k==="restore") updateDiskFree(path,"restoreFree");
  }
});
async function start(){
  const tlsDir=el("tlsDir").value.trim();
  const config={device:el("device").value.trim(),source:el("source").value,restore:el("restore").value,
    encrypt:el("encrypt").checked,hide_names:el("encrypt").checked&&el("hideNames").checked,peers:el("peers").value.split(",").map(s=>s.trim()).filter(Boolean),
    tls_dir:tlsDir||null,individual_keys:el("individualKeys").checked};
  if(!state.signedIn) throw Error("Connect Google Drive first.");
  if(!config.source||!config.restore)throw Error("Choose a source and a separate restore folder.");
  const norm=s=>s.toLowerCase().replaceAll("\\","/").replace(/\/+$/,"");
  if(client && norm(client).startsWith(norm(config.source)+"/"))throw Error("Move your OAuth file outside the backup source first.");
  el("message").textContent="Unlocking the OS vault and checking Google Drive…";
  await invoke("start_drive",{config});
  location.replace("index.html");
}
el("start").onclick=()=>task("",start);
el("open").onclick=()=>lockedRestore?unlockRestore():task("Checking keyring…",async()=>{await invoke("unlock");location.replace("index.html");});
el("recheck").onclick=()=>task("Checking…",()=>inspect());
for(const id of ["startup","launch"])el(id).onchange=()=>task("",async()=>{
  try{await invoke("startup",{enable:el(id).checked});}finally{await inspect();}
});
document.addEventListener("click", e => {
  const a = e.target.closest?.('a[href^="https://console.cloud.google.com"],a[href^="https://drive.google.com"]');
  if (!a) return;
  e.preventDefault();
  invoke("open_external", { url: a.href }).catch(err => { el("message").textContent = String(err); });
});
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
let wasRunning=null;
trackUnlisten(window.__TAURI__?.event?.listen?.("jalantol:status", ({ payload }) => {
  paintNavBadges(payload);
  // The app started the backup by itself, or lost it.
  if (payload && !payload.locked && wasRunning !== payload.drive_running) {
    wasRunning = payload.drive_running;
    if (!busy && state) inspect().catch(() => {});
  }
  if (payload?.locked) {
    hideSecrets(true);
    if (el("setup")) el("setup").hidden = true;
    if (el("fromKit")) el("fromKit").hidden = true;
    if (el("fromDrive")) el("fromDrive").hidden = true;
    for (const id of ["kitProgress","driveProgress","kitResult","driveRestoreResult","folderWarn","missing"]) { if (el(id)) el(id).textContent = ""; }
    if (activeRestoreTimer) restoreLocked();
    else if (!busy && !lockedRestore) inspect().catch(() => {});
  }
}));
task("",async()=>{await inspect(true);await keyStatus();});
