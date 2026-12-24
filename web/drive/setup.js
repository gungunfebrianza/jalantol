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
    for(const k of ["source","restore"])el(k).value=state.config?.[k]||"";
    if(state.config && state.signedIn && !state.port && !state.notice && !location.search) await start();
  }
}
async function login(path) {
  if(!path)return;
  client=path;
  el("message").textContent="Approve Jalantol in your browser within five minutes…";
  await invoke("connect_google",{path});
  await inspect();
}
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
  const config={device:el("device").value.trim(),source:el("source").value,restore:el("restore").value,
    encrypt:el("encrypt").checked,peers:el("peers").value.split(",").map(s=>s.trim()).filter(Boolean)};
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
task("",()=>inspect(true));
