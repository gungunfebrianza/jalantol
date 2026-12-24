"use strict";
// The desktop bridge never puts the agent's owner key in a web page or URL.
if (nativeDrive) {
  $("owner").value = "desktop";
  $("login").dispatchEvent(new Event("submit", {cancelable:true}));
  const setup = document.createElement("button");
  setup.textContent = "Desktop settings";
  setup.className = "action";
  setup.onclick = () => location.assign("setup.html?settings");
  $("reset").before(setup);
}

let inventory = null, analyzing = false, storageError = "", storageView = "Largest", groupBy = "Folder";
let storagePage = 0, selectedGroup = "", lastScan = 0;
let cachedAnalysis, cachedView, inventoryVersion = 0;
// Analysis of 100k rows is cached per inventory and dropped with the tab.
function dropStorageCache(){
  cachedAnalysis=cachedView=undefined;
  if(!analyzing)inventory=null;
}
const storageLimit = 100000;
const modelFile = f => /\.(ckpt|safetensors|gguf|pt|pth|onnx)$/i.test(f.path);
const folderOf = f => f.path.includes("/") ? f.path.slice(0,f.path.lastIndexOf("/")) : "(root)";
const groupName = f => groupBy === "Device" ? f.device : groupBy === "Type" ?
  (f.path.split("/").pop().match(/\.([a-z0-9]{1,12})$/i)?.[1] || "other").toUpperCase() : f.device+" / "+f.dest+" / "+folderOf(f);
const storageButton = (op,text,attr="") => '<button type="button" class="outline tiny" data-storage="'+op+'" '+attr+'>'+esc(text)+'</button>';

async function analyzeStorage() {
  if(analyzing)return;
  analyzing=true;
  lastScan=Date.now();
  storageError="";
  const entries=[], issues=[];
  if(tab==="Storage")render();
  try{
    for(const d of devices){
      if(d.offline || d.info?.readonly){issues.push(d.device+" unavailable");continue;}
      let after=0;
      try {
        while(entries.length<storageLimit){
          const {items}=await api("inventory",{device:d.device,after});
          for(const item of items)entries.push({...item,device:d.device,index:entries.length});
          if(items.length<400)break;
          const next=items[items.length-1].id;
          if(next<=after)throw Error("Inventory cursor stalled");
          after=next;
        }
      }catch(e){issues.push(d.device+" · "+e.message);}
    }
    if(entries.length>=storageLimit)issues.push("Partial analysis · first 100,000 paths");
    inventory=tab==="Storage"?entries:null;
    inventoryVersion++;
    storageError=issues.join(" · ");
    storagePage=0;
  }finally{
    analyzing=false;
    if(tab==="Storage")render();
  }
}

function storageStats(files,p){
  const hashes=new Map(), remotes=new Set(), checkpoints=new Map();
  let logical=0, unique=0, redundant=0;
  const cutoff=Date.now()/1000-p.archive_days*86400;
  for(const f of files){
    logical+=f.size;
    if(!hashes.has(f.hash))hashes.set(f.hash,[]);
    const hits=hashes.get(f.hash);
    if(!remotes.has(f.remote)){
      if(hits.length)redundant+=f.size;
      remotes.add(f.remote);unique+=f.size;
    }
    hits.push(f);
    if(modelFile(f)){
      const key=JSON.stringify([f.device,f.dest,folderOf(f)]);
      if(!checkpoints.has(key))checkpoints.set(key,[]);
      checkpoints.get(key).push(f);
    }
  }
  const protectedModels=new Set();
  for(const group of checkpoints.values()){
    group.sort((a,b)=>b.modified-a.modified||b.id-a.id);
    group.filter(f=>!f.archived && !/-of-|(^|\/)baper-/i.test(f.path)).slice(0,p.keep_models).forEach(f=>protectedModels.add(f));
    // A sharded model cannot safely be retired one piece at a time.
    group.filter(f=>/-of-/i.test(f.path)).forEach(f=>protectedModels.add(f));
  }
  const eligible=f=>f.latest!==false && !f.archived && f.modified>0 && f.modified<cutoff && !protectedModels.has(f)
    && !/(^|\/)baper-|\.bapsnap$/i.test(f.path);
  return {logical,unique,redundant,hashes,eligible,protectedModels};
}

