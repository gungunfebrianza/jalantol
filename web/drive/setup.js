"use strict";
const el = id => document.getElementById(id);
const invoke = window.__TAURI__.core.invoke;
let busy = false, client = "", state;
async function task(text, run) {
  if (busy) return;
  busy=true;
  document.querySelectorAll("button,input").forEach(b=>b.disabled=true);
  el("message").textContent=text;
  try {await run();el("message").textContent="";}
  catch(e){el("message").textContent=String(e);}
  finally {busy=false;document.querySelectorAll("button,input").forEach(b=>b.disabled=false);ready();}
}
// "Open dashboard" stays off until everything it needs is there.
function ready() {
  const missing = [
    !state?.signedIn && "connect Google Drive",
    !el("device").value.trim() && "name this device",
    !el("source").value && "choose a backup source",
    !el("restore").value && "choose a restore destination",
  ].filter(Boolean);
  el("start").disabled = busy || missing.length > 0;
  el("kitSnapshot").disabled = busy || !el("kitSnapshot").value;
  el("runKit").disabled = busy || !el("kitSnapshot").value || !el("kitInto").value;
  el("missing").textContent = missing.length ? "To continue: " + missing.join(", ") + "." : "";
}
el("device").oninput = ready;
async function inspect(initial=false) {
  state=await invoke("diagnostics");
  el("status").textContent=state.port ? "Connected · 127.0.0.1:"+state.port : state.signedIn ? "Sign-in saved" : "Setup required";
  el("checks").textContent=["Agent executable · "+(state.available?"Found":"Missing"),"OS credential file · "+(state.signedIn?"Found":"Not connected"),"Automatic restarts · "+state.restarts,state.notice].join("\n");
  el("setup").hidden=!!state.port;
  el("running").hidden=!state.port;
  el("agentStatus").textContent=state.locked?"Dashboard locked. Reopen with your operating system keyring.":"The agent is running on port "+state.port+".";
  el("verified").hidden=!state.signedIn;
  el("drop").hidden=state.signedIn;
  el("hint").hidden=state.signedIn;
  el("startup").checked=el("launch").checked=state.startup;
  if(initial){
    el("device").value=state.config?.device||state.device;
    el("encrypt").checked=!!state.config?.encrypt;
    el("peers").value=(state.config?.peers||[]).join(", ");
    el("tlsDir").value=state.config?.tls_dir||"";
    el("individualKeys").checked=!!state.config?.individual_keys;
    for(const k of ["source","restore"])el(k).value=state.config?.[k]||"";
    if(state.config && state.signedIn && !state.port && !state.notice && !location.search) await start();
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
// The vault recovery code, after local sign-in. It is shown, never stored.
async function showCode(){
  el("vault").hidden=false;
  el("code").textContent=await invoke("recovery_code");
}
el("revealCode").onclick=()=>task("Authenticate to show the recovery code…",showCode);
el("showCode").onclick=()=>task("Authenticate to show the recovery code…",showCode);
el("codeSaved").onclick=()=>{el("code").textContent="";el("vault").hidden=true;};
async function keyStatus(){
  el("keyStatus").textContent=await invoke("keys_status").catch(e=>String(e));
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
      if(!confirm(why.replace(/\.? ?(Add --replace|Check it in your password manager, or add --replace).*$/,".")+"\n\nStore this key anyway?"))return;
      done=await invoke("store_key",payload(true));
    }
    el(id).value="";
    if(name==="pair")el("pairPeer").value="";
    el("message").textContent=done;
    await keyStatus();
  });