// Split on the longer axis, balancing total area on each side.
function rectangles(items,x=0,y=0,w=100,h=100){
  if(!items.length)return [];
  if(items.length===1)return [{...items[0],x,y,w,h}];
  const total=items.reduce((n,i)=>n+i.size,0);
  let cut=0,part=0;
  while(cut<items.length-1 && part<total/2)part+=items[cut++].size;
  const ratio=part/total;
  const a=items.slice(0,cut),b=items.slice(cut);
  return w*2>h ? [...rectangles(a,x,y,w*ratio,h),...rectangles(b,x+w*ratio,y,w*(1-ratio),h)]
    : [...rectangles(a,x,y,w,h*ratio),...rectangles(b,x,y+h*ratio,w,h*(1-ratio))];
}
function storageAnalysis(p){
  const key=[inventoryVersion,groupBy,p.keep_models,p.archive_days].join("/");
  if(cachedAnalysis?.files===inventory && cachedAnalysis.key===key)return cachedAnalysis;
  // Sort positions, not copies of 100k rows.
  const order=Uint32Array.from(inventory.keys()).sort((a,b)=>inventory[b].size-inventory[a].size);
  const grouped=new Map(), byKey=new Map();
  for(const f of inventory){
    const name=groupName(f);
    grouped.set(name,(grouped.get(name)||0)+f.size);
    if(f.key!=null)byKey.set(String(f.key),f);
  }
  const groups=Array.from(grouped,([name,size])=>({name,size})).filter(g=>g.size).sort((a,b)=>b.size-a.size);
  const s=storageStats(inventory,p);
  let localBytes=0;
  for(const f of inventory)if(f.device===overview.devices[0] && s.eligible(f))localBytes+=f.size;
  cachedView=undefined;
  return cachedAnalysis={files:inventory,key,order,groups,byKey,localBytes,s};
}
function storageFiltered(a,p){
  const key=[a.key,storageView,selectedGroup,Math.floor(Date.now()/3.6e6)].join("\0");
  if(cachedView?.analysis===a && cachedView.key===key)return cachedView.rows;
  const {s,order}=a, now=Date.now()/1000, rows=[];
  for(const i of order){
    const f=inventory[i];
    if(selectedGroup && groupName(f)!==selectedGroup)continue;
    if(storageView==="Duplicates" && !(s.hashes.get(f.hash).length>1))continue;
    if(storageView==="Older files" && !(f.modified>0 && now-f.modified>=p.archive_days*86400))continue;
    if(storageView==="Checkpoints" && !modelFile(f))continue;
    if(storageView==="Review" && !s.eligible(f))continue;
    if(storageView==="Archived" && !f.archived)continue;
    rows.push(f);
  }
  cachedView={analysis:a,key,rows};
  return rows;
}
function storagePanel(){
  if(!analyzing && Date.now()-lastScan>15*60*1000)queueMicrotask(analyzeStorage);
  const controls='<div class="st-row"><h3>Storage manager</h3>'+storageButton("analyze",analyzing?"Analyzing…":"Analyze storage",analyzing?"disabled":"")+storageButton("policy","Retention settings")+'</div>';
  if(!inventory?.length)return '<section class="entry st">'+controls+'<p>'+esc(storageError|| (analyzing?"Reading verified catalogs…":"No verified files yet. Start with a small upload."))+'</p></section>';
  const p=prefs(), analysis=storageAnalysis(p);
  const {s,groups,localBytes}=analysis;
  const show=groups.slice(0,11);
  if(groups.length>11)show.push({name:"Other groups",size:groups.slice(11).reduce((n,g)=>n+g.size,0),other:true});
  const map=rectangles(show).map(({name,size,x,y,w,h,other},i)=>
    '<button type="button" title="'+esc(name+' · '+bytes(size))+'" data-storage="group" data-group="'+esc(name)+'" style="left:'+x+'%;top:'+y+'%;width:'+w+'%;height:'+h+'%;background:var(--tile'+(i%6)+')" '+(other?"disabled":"")+'><span>'+esc(name)+'<br>'+bytes(size)+'</span></button>').join("");
  const chip=(kind,name,on)=>storageButton(kind,name,'data-name="'+esc(name)+'" aria-pressed="'+on+'"');
  const stat=(title,n)=>'<div><small>'+title+'</small><strong>'+bytes(n)+'</strong></div>';
  const views=["Largest","Duplicates","Older files","Checkpoints","Review","Archived"];
  const filtered=storageFiltered(analysis,p);
  const pages=Math.max(1,Math.ceil(filtered.length/15));
  storagePage=Math.min(Math.max(0,storagePage),pages-1);
  const rows=filtered.slice(storagePage*15,storagePage*15+15).map(f=>{
    // Actions resolve the file by its stable key, so a rescan cannot retarget a click.
    // Without a key (older agent) the per-file actions stay disabled.
    const hits=s.hashes.get(f.hash), attr=f.key==null?"disabled":"";
    return '<div class="st-file"'+(f.key==null?"":' data-key="'+esc(f.key)+'"')+'><div class="grow"><strong>'+esc(f.path)+'</strong><small>'+esc(f.device+" / "+f.dest)+" · "+bytes(f.size)+" · "+(f.modified?date(f.modified):"Date unavailable")+
      (f.alias?" · Shared object":"")+(s.protectedModels.has(f)?" · Protected checkpoint":"")+(f.archived?" · Local copy archived":"")+
      '</small></div><div class="tools">'+(hits.length>1?storageButton("compare","Compare "+hits.length,attr):"")+
      storageButton("recover","Restore",attr)+(f.device===overview.devices[0] && s.eligible(f)?storageButton("archive","Review archive",attr):"")+'</div></div>';
  }).join("");
  return '<section class="entry st">'+controls+'<small>'+esc(storageError|| (inventory.length+" latest verified paths · "+new Date(lastScan).toLocaleTimeString()))+'</small>'+
    '<div class="st-stats">'+stat("Logical size",s.logical)+stat("Shared references save",s.logical-s.unique)+stat("Duplicate objects",s.redundant)+stat("Local archive candidates",localBytes)+'</div>'+
    '<div class="st-row"><h3>Usage by '+groupBy.toLowerCase()+'</h3>'+["Folder","Device","Type"].map(n=>chip("groupBy",n,n===groupBy)).join("")+'</div>'+
    (map?'<div class="st-map">'+map+'</div>':"")+
    '<small>Latest managed paths by original size. Google quota also includes history, encryption and other services.</small>'+
    '<div class="st-row">'+views.map(n=>chip("view",n,n===storageView)).join("")+'</div>'+
    '<p>'+filtered.length+' paths '+(selectedGroup?storageButton("clear","× "+selectedGroup):"")+'</p>'+
    '<small>Review after '+p.archive_days+' days without modification. Keep the latest '+p.keep_models+' checkpoints per folder and all model shards. Review runs automatically. Moving files to trash requires confirmation on their source computer.</small>'+
    '<div class="st-files">'+(rows||'<p>No files in this view.</p>')+'</div>'+
    (pages>1?'<div class="st-row">'+storageButton("prev","Previous",storagePage?"":"disabled")+'<span>Page '+(storagePage+1)+' / '+pages+'</span>'+storageButton("next","Next",storagePage+1<pages?"":"disabled")+'</div>':"")+'</section>';
}
async function compareCopies(f){
  const items=inventory.filter(x=>x.hash===f.hash).slice(0,20);
  modal("Compare matching files",'<small>Same SHA-256 · '+esc(f.hash)+'</small><div class="st-compare">'+items.map((x,i)=>
    '<article><div id="sample'+i+'"></div><strong>'+esc(x.path)+'</strong><small>'+esc(x.device+" / "+x.dest)+' · '+bytes(x.size)+'</small><small>'+date(x.finished)+' · '+(x.remote===f.remote?"Same Drive object":"Separate Drive object")+'</small></article>').join("")+'</div><small>Up to 20 copies. Thumbnails require matching local images up to 512 KiB.</small>',"Done",async()=>{});
  for(const [i,x] of items.entries()){
    if(!/\.(png|jpe?g|webp)$/i.test(x.path) || x.size>524288)continue;
    const target=$("sample"+i);
    if(!target)break;
    try{
      const {src}=await api("thumb",{device:x.device,id:x.id});
      const img=new Image();img.alt=x.path;img.src=src;target.replaceChildren(img);
    }catch{target.textContent="Preview unavailable";}
  }
}
$("rows").addEventListener("click",run(async e=>{
  const b=e.target.closest("[data-storage]");
  if(!b)return;
  const {storage:op,name,group}=b.dataset;
  const fileKey=b.closest(".st-file")?.dataset.key;
  const f=fileKey==null?undefined:cachedAnalysis?.files===inventory?cachedAnalysis.byKey.get(fileKey):undefined;
  if(op==="analyze")return analyzeStorage();
  if(op==="policy")return settings();
  if(["compare","recover","archive"].includes(op) && !f)
    return notify("This file is not in the latest analysis. Analyze storage again.");
  if(op==="compare")return compareCopies(f);
  if(op==="recover")return restoreDialog(f.device,f.id,false);
  if(op==="archive"){
    const {device,id}=f;
    const review=await guard(b,()=>api("review_archive",{device,id}));
    if(!review)return;
    modal("Archive local file",'<p class="st-path">'+esc(review.path)+'</p><strong>'+bytes(review.size)+'</strong><p>Jalantol will download and verify the entire Drive copy, then check the local file again. Only the local file moves to system trash. Space is reclaimed when trash is emptied. Keep the catalog and any encryption keys.</p><label><input type="checkbox" required> I reviewed this file and want to remove the local copy.</label>',"Verify and move to trash",async()=>{
      await api("archive_local",{device,id,token:review.token});
      notify("Local file moved to trash. Restore it from Storage or History.");
      await analyzeStorage();
    });
    return;
  }
  if(op==="view"){storageView=name;storagePage=0;}
  if(op==="groupBy"){groupBy=name;selectedGroup="";storagePage=0;}
  if(op==="group"||op==="clear"){selectedGroup=group||"";storagePage=0;}
  if(op==="prev")storagePage--;
  if(op==="next")storagePage++;
  render();
}));

async function cleanupDialog(kind){
  const device=overview.devices[0], cloud=kind==="cleanup";
  const {plan,token}=await api("review_"+kind,{device});
  const rows=cloud?plan.objects:[...plan.snapshots,...plan.versions];
  const summary=cloud?rows.length+" Drive objects / "+bytes(rows.reduce((n,r)=>n+r.size,0)):
    plan.snapshots.length+" snapshots / "+plan.versions.length+" versions";
  const detail=rows.map(r=>[r.remote||"#"+r.id,r.dest,r.path||"(root)",r.at?date(r.at):"",r.size==null?"":bytes(r.size)].map(esc).join(" / ")).join("\n");
  modal(cloud?"Review Drive Trash":"Review backup history",
    "<strong>"+esc(summary)+"</strong><p>"+(cloud?
    "Only these objects will move to Google Drive Trash. Emptying Trash is separate.":
    "This permanently removes listed snapshot and version records from the local catalog. Drive objects remain in place.")+
    "</p>"+(rows.length?'<pre class="review-list">'+detail+'</pre><label><input type="checkbox" required> I reviewed every listed item. Authenticate on this computer within five minutes.</label>':"<p>No eligible items.</p>"),
    rows.length?(cloud?"Authenticate and move to Trash":"Authenticate and prune history"):"Done",async()=>{
      if(!rows.length)return;
      const result=await api("apply_"+kind,{device,token});
      notify(cloud?result.objects.length+" objects moved to Trash. Other objects were protected.":"History pruned. Drive copies retained.");
      await analyzeStorage();
    });
}

let lastInput=Date.now(),lastPing=0;
for(const name of ["pointerdown","keydown","wheel","touchstart"]){
  document.addEventListener(name,e=>{
    if(!e.isTrusted||!overview||!owner)return;
    const time=Date.now();
    if(time-lastInput>=prefs().idle_minutes*60000){$("reset").click();return;}
    lastInput=time;
    if(time-lastPing>10000){
      lastPing=time;
      api("activity").catch(report);
    }
  },{passive:true,capture:true});
}
setInterval(()=>{
  if(overview && owner && Date.now()-lastInput>=prefs().idle_minutes*60000)$("reset").click();
},3000);