el("forgetPair").onclick=()=>task("Authenticate to remove the pairing key…",async()=>{
  const peer=el("pairPeer").value.trim();
  const label=peer?"the stored pairing key for "+peer:"the stored shared pairing key";
  if(!confirm("Remove "+label+" from this computer?"))return;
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
el("chooseKit").onclick=()=>task("",async()=>{
  const path=await invoke("pick",{client:false,purpose:"kit"});
  if(path){kitPath=path;el("kit").value=path;}
});
// Kits the lost computer kept on Drive ("Keep a recovery kit on Drive").
async function fetchKit(device){
  kitPath=await invoke("fetch_drive_kit",{device});
  el("kit").value=kitPath;
  el("kitResult").textContent="Downloaded the newest kit of "+device+" from Drive. Select Show snapshots.";
}
el("driveKit").onclick=()=>task("Looking for recovery kits on Drive…",async()=>{
  const kits=await invoke("drive_kits");
  const list=el("kitDevice");
  if(!kits.length){list.hidden=true;throw Error("No recovery kits on Drive. Turn on \"Keep a recovery kit on Drive\" in the dashboard, or choose a .jtkit file.");}
  list.replaceChildren(...kits.map(k=>{
    const o=document.createElement("option");
    o.value=k.device;
    o.textContent=k.device+" · "+new Date(k.at).toLocaleString();
    return o;
  }));
  list.hidden=kits.length<2;
  if(kits.length===1)await fetchKit(kits[0].device);
  else el("kitResult").textContent="Choose the computer to restore from.";
});
el("kitDevice").onchange=()=>task("Downloading the recovery kit…",()=>fetchKit(el("kitDevice").value));
el("chooseKitInto").onclick=()=>task("",async()=>{
  const path=await invoke("pick",{client:false,purpose:"kit_out"});
  if(path)el("kitInto").value=path;
});
const day=t=>new Date(t*1000).toLocaleString();
el("readKit").onclick=()=>task("Opening the recovery kit…",async()=>{
  if(!kitPath)throw Error("Choose a recovery kit first.");
  const summary=await invoke("kit_summary",{kit:kitPath,recovery:el("kitRecovery").value});
  const pick=el("kitSnapshot");
  pick.replaceChildren(...summary.snapshots.map(x=>{
    const o=document.createElement("option");
    o.value=x.snapshot;
    o.textContent="#"+x.snapshot+" · "+day(x.at)+" · "+x.dest+(x.source?"/"+x.source:"")+" · "+x.files+" files";
    return o;
  }));
  if(!summary.snapshots.length)throw Error("This kit has no snapshots.");
  el("kitResult").textContent="Kit from "+summary.device+", exported "+day(summary.exported)+".";
});
el("runKit").onclick=()=>task("Restoring and verifying every file. Large snapshots can take a while…",async()=>{
  const snapshot=+el("kitSnapshot").value;
  if(!kitPath||!snapshot||!el("kitInto").value)throw Error("Open a kit, choose a snapshot and a folder first.");
  // Progress and a way out while it runs: everything else stays disabled.
  const stop=el("cancelKit");
  stop.hidden=false;stop.disabled=false;
  const timer=setInterval(async()=>{
    el("kitProgress").textContent=await invoke("restore_progress").catch(()=>"");
  },1000);
  try{
    const r=await invoke("restore_from_kit",{kit:kitPath,into:el("kitInto").value,snapshot,
      recovery:el("kitRecovery").value,backup:el("kitBackup").value});
    el("kitResult").textContent=r.summary+" · "+r.folder;
  }finally{
    clearInterval(timer);
    stop.hidden=true;
    el("kitProgress").textContent="";
    el("kitBackup").value="";
  }
});
el("cancelKit").onclick=async()=>{
  el("cancelKit").disabled=true;
  await invoke("cancel_restore").catch(e=>{el("message").textContent=String(e);});
};
el("sign").onclick=el("change").onclick=()=>task("Select your Desktop OAuth client…",async()=>login(await invoke("pick",{client:true})));
window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(({payload})=>{
  el("drop").classList.toggle("active",payload.type==="over"||payload.type==="enter");
  if(!state?.port && payload.type==="drop") task("Checking file…",()=>login(payload.paths[0]));
});
for(const k of ["source","restore"]) el(k==="source"?"chooseSource":"chooseRestore").onclick=()=>task("",async()=>{
  const path=await invoke("pick",{client:false,purpose:k});
  if(path)el(k).value=path;
});
async function start(){
  const tlsDir=el("tlsDir").value.trim();
  const config={device:el("device").value.trim(),source:el("source").value,restore:el("restore").value,
    encrypt:el("encrypt").checked,peers:el("peers").value.split(",").map(s=>s.trim()).filter(Boolean),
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
el("open").onclick=()=>task("Checking keyring…",async()=>{await invoke("unlock");location.replace("index.html");});
el("recheck").onclick=()=>task("Checking…",()=>inspect());
for(const id of ["startup","launch"])el(id).onchange=()=>task("",async()=>{
  try{await invoke("startup",{enable:el(id).checked});}finally{await inspect();}
});
task("",async()=>{await inspect(true);await keyStatus();});
