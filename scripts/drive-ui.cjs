const fs = require("node:fs"),
  assert = require("node:assert/strict");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
const { spawn } = require("node:child_process");
const { createInterface } = require("node:readline");
(async () => {
  const bin = process.argv[2];
  const fixture = spawn(bin, ["dashboard_fixture", "--ignored", "--nocapture"], {
    windowsHide: true,
    // A throwaway recovery key, so the flow can export and download a kit.
    env: { ...process.env, JALANTOL_RECOVERY_KEY: "11".repeat(32) },
    stdio: ["ignore", "pipe", "inherit"],
  });
  fs.mkdirSync("target/readme", { recursive: true });
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const page = await browser.newPage({ viewport: { width: 1280, height: 940 }, colorScheme: "light" });
  try {
    let url;
    for await (const line of createInterface({ input: fixture.stdout })) {
      if (line.includes("Test dashboard ")) {
        url = line.split("Test dashboard ")[1];
        break;
      }
    }
    assert(url);
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.setDefaultTimeout(12000);
    await page.goto(url + '/#source=Baper-0123456789abcdef01234567-0123456789abcdef');
    const click = async (s) => page.locator(s).first().click();
    await page.fill("#owner", "wrong");
    await click("#toggleOwner");
    assert.equal(await page.locator("#owner").getAttribute("type"), "text");
    await click("#login button.primary");
    await page.getByText(/Invalid key/).waitFor();
    assert.equal(await page.locator("#owner").getAttribute("type"), "password");
    await page.fill("#owner", "demo");
    await click("#login button.primary");
    await page.getByText("Baper project queue").waitFor();
    await click("#allProjects");
    await click("#pause");
    await page.getByText("Resume all").waitFor();
    await click("#new");
    await page.waitForSelector("#source:enabled");
    await click("#submit");
    await page.getByText("Queue upload", { exact: true }).waitFor();
    await click("#submit");
    await page.locator(".job").first().waitFor();
    await page.locator("#notice").evaluate((el) => (el.hidden = true));
    await page.screenshot({ path: "target/readme/live.png", fullPage: true });
    await click("#pause");
    await click("[data-tab=History]");
    await page.locator("button[data-op=restore]").nth(1).waitFor();
    await click("[data-op=restore]");
    await click("#submit");
    await page.getByText(/Restored to/).waitFor();
    await click("[data-tab=Files]");
    await click("[data-do=layout]");
    await page.waitForSelector(".tiles");
    // Right-click opens a menu that works from the keyboard too.
    await page.locator("[data-op=inspect]").first().click({ button: "right" });
    await page.waitForSelector("#rowMenu [role=menuitem]");
    await page.getByRole("menuitem", { name: "Copy SHA-256" }).waitFor();
    await page.keyboard.press("Escape");
    await page.waitForSelector("#rowMenu", { state: "detached" });
    await page.locator("[data-op=inspect]").first().click({ button: "right" });
    await page.keyboard.press("Enter");
    await page.getByText("SHA-256", { exact: true }).waitFor();
    await click("[data-do=star]");
    await page.keyboard.press("Control+k");
    await page.fill("#query", "Notes");
    await click("#results button");
    await click("#close");
    await click("[data-tab=Backups]");
    await click("[data-do=snapshot]");
    await click("#submit");
    await page.waitForSelector("dialog:not([open])", { state: "attached" });
    await click('[data-tab="Activity log"]');
    await page.getByText(/Restored 2 files/).waitFor();
    for (const view of ["Overview", "Storage", "Analytics", "Devices", "Recovery"]) {
      await click('[data-tab="' + view + '"]');
      await page.waitForSelector(".entry");
      if(view==="Recovery"){
        await page.getByText("Backup health",{exact:true}).waitFor();
        await click("[data-do=scrub]");
        await click("#submit");
        await page.getByText(/1 checked . 0 failed/).first().waitFor();
        await page.evaluate(()=>{window.scrollTo(0,0);document.getElementById("notice").hidden=true;});
        await page.screenshot({path:"target/readme/health.png",fullPage:true});
        // The restores above already count as proof; a test restore reports its own result.
        await page.getByText(/Last proven restore/).first().waitFor();
        await click("[data-do=prove]");
        await click("#submit");
        await page.getByText(/Test restore passed/).first().waitFor();
        await page.getByText(/No recovery kit exported yet/).first().waitFor();
        await click("[data-do=kit]");
        await click("#submit");
        await page.getByText("Recovery kit saved", { exact: true }).waitFor();
        const [download] = await Promise.all([page.waitForEvent("download"), click("#submit")]);
        assert.match(download.suggestedFilename(), /^jalantol-studio-\d{4}-\d\d-\d\d-\d{6}\.jtkit$/);
        assert.equal((await fs.promises.readFile(await download.path())).subarray(0, 4).toString(), "JTK1");
        await click("#close");
        await page.getByText(/Recovery kit: .* up to date/).first().waitFor();
        await click("[data-do=monthly]");
        await page.getByText(/Monthly test restore on/).first().waitFor();
        // The agent copies the current kit to Drive on its next pass.
        await click("[data-do=autokit]");
        await page.getByText(/Recovery kit kept on Drive/).first().waitFor();
        await page.getByText(/copy on Drive/).first().waitFor({ timeout: 90000 });
      }
      if (view === "Storage") {
        for(const action of ["retention","cleanup"]){
          await click("[data-do="+action+"]");
          await page.getByText("No eligible items.").first().waitFor();
          await click("#submit");
        }
        await page.waitForSelector(".st-map");
        await click('[data-storage=groupBy][data-name=Type]');
        await click('[data-storage=group]');
        await page.waitForSelector('[data-storage=clear]');
        await click('[data-storage=clear]');
        await click("[data-storage=recover]");
        await page.waitForSelector("#target");
        await click("#close");
        assert.deepEqual(await page.evaluate(() => {
          const files = ["old.pt","new.pt","piece-01-of-02.pt","Baper-example/f"].map((path,i) =>
            ({path, id:i, modified:100+i, hash:"same", remote:i%2, size:12}));
          const s=storageStats(files,{archive_days:1, keep_models:1});
          return [s.logical,s.unique,s.redundant,...files.map(s.eligible)];
        }),[48,24,12,true,false,false,false]);
        await page.setViewportSize({width:390,height:840});
        assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),"Storage overflow");
        await page.setViewportSize({width:1280,height:940});
        // Illustrate the treemap and shared references using a synthetic catalog only.
        await page.evaluate(()=>{
          window.fixtureInventory=inventory;
          inventory=[
            ["studio","Footage/Sunrise.mov",86,0],["mac","Exports/Final.mp4",49,1],
            ["spark","Training/epoch-30.safetensors",36,2],["studio","Photos/RAW.zip",28,3],
            ["mac","Audio/Studio.wav",18,4],["studio","Audio/Studio.wav",18,4],
            ["spark","Data/samples.parquet",14,5],["studio","Render/Forest.blend",10,6],
          ].map(([device,path,size,id],index)=>({device,path,id,index,key:device+":"+id+":"+index,modified:1767186000,
            dest:"Archive",size:size*1e9,hash:"hash"+id,remote:"remote"+id,alias:index===5}));
          document.getElementById("notice").hidden=true;
          render();
          window.scrollTo(0,0);
        });
        await click("[data-storage=compare]");
        await page.getByText("Compare matching files").waitFor();
        await click("#close");
        await page.evaluate(()=>window.scrollTo(0,0));
        await page.screenshot({path: "target/readme/storage.png", fullPage: true});
        await page.evaluate(()=>{inventory=window.fixtureInventory;render();});
      }
    }
    await click("[data-do=audit]");
    await click("#submit");
    await page
      .getByText(/versions checked/)
      .first()
      .waitFor();
    await click("#new");
    await page.waitForSelector("#source:enabled");
    await page.selectOption("#source", "Notes.txt");
    await page.waitForSelector("#source:enabled");
    await click("#submit");
    await page.getByText(/1 identical/).waitFor();
    await click("#close");
    await click("#collapse");
    await click("#collapse");

    await click("[data-tab=Schedules]");
    await click("#new");
    await page.waitForSelector("#source:enabled");
    await page.selectOption("#source", "Footage");
    await page.waitForSelector("#source:enabled");
    await click("#submit");
    await page.getByText("Save schedule", { exact: true }).waitFor();
    await click("#submit");
    await page.locator("button[data-op=run]").waitFor();
    await page.setViewportSize({ width: 390, height: 840 });
    await click("#cap");
    await page.click(".protection summary");
    await page.fill("#idle_minutes","10");
    await page.fill("#daily", "200");
    await click("#submit");
    await page.getByText("200 GB limit").waitFor();
    assert.equal(await page.evaluate(()=>prefs().idle_minutes),10);
    await page.locator("#notice").evaluate((el) => (el.hidden = true));
    await page.screenshot({ path: "target/readme/live-mobile.png", fullPage: true });
    await click("#collapse");
    await click("[data-tab=Transfers]");
    await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
    for (const width of [320, 390, 768, 1100, 1440]) {
      await page.setViewportSize({ width, height: 840 });
      assert(
        await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
        "overflow " + width,
      );
    }
    await click("#reset");
    await page.waitForSelector("#owner");
    // Exercise the bundled setup and dashboard with a simulated native bridge.
    const desktop = await browser.newPage({viewport:{width:1130,height:800}});
    desktop.setDefaultTimeout(8000);
    desktop.on("pageerror",e=>errors.push(e.message));
    await desktop.route("**/*", async route => {
      const name = new URL(route.request().url()).pathname.slice(1);
      if (!/^((setup|share|sync|send)\.(html|js|css)|index\.html|(drive|workspace)\.(js|css)|(tokens|components)\.css|(storage|qr|sound|theme|ask|lang|lang-drive)\.js)$/.test(name)) return route.abort();
      await route.fulfill({path:"web/drive/"+name});
    });
    let signedIn=false, spoken=null, hashing=false, hashed=null, picked=[], sent=null, sends=[], answered=null, synced=[{host:"spark",folder:"/home/me/Read",interval:"1 hour",every_seconds:3600,watch:true,state:"",last_sync:"exit code 3 (access key refused) at 2026-12-30 10:00:00: Invalid access key"}], copied=[], page2="", menuOn=false, desk={offers:[],received:[],alerts:[]}, grants=[], port=0, locked=false, startup=false, sharing=null, opened=false, openedUrl="", saved=null, stored=false, pairStored=false, restores=0, stopRestore=null, cliServices=[], stoppedCli="";
    // The sync page: its settings, the running sync and its last result.
    let syncSaved=null, syncing=false, progress="", lastSync=null, stopSync=null, syncRuns=0, scheduled=false, keySaved=false;
    const syncOptions={host:"100.64.0.10",folder:"/project",mode:"two-way",delete:true,replace:false,max_change:30,interval:"1h",watch:true};
    const conflictRun={ok:false,out:"[2026-12-25 10:00:00] Sync started\nCONFLICT  notes.md  (both versions kept)\nSync: 0 sent, 0 received, 1 conflict\n",
      err:"Error: 1 conflict to resolve: make both versions the same, keep both under different names, or choose one with --keep-local PATH or --keep-remote PATH, then sync again\n",conflicts:["notes.md"],dry:false};
    const paths=["/source","/restore","/shared"];
    await desktop.exposeFunction("invoke",async (cmd,args={})=>{
      switch(cmd) {
        case "diagnostics": return {available:true,device:"studio",signedIn,port,locked,startup,restarts:0};
        case "startup": startup=args.enable; return;
        case "pick":
          if(args.purpose==="kit")return "/lost-laptop.jtkit";
          if(args.purpose==="kit_out")return "/recovered";
          if(args.purpose==="sync")return "/project";
          assert.equal(args.purpose,["source","restore","share"][3-paths.length]); return paths.shift();
        case "connect_google": assert.equal(args.path,"/test.json"); signedIn=true; return {first:true};
        case "recovery_code": return "0000aaaa-1111bbbb-2222cccc-3333dddd-4444eeee-5555ffff-66667777-88889999";
        case "keys_status": return "Backup key: "+(stored?"stored on this computer · fingerprint 0123456789ab":"not set")+"\nRecovery key: not set\nPairing key: not set"+(pairStored?"\nPairing key (spark): stored on this computer · fingerprint 89abcdef0123":"");
        case "store_key":
          if(args.name==="pair"){
            assert.deepEqual(args,{name:"pair",value:"cd".repeat(32),replace:false,peer:"spark"});
            pairStored=true;
            return "Pairing key for spark stored on this computer (fingerprint 89abcdef0123).";
          }
          assert.deepEqual(args,{name:"backup",value:"ab".repeat(32),replace:false});
          stored=true; return "Backup key stored on this computer (fingerprint 0123456789ab).";
        case "forget_key":
          assert.deepEqual(args,{name:"pair",peer:"spark"});
          pairStored=false;
          return "Pairing key for spark removed from this computer.";
        case "tailscale_devices":
          return locked ? [] : [
            {name:"spark",ip:"100.64.0.10",online:true},
            {name:"lab",ip:"100.64.0.11",online:true},
            {name:"lab",ip:"100.64.1.2",online:false},
          ];
        case "kit_summary":
          assert.deepEqual(args,{kit:"/lost-laptop.jtkit",recovery:""});
          return {device:"studio",exported:1798119907,versions:14,flagged:0,snapshots:[
            {snapshot:2,at:1798119900,dest:"Archive",source:"",files:13,bytes:2e7},
            {snapshot:1,at:1798119800,dest:"Archive",source:"",files:11,bytes:1.9e7}]};
        case "drive_kits": return [{device:"studio",at:"2026-12-24T10:00:00Z"},{device:"laptop",at:"2026-12-23T10:00:00Z"}];
        case "fetch_drive_kit": assert.equal(args.device,"laptop"); return "/kits/jalantol-laptop-from-drive-1.jtkit";
        case "restore_progress": return restores===1?"Restored 3 of 11 files (1.2 MB of 19.6 MB)":"";
        case "cancel_restore": assert(stopRestore); stopRestore(); return;
        case "restore_from_kit":
          assert.deepEqual(args,{kit:"/lost-laptop.jtkit",into:"/recovered",snapshot:1,recovery:"",backup:""});
          // The first run is stopped from the form; the second finishes.
          if(++restores===1){
            await new Promise(r=>{stopRestore=r;});
            throw Error("Restore stopped. Files restored so far are in /recovered/Restored snapshot 1.");
          }
          return {folder:"/recovered/Restored snapshot 1 (2)",summary:"Restored and verified 11 files"};
        case "start_drive":
          assert.deepEqual(args.config,{device:"studio",source:"/source",restore:"/restore",encrypt:false,hide_names:false,peers:[],tls_dir:null,individual_keys:false});
          port=7543;return;
        case "unlock":locked=false;return;
        case "share_status": {
          const running=sharing&&(locked?{folder:sharing.folder,write:sharing.write,tailscale:sharing.tailscale}:{...sharing,desk});
          return {running,starting:false,notice:"",startup,saved:locked?null:saved,locked,windows:true,available:true};
        }
        case "share_stats": return sharing && !locked ? {downloads:2,uploads:1,bytes_sent:4096,bytes_received:1024} : null;
        case "check_folder": return args.path;
        case "reveal_path": return;
        case "cli_services": return locked ? [] : cliServices;
        case "stop_cli_service": assert(!locked); stoppedCli=args.name; cliServices=[]; return "Removed.";
        case "share_activity": return;
        case "start_share":
          assert(!locked);
          assert.deepEqual(args.options,{folder:"/shared",write:true,tailscale:false,keep:true,resume:false});
          assert(!sharing);
          saved=args.options;
          sharing={...args.options,url:"http://127.0.0.1:7433/",key:"ab".repeat(24)};
          return sharing;
        case "stop_share": sharing=null; return;
        case "sync_status": return {saved:locked?null:syncSaved,locked,available:true,running:syncing,progress,last:locked?null:lastSync};
        case "sync_key_status": return keySaved?"Key for 100.64.0.10:7433 stored in the macOS Keychain (fingerprint 0123456789ab)":"No key stored for 100.64.0.10:7433";
        case "save_sync_key":
          assert(!locked);
          assert.deepEqual(args,{host:"100.64.0.10",key:"cd".repeat(24)});
          keySaved=true; return "Saved the key for 100.64.0.10:7433 in the macOS Keychain (fingerprint 0123456789ab).";
        case "sync_schedule":
          assert(!locked);
          if(args.action==="status"){
            if(!scheduled||args.options.host!==syncOptions.host||args.options.folder!==syncOptions.folder)throw Error("No scheduled sync");
            return "org.jalantol.sync\nLast sync: ok at 10:00";
          }
          assert.deepEqual(args.options,syncOptions);
          scheduled=args.action==="on";
          return scheduled?"Scheduled org.jalantol.sync: every 60 min, first run now.\nIt runs while you are logged in.":"Removed.";
        case "sync_log":
          assert(!locked);
          return "[2026-12-25 10:00:00] Sync started\n[2026-12-25 10:00:01] Finished: ok";
        case "sync_trash_list":
          assert(!locked);
          return "2026-12-25  Desain/logo-lama.png  (150.0 kB)\n1 file in /project/.jalantol-trash.";
        case "sync_trash_restore":
          assert(!locked);
          if(args.day){
            assert.equal(args.day,"2026-12-25");
            return "Restored 1 file from the trash of 2026-12-25.";
          }
          assert.equal(args.path,"Desain/logo-lama.png");
          return "Restored Desain/logo-lama.png from the trash of 2026-12-25.";
        case "cancel_sync": assert(stopSync); stopSync(); return;
        case "run_sync": {
          assert(!locked);
          assert.deepEqual(args.options,syncOptions);
          syncSaved=args.options;
          if(args.dry){
            lastSync={ok:true,out:"[2026-12-25 10:00:00] Sync started\nGET  big.iso\nPlan: 0 to send, 1 to receive, 0 conflicts\n",err:"",conflicts:[],dry:true};
            return lastSync;
          }
          if(args.keep){
            assert.deepEqual([args.keep,args.path],["local","notes.md"]);
            lastSync={ok:true,out:"SEND  notes.md  (conflict: keeping this computer's version)\nSync: 1 sent, 0 received, 0 conflicts\n",err:"",conflicts:[],dry:false};
            return lastSync;
          }
          // The first real run is long and stopped from the page; the next
          // one stops at a conflict.
          if(++syncRuns===1){
            syncing=true; progress="GET  big.iso";
            await new Promise(r=>{stopSync=r;});
            syncing=false; progress="";
            throw Error("Sync stopped. What it finished is kept; the next sync goes on from there.");
          }
          lastSync=conflictRun;
          return lastSync;
        }
        case "open_share": assert(sharing); opened=true; return;
        case "send_selection": return {paths:picked,folder:picked[0]==="/source/Trip",backup:picked.length===1&&picked[0].startsWith("/source/")?picked[0].slice(8):null,drive:true,recent:["phone","127.0.0.1"]};
        case "send_choose": picked=args.paths; return;
        case "send_browse": return args.folder?["/source/Trip"]:["/source/photo.jpg","/elsewhere/id_rsa"];
        case "send_survey": return {files:args.paths.length,bytes:3e6,secrets:args.paths.includes("/elsewhere/id_rsa")?[["id_rsa","private key"]]:[],photos:1,uncleanable:[],skipped:0,unreadable:[]};
        case "send_devices": return [{name:"laptop",ip:"127.0.0.1",online:true,ports:[7433]},{name:"phone",ip:"100.64.0.11",online:false,ports:[7433]},{name:"tv",ip:"100.64.1.2",online:true,ports:[]}];
        case "send_start": sent=args.options; picked=[]; sends=[{id:"0123456789ab",host:sent.host,name:"photo.jpg and 1 more",files:2,bytes:3e6,state:"soon",left:5,sent:0}]; return "0123456789ab";
        case "send_jobs": return sends;
        case "send_pause": sends[0].state="paused"; return;
        case "send_retry": if (sends[0].state==="soon") Object.assign(sends[0],{state:"sending",done:1e6,speed:5e5}); else Object.assign(sends[0],{state:"done",shown:true,again:true,at:1798119907,renamed:["photo (2).jpg"]}); return;
        case "send_remove": { const was=sends.find(s=>s.id===args.id); sends=sends.filter(s=>s!==was); return {started:was.state!=="soon",sent:was.sent}; }
        case "send_clear": sends=sends.filter(s=>s.state!=="done"); return;
        case "send_again": return ["/source/photo.jpg"];
        case "language": spoken=args.id; return;
        case "send_hash": if (hashing) await new Promise(r=>{hashed=r;}); return "ab".repeat(32)+"  /source/photo.jpg\n";
        case "menu_status": return menuOn?"installed":"missing";
        case "menu_set": menuOn=args.enable; return "Added.\n";
        case "open_page": page2=args.page; return;
        case "answer_offer": answered=args; desk.offers=[]; return;
        case "access_list": return {keys:grants,trusted:[],log:[{at:1798119907,device:"phone",what:"open",path:""}]};
        case "access_add": grants.push({name:args.key.name,role:args.key.role,expires:null,path:null}); return "cd".repeat(24);
        case "access_revoke": grants=grants.filter(g=>g.name!==args.name); return;
        case "pick_file": return "/shared/a.pdf";
        case "make_link": assert.deepEqual(args,{file:"/shared/a.pdf",expires:"1d",downloads:3}); return "http://127.0.0.1:7433/#k="+"ef".repeat(24);
        case "copy_secret": copied.push(args.text); return;
        case "synced_folders": return synced;
        case "stop_synced": synced=synced.filter(s=>s.host!==args.host||s.folder!==args.folder); return;
        case "open_external": assert(args.url.startsWith("https://")); openedUrl=args.url; return;
        case "desktop_summary": return {locked,sharing:!!sharing,share_name:sharing?"shared":null,syncing,sync_progress:progress,drive_running:port>0,drive_port:port||null};
        case "share_presets": return [];
        case "delete_share_preset": return [];
        case "sync_presets": return [];
        case "delete_sync_preset": return [];
        case "keep_both_conflict": assert(!locked); return "notes (local copy 1).md";
        case "test_sync_link":
          assert(!locked);
          assert.equal(args.host,"100.64.0.10");
          return {host:"100.64.0.10:7433",rtt_ms:4.2,throughput_mb_s:95.0,bytes:4194304,relay_suspected:false};
        case "compare_conflict":
          assert(!locked);
          assert.equal(args.path,"notes.md");
          return {path:"notes.md",local_size:18,local_modified:1766656800,remote_size:22,text_preview:true,local_text:"local version line",remote_text:"remote version line"};
        case "disk_free": return 50 * 1024 * 1024 * 1024;
        case "drive_request":
          if(args.body.op==="login")return {session:"desktop"};
          if(args.body.op==="lock"){locked=true;return {};}
          assert(!locked);
          return (await page.request.post(url+"/api",{headers:{Authorization:"Bearer demo"},data:args.body})).json();
        default:throw Error(cmd);
      }
    });
    await desktop.addInitScript(()=>{
      // As in the real app: the dialog plugin's confirm answers later, and
      // without its permission it asks nothing. Pages must not rely on it.
      window.confirm=async()=>{throw Error("dialog.message not allowed");};
      window.emit=payload=>(window.heard||[]).forEach(f=>f({payload}));
      window.__TAURI__={core:{invoke:window.invoke},event:{listen:async(name,f)=>{
        if(name==="jalantol:status")(window.heard||=[]).push(f);
        return ()=>{window.heard=window.heard.filter(x=>x!==f);};
      }},webview:{getCurrentWebview:()=>({
        onDragDropEvent:cb=>{window.drop=cb;}
      })}};
    });
    // Answers the question a page asks before something risky. Cancel has the
    // focus, so a stray Enter never goes ahead.
    const answer = async yes => {
      await desktop.waitForSelector("dialog.ask[open]");
      assert.equal(await desktop.evaluate(() => document.activeElement.className), "cancel");
      await desktop.click(yes ? "dialog.ask .primary" : "dialog.ask .cancel");
      await desktop.waitForSelector("dialog.ask", { state: "detached" });
    };
    await desktop.goto("http://desktop.test/setup.html");
    await desktop.waitForSelector("#sign:enabled");
    await desktop.screenshot({path:"target/readme/setup.png",fullPage:true});
    await desktop.evaluate(()=>window.drop({payload:{type:"drop",paths:["/test.json"]}}));
    await desktop.waitForSelector("#verified");
    // The first sign-in offers the vault recovery code, shown only on request.
    await desktop.waitForSelector("#vault:not([hidden])");
    assert.equal(await desktop.textContent("#code"), "");
    await desktop.click("#revealCode");
    await desktop.getByText(/0000aaaa-1111bbbb/).waitFor();
    assert(await desktop.locator("#copyCode").isVisible());
    await desktop.click("#codeSaved");
    await desktop.waitForSelector("#vault[hidden]", { state: "attached" });
    assert.equal(await desktop.textContent("#code"), "");
    assert(await desktop.locator("#copyCode").isHidden());
    // The 4-step OAuth guide is collapsible and opens Google Cloud via open_external.
    assert(await desktop.locator("#oauthHelp").isVisible());
    await desktop.evaluate(() => (document.querySelector("#oauthHelp").open = true));
    await desktop.click('#oauthHelp a[href^="https://console.cloud.google.com"]');
    assert(openedUrl.startsWith("https://console.cloud.google.com"));
    // A backup key is stored through the agent and cleared from the form.
    await desktop.evaluate(() => (document.querySelector("#advancedOptions").open = true));
    // Generate populates a 64-hex key and masks it again on window blur.
    await desktop.click("#genBackup");
    assert.match(await desktop.inputValue("#backupKey"), /^[0-9a-f]{64}$/);
    assert.equal(await desktop.getAttribute("#backupKey", "type"), "text");
    await desktop.evaluate(() => dispatchEvent(new Event("blur")));
    assert.equal(await desktop.getAttribute("#backupKey", "type"), "password");
    await desktop.fill("#backupKey", "ab".repeat(32));
    await desktop.click("#storeBackup");
    await desktop.getByText(/Backup key: stored on this computer/).waitFor();
    assert.equal(await desktop.inputValue("#backupKey"), "");
    // A per-peer pairing key can be stored and forgotten from the desktop setup form.
    await desktop.fill("#pairPeer", "spark");
    await desktop.fill("#pairKey", "cd".repeat(32));
    await desktop.click("#storePair");
    await desktop.getByText(/Pairing key \(spark\): stored on this computer/).waitFor();
    assert.equal(await desktop.inputValue("#pairKey"), "");
    assert.equal(await desktop.inputValue("#pairPeer"), "");
    await desktop.fill("#pairPeer", "spark");
    await desktop.click("#forgetPair");
    await answer(false);
    await desktop.waitForSelector("#forgetPair:enabled");
    assert(pairStored);
    // Escape, or the app locking itself, is a no as well.
    await desktop.click("#forgetPair");
    await desktop.waitForSelector("dialog.ask[open]");
    await desktop.keyboard.press("Escape");
    await desktop.waitForSelector("#forgetPair:enabled");
    assert(pairStored);
    await desktop.fill("#pairPeer", "spark");
    await desktop.click("#forgetPair");
    await answer(true);
    await desktop.waitForFunction(() => !document.getElementById("keyStatus").textContent.includes("Pairing key (spark)"));
    assert.equal(await desktop.inputValue("#pairPeer"), "");
    // A recovery kit restores a chosen snapshot into a new folder.
    await desktop.evaluate(() => (document.querySelector("#fromKit").open = true));
    // Kits kept on Drive: with two computers, the person picks one.
    await desktop.click("#driveKit");
    await desktop.waitForSelector("#kitDevice:not([hidden])");
    await desktop.selectOption("#kitDevice", "laptop");
    await desktop.getByText(/Downloaded the newest kit of laptop/).waitFor();
    assert.equal(await desktop.inputValue("#kit"), "/kits/jalantol-laptop-from-drive-1.jtkit");
    await desktop.click("#chooseKit");
    await desktop.click("#readKit");
    await desktop.waitForSelector("#kitSnapshot:enabled");
    await desktop.selectOption("#kitSnapshot", "1");
    await desktop.click("#chooseKitInto");
    // A running restore shows progress and can be stopped.
    await desktop.click("#runKit");
    await desktop.getByText(/Restored 3 of 11 files/).waitFor();
    // The app locks itself meanwhile: the restore goes on, and after Unlock
    // the same page shows its progress and can still stop it.
    locked = true;
    await desktop.evaluate(() => window.emit({ locked: true }));
    await desktop.waitForSelector("#fromKit[hidden]", { state: "attached" });
    assert.equal(await desktop.textContent("#kitProgress"), "");
    assert.equal(await desktop.textContent("#open"), "Unlock");
    await desktop.click("#open");
    await desktop.waitForSelector("#fromKit:not([hidden])");
    assert(!locked);
    assert(desktop.url().endsWith("/setup.html"));
    assert.equal(restores, 1);
    await desktop.getByText(/Restored 3 of 11 files/).waitFor();
    await desktop.click("#cancelKit");
    await desktop.getByText(/Restore stopped/).waitFor();
    await desktop.waitForSelector("#cancelKit[hidden]", { state: "attached" });
    await desktop.click("#runKit");
    await desktop.getByText(/Restored and verified 11 files/).waitFor();
    await desktop.evaluate(() => (document.querySelector("#advancedOptions").open = false));
    for(const selector of ["#chooseSource","#chooseRestore","#startup","#start"]) await desktop.click(selector);
    await desktop.waitForSelector("#main");
    assert(startup);
    // The desktop dashboard links to folder sharing and syncing; a browser one does not.
    assert(await desktop.locator("#shareFolder").isVisible());
    assert(await desktop.locator("#syncFolder").isVisible());
    assert(!(await page.locator("#shareFolder").isVisible()));
    assert(!(await page.locator("#syncFolder").isVisible()));
    await desktop.click("#reset");
    await desktop.getByText(/Dashboard locked/).waitFor();
    assert(locked);
    await desktop.click("#open");
    await desktop.waitForSelector("#main");
    assert(!locked);
    await desktop.evaluate(()=>{lastInput=0;});
    await desktop.getByText(/Dashboard locked/).waitFor();
    assert(locked);
    // Share a folder from the desktop app, then stop sharing. The dashboard
    // locked itself above, and the share page honours that lock.
    await desktop.goto("http://desktop.test/share.html");
    await desktop.waitForSelector("#locked:not([hidden])");
    assert(await desktop.locator("#setup").isHidden());
    assert(await desktop.locator("#lockedStop").isHidden());
    await desktop.click("#unlock");
    assert(!locked);
    await desktop.waitForSelector("#start:disabled");
    assert(await desktop.locator("#firewall").isHidden());
    await desktop.check("#tailscale");
    assert(await desktop.locator("#firewall").isVisible());
    await desktop.uncheck("#tailscale");
    await desktop.click("#choose");
    // Drop-only inbox forces write on and disables the checkbox, then restores it when unchecked.
    await desktop.check("#dropOnly");
    assert(await desktop.isDisabled("#write"));
    await desktop.uncheck("#dropOnly");
    assert(!(await desktop.isDisabled("#write")));
    await desktop.check("#write");
    // Sharing again at startup needs the same key, so it waits for "keep".
    assert(await desktop.locator("#resume").isDisabled());
    await desktop.check("#keep");
    assert(await desktop.locator("#resume").isEnabled());
    await desktop.click("#start");
    await desktop.waitForSelector("#running:not([hidden])");
    await desktop.waitForSelector("#shareStats:not([hidden])");
    assert.match(await desktop.textContent("#shareStats"), /2 downloads/);
    assert.match(await desktop.textContent("#keyHint"), /keeps its key when it restarts/);
    assert.equal(await desktop.inputValue("#url"), "http://127.0.0.1:7433/");
    assert.equal(await desktop.getAttribute("#key", "type"), "password");
    await desktop.click("#reveal");
    assert.equal(await desktop.getAttribute("#key", "type"), "text");
    await desktop.click("#open");
    assert(opened);
    await desktop.click("#toggleQr");
    await desktop.waitForSelector("#qrBox:not([hidden])");
    assert((await desktop.innerHTML("#qr")).startsWith("<svg"));
    // The key is copied through the app, which clears the clipboard later.
    await desktop.click("#copyKey");
    await desktop.getByText(/cleared after a minute/).waitFor();
    assert.deepEqual(copied, ["ab".repeat(24)]);
    // An offer appears by itself and is answered with one click.
    desk={offers:[{id:"0a",from:"phone",files:2,bytes:2e6,names:["a.jpg","b.jpg"]}],received:[],alerts:["laptop tried several wrong access keys"]};
    await desktop.getByText("phone wants to send 2 files (2.0 MB)").waitFor();
    await desktop.getByText(/several wrong access keys/).waitFor();
    await desktop.click("text=Always from this device");
    await desktop.waitForFunction(()=>!document.querySelector("#offers").children.length);
    assert.deepEqual(answered,{id:"0a",answer:"always"});
    // A link to one file, and a key for one device that can be turned off.
    await desktop.click("#linkBox summary");
    await desktop.click("#chooseLink");
    await desktop.waitForSelector("#makeLink:enabled");
    await desktop.selectOption("#linkCount", "3");
    await desktop.click("#makeLink");
    await desktop.waitForSelector("#linkMade:not([hidden])");
    assert.match(await desktop.inputValue("#link"), /#k=(ef){24}$/);
    await desktop.click("#accessBox summary");
    await desktop.getByText(/phone opened the share/).waitFor();
    await desktop.fill("#keyName", "Tablet");
    await desktop.click("#addKey");
    await desktop.getByText("Tablet · read").waitFor();
    assert.equal(await desktop.inputValue("#newKey"), "cd".repeat(24));
    await desktop.click('[aria-label="Turn off Tablet"]');
    await desktop.getByText(/No device keys yet/).waitFor();
    await desktop.screenshot({path:"target/readme/share.png",fullPage:true});
    // Leaving the window hides the key; coming back to a locked desktop hides
    // the address and key at once, without waiting for the next poll, but
    // still allows stopping.
    await desktop.evaluate(() => dispatchEvent(new Event("blur")));
    assert.equal(await desktop.getAttribute("#key", "type"), "password");
    locked=true;
    await desktop.evaluate(() => dispatchEvent(new Event("focus")));
    await desktop.waitForSelector("#lockedStop:not([hidden])", {timeout:2000});
    assert.equal(await desktop.inputValue("#key"), "");
    assert(await desktop.locator("#qrBox").isHidden());
    assert.equal(await desktop.inputValue("#link"), "");
    assert(!(await desktop.content()).includes("ab".repeat(24)));
    // Stopping asks first: the key may not be kept, which locks everyone out.
    await desktop.click("#lockedStop");
    await answer(false);
    assert(sharing);
    await desktop.click("#lockedStop");
    await answer(true);
    await desktop.waitForSelector("#lockedStop[hidden]", {state:"attached"});
    assert(!sharing);
    await desktop.click("#unlock");
    await desktop.waitForSelector("#setup:not([hidden])");
    // The last folder and options are offered again, also after an unlock.
    // A CLI share service stays hidden while locked, appears after unlock,
    // and asks for confirmation before uninstalling.
    cliServices=[{name:"share",port:7433,folder:"/old"}];
    locked=true;
    await desktop.reload();
    await desktop.waitForSelector("#locked:not([hidden])");
    assert(await desktop.locator("#serviceNotice").isHidden());
    await desktop.click("#unlock");
    await desktop.waitForSelector("#start:enabled");
    assert.equal(await desktop.inputValue("#folder"), "/shared");
    assert(await desktop.isChecked("#write"));
    await desktop.waitForSelector("#serviceNotice:not([hidden])");
    await desktop.click("#stopCliService");
    await answer(false);
    assert.equal(stoppedCli, "");
    await desktop.click("#stopCliService");
    await answer(true);
    await desktop.waitForSelector("#serviceNotice[hidden]", {state:"attached"});
    assert.equal(stoppedCli, "share");
    // Sync a folder: save the key, preview, a long sync stopped from the
    // page, a conflict settled with "Keep mine", the hourly schedule, the lock.
    await desktop.goto("http://desktop.test/sync.html");
    await desktop.waitForSelector("#setup:not([hidden])");
    await desktop.waitForFunction(() => document.querySelectorAll("#tailscaleHosts option").length === 3);
    assert.deepEqual(
      await desktop.evaluate(() => Array.from(document.querySelectorAll("#tailscaleHosts option"), o => o.value)),
      ["spark", "100.64.0.11", "100.64.1.2"],
    );
    assert(await desktop.locator("#result").isHidden());
    assert(await desktop.locator("#run").isDisabled());
    await desktop.fill("#host", "100.64.0.10");
    await desktop.dispatchEvent("#host", "change");
    await desktop.getByText(/No key stored/).waitFor();
    await desktop.click("#testLink");
    await desktop.getByText(/4\.2 ms · 95 MB\/s/).waitFor();
    await desktop.fill("#key", "cd".repeat(24));
    await desktop.click("#toggleSyncKey");
    assert.equal(await desktop.getAttribute("#key", "type"), "text");
    await desktop.evaluate(() => dispatchEvent(new Event("blur")));
    assert.equal(await desktop.getAttribute("#key", "type"), "password");
    await desktop.click("#saveKey");
    await desktop.getByText(/Saved the key/).waitFor();
    assert.equal(await desktop.inputValue("#key"), "");
    await desktop.click("#choose");
    assert(await desktop.locator("#replaceRow").isHidden());
    await desktop.check("#delete");
    await desktop.click("#preview");
    await desktop.getByText("What a sync would do").waitFor();
    assert(await desktop.locator("#working").isHidden());
    await desktop.click("#run");
    await desktop.getByText("GET  big.iso").first().waitFor();
    assert(await desktop.locator("#stop").isEnabled());
    assert(await desktop.locator("#preview").isDisabled());
    await desktop.click("#stop");
    await desktop.getByText(/Sync stopped/).waitFor();
    await desktop.waitForSelector("#working[hidden]", { state: "attached" });
    await desktop.click("#run");
    await desktop.getByText("1 conflict to choose").waitFor();
    assert.equal(await desktop.locator("#conflicts li").count(), 1);
    assert(await desktop.locator("#working").isHidden(), "Stop is gone once the sync ends");
    await desktop.click("#conflicts button:has-text('Compare')");
    await desktop.waitForSelector("#compareModal[open]");
    await desktop.getByText("local version line").waitFor();
    await desktop.getByText("remote version line").waitFor();
    assert(await desktop.locator("#compareKeepBoth").isVisible());
    await desktop.check("#compareOnlyDiff");
    await desktop.getByText("local version line").waitFor();
    // Locking while the compare modal is open closes and scrubs it immediately.
    locked = true;
    await desktop.evaluate(() => dispatchEvent(new Event("focus")));
    await desktop.waitForSelector("#locked:not([hidden])");
    assert(await desktop.evaluate(() => !document.getElementById("compareModal").open));
    assert.equal(await desktop.textContent("#compareLocal"), "");
    assert.equal(await desktop.textContent("#linkState"), "");
    await desktop.click("#unlock");
    await desktop.waitForSelector("#setup:not([hidden])");
    await desktop.click("#conflicts button:has-text('Keep mine')");
    await desktop.getByText("Synced", { exact: true }).waitFor();
    assert.equal(await desktop.locator("#conflicts li").count(), 0);
    await desktop.check("#hourly");
    for (let i = 0; i < 50 && !scheduled; i++) await desktop.waitForTimeout(100);
    assert(scheduled);
    await desktop.waitForSelector("#hourly:enabled");
    // Changing an option leaves the background sync as it is until Save,
    // which says what would change.
    await desktop.uncheck("#delete");
    await desktop.waitForSelector("#scheduleDraft:not([hidden])");
    assert.match(await desktop.textContent("#scheduleDiff"), /Sync deletions: On → Off/);
    await desktop.click("#scheduleUndo");
    await desktop.waitForSelector("#scheduleDraft[hidden]", { state: "attached" });
    assert(await desktop.isChecked("#delete"));
    await desktop.click("#viewLog");
    await desktop.getByText(/Finished: ok/).waitFor();
    await desktop.click("#trashBox summary");
    await desktop.click("#checkTrash");
    await desktop.waitForSelector("#trashActions button");
    await desktop.click("#trashActions button");
    await desktop.waitForSelector("dialog.ask[open]");
    await desktop.evaluate(() => window.emit({ locked: true }));
    await desktop.waitForSelector("dialog.ask", { state: "detached" });
    await desktop.evaluate(() => window.emit({ locked: false }));
    await desktop.click("#trashActions button");
    await answer(true);
    await desktop.getByText(/Restored 1 file from the trash of 2026-12-25/).waitFor();
    await desktop.waitForSelector("#trashList li button");
    await desktop.click("#trashList li button");
    await desktop.getByText(/Restored Desain\/logo-lama\.png/).waitFor();
    // Switching to another host clears the previous target's schedule state and stale results.
    await desktop.fill("#host", "other-host");
    await desktop.dispatchEvent("#host", "change");
    await desktop.waitForSelector("#viewLog[hidden]", { state: "attached" });
    assert(await desktop.locator("#result").isHidden());
    assert(!(await desktop.isChecked("#hourly")));
    await desktop.fill("#host", "100.64.0.10");
    await desktop.dispatchEvent("#host", "change");
    await desktop.waitForSelector("#viewLog:not([hidden])");
    assert(await desktop.isChecked("#hourly"));
    await desktop.uncheck("#hourly");
    for (let i = 0; i < 50 && scheduled; i++) await desktop.waitForTimeout(100);
    assert(!scheduled);
    // Locked, the page offers only Unlock; after it, the saved sync is back.
    locked=true;
    await desktop.reload();
    await desktop.waitForSelector("#locked:not([hidden])");
    assert(await desktop.locator("#setup").isHidden());
    await desktop.click("#unlock");
    await desktop.waitForSelector("#setup:not([hidden])");
    assert.equal(await desktop.inputValue("#host"), "100.64.0.10");
    assert.equal(await desktop.inputValue("#folder"), "/project");
    // The send window: a selection with a likely secret is held back until it
    // is confirmed, then sent, paused, resumed and cleared.
    await desktop.goto("http://desktop.test/send.html");
    await desktop.click("#addFiles");
    await desktop.getByText(/id_rsa \(private key\)/).waitFor();
    await desktop.waitForSelector(".device");
    assert(await desktop.locator(".device").first().isDisabled());
    await desktop.screenshot({path:"target/readme/send.png",fullPage:true});
    await desktop.check("#allowSecrets");
    await desktop.check("#cleanPhotos");
    // A recent device is offered even when offline; it waits in the outbox.
    assert.match(await desktop.textContent("#devices"), /Offline · sends when it is back/);
    await desktop.click(".device:has-text('laptop')");
    // Five seconds to take it back; then the selection is as it was.
    await desktop.getByText("Sends in 5 seconds").waitFor();
    assert.equal(await desktop.locator(".device:has-text('laptop')").count(), 1);
    await desktop.click("#jobs >> text=Undo");
    await desktop.getByText("Taken back. Nothing was sent.").waitFor();
    await desktop.getByText(/id_rsa \(private key\)/).waitFor();
    await desktop.check("#allowSecrets");
    await desktop.check("#cleanPhotos");
    await desktop.waitForSelector(".device:enabled");
    await desktop.click(".device:has-text('laptop')");
    await desktop.click("#jobs >> text=Send now");
    await desktop.getByText(/1\.0 MB of 3\.0 MB/).waitFor();
    assert.deepEqual(sent,{host:"laptop",paths:["/source/photo.jpg","/elsewhere/id_rsa"],clean:true,secrets:true});
    await desktop.click("#jobs >> text=Pause");
    await desktop.click("#jobs >> text=Resume");
    await desktop.waitForSelector("#jobs >> text=Show in folder");
    // The history says when, and under which name if that was taken.
    await desktop.getByText(/Sent 2 files, 3\.0 MB · .+2026.+ · Saved as photo \(2\)\.jpg/).waitFor();
    await desktop.click("#jobs >> text=Send again");
    await desktop.waitForSelector("#title:has-text('photo.jpg')");
    // Files dropped, and Undo pressed, while something long runs.
    hashing=true;
    await desktop.evaluate(()=>(document.querySelector("#more").open=true));
    await desktop.click("#hash");
    await desktop.evaluate(()=>window.drop({payload:{type:"drop",paths:["/source/b.jpg"]}}));
    await desktop.getByText("These files are added in a moment.").waitFor();
    sends.unshift({id:"0123456789ac",host:"tv",name:"c.jpg",files:3,bytes:3e6,state:"sending",done:2e6,sent:2});
    await desktop.click("#jobs >> text=Cancel");
    await desktop.getByText("Stopped. Already there: 2 files.").waitFor();
    hashing=false; hashed();
    await desktop.waitForSelector("#title:has-text('2 items')");
    await desktop.getByText("Stopped. Already there: 2 files.").waitFor();
    sends.push({id:"0123456789ad",host:"tv",name:"d.jpg",files:1,bytes:1,state:"gone",sent:0});
    await desktop.getByText("These files are no longer on this computer.").waitFor();
    await desktop.click("#jobs >> text=Remove");
    await desktop.click("#clear");
    await desktop.evaluate(()=>(document.querySelector("#more").open=false));
    await desktop.click("#clearDone");
    await desktop.waitForSelector("#transfers[hidden]", {state:"attached"});
    // One folder: it can be shared, synced and backed up; a file, linked.
    await desktop.evaluate(()=>window.drop({payload:{type:"drop",paths:["/source/Trip"]}}));
    await desktop.waitForSelector(".device:enabled");
    await desktop.click("#more summary");
    assert(await desktop.locator("#linkIt").isHidden());
    await desktop.click("#shareIt");
    assert.equal(page2,"share.html#folder=%2Fsource%2FTrip");
    await desktop.click("#backup");
    assert.equal(page2,"index.html#source=Trip");
    await desktop.click("#clear");
    await desktop.evaluate(()=>window.drop({payload:{type:"drop",paths:["/source/photo.jpg"]}}));
    await desktop.waitForSelector(".device:enabled");
    assert(await desktop.locator("#shareIt").isHidden());
    await desktop.click("#linkIt");
    assert.equal(page2,"share.html#link=%2Fsource%2Fphoto.jpg");
    await desktop.click("#hash");
    await desktop.getByText(/^abab.*photo\.jpg$/).waitFor();
    // A pasted share link fills in the address and the key.
    await desktop.click("#other summary");
    await desktop.fill("#host", "http://127.0.0.1:7433/#k="+"ab".repeat(24));
    assert.equal(await desktop.inputValue("#host"), "127.0.0.1:7433");
    assert.equal(await desktop.inputValue("#key"), "ab".repeat(24));
    await desktop.click("#menu");
    await desktop.getByText("Added.").waitFor();
    assert(menuOn);
    // The share page opens with what the send window asked for.
    await desktop.goto("http://desktop.test/share.html#folder=%2Fsource%2FTrip");
    await desktop.waitForSelector("#start:enabled");
    assert.equal(await desktop.inputValue("#folder"), "/source/Trip");
    // Indonesian: every page text, but no name.
    await desktop.evaluate(() => localStorage.setItem("jtLang", "id"));
    sharing={folder:"/home/Read",write:true,tailscale:false,url:"http://127.0.0.1:7433/",key:"ab".repeat(24)};
    await desktop.goto("http://desktop.test/share.html");
    await desktop.waitForSelector("#running:not([hidden])");
    assert.equal(await desktop.textContent("#name"), "Read");
    assert.equal(await desktop.textContent("#mode"), "Baca dan tulis · /home/Read");
    assert.equal(await desktop.textContent("#stop"), "Berhenti berbagi");
    await desktop.screenshot({path:"target/readme/share-id.png",fullPage:true});
    picked=["/elsewhere/Pause"];
    await desktop.goto("http://desktop.test/send.html");
    await desktop.getByText("1 file, 3.0 MB").waitFor();
    assert.equal(spoken, true, "notifications follow the page's language");
    assert.equal(await desktop.textContent("#title"), "Pause");
    await desktop.getByText("Kirim ke").waitFor();
    // Every page fits the smallest window in both languages, and the way to stop
    // a share stays in view.
    const wide = [], english = [];
    const look = (p, name) => p.evaluate(() => {
      // Words that Indonesian does not use. Code and names stay as they are.
      const words = /\b(the|your|of|to|and|with|from|is|are|this|files|folders|uploads|choose|select|when|after|not|ago|left|share|folder's)\b/i;
      const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), found = [];
      while (walk.nextNode()) {
        const n = walk.currentNode, e = n.parentElement;
        if (!e.closest("[translate=no],script,style,code,pre") && e.getClientRects().length && words.test(n.data.replace("Send to Jalantol", ""))) found.push(n.data.trim());
      }
      const doc = document.documentElement;
      return { over: doc.scrollWidth - doc.clientWidth, lang: doc.lang, found: [...new Set(found)] };
    }).then((r) => {
      if (r.over > 0) wide.push(`${name} ${r.lang}: ${r.over} px too wide`);
      if (r.lang === "id") english.push(...r.found.map((t) => `${name}: ${t}`));
    });
    for (const lang of ["en", "id"]) {
      await desktop.evaluate((l) => localStorage.setItem("jtLang", l), lang);
      await desktop.setViewportSize({ width: 620, height: 560 });
      for (const name of ["setup", "share", "sync", "send"]) {
        await desktop.goto(`http://desktop.test/${name}.html`);
        await desktop.waitForTimeout(400);
        await desktop.evaluate(() => document.querySelectorAll("details").forEach((d) => (d.open = true)));
        if (name === "share") {
          assert(await desktop.evaluate(() => { const b = document.querySelector("#stop").getBoundingClientRect(); return b.top >= 0 && b.bottom <= innerHeight; }), "Stop sharing is out of view");
          await desktop.screenshot({ path: `target/readme/share-620-${lang}.png` });
        }
        await look(desktop, name);
      }
    }
    // Folders that sync by themselves are listed where syncs are set up.
    await desktop.evaluate(() => localStorage.setItem("jtLang", "en"));
    await desktop.goto("http://desktop.test/sync.html");
    await desktop.getByText("After a change and every 1 hour").waitFor();
    // How the last sync went is told, next to the button, not in its column.
    const failed = desktop.locator("#synced .sync-warn");
    assert.match(await failed.textContent(), /Last sync failed: access key refused.*Invalid access key/);
    assert((await failed.boundingBox()).width > 200, "the last sync has no room");
    await desktop.click("#synced >> text=Stop syncing");
    await desktop.waitForSelector("#syncedBox[hidden]", { state: "attached" });
    await desktop.close();
    await page.evaluate(() => localStorage.setItem("jtLang", "id"));
    await page.reload();
    await page.fill("#owner", "demo");
    await click("#login button.primary");
    await page.waitForSelector("#main:not([hidden])");
    for (const name of ["Overview", "Files", "Transfers", "History", "Backups", "Devices", "Schedules", "Storage", "Analytics", "Recovery"]) {
      await click(`[data-tab="${name}"]`);
      await page.waitForTimeout(250);
      await look(page, name);
    }
    await page.screenshot({ path: "target/readme/recovery-id.png" });
    for (const button of ["#prefs", "#new"]) {
      await click(button);
      await page.waitForTimeout(400);
      await look(page, "dialog " + button);
      await click("#close");
    }
    assert.deepEqual([...new Set(wide)], []);
    assert.deepEqual([...new Set(english)], []);
    assert.deepEqual(errors, []);
    console.log("Browser flow passed");
  } catch (e) {
    // Keep what the page showed: a one-off failure is otherwise hard to explain.
    console.log(await page.locator("body").innerText().catch(() => ""));
    await page.screenshot({ path: "target/readme/failure.png", fullPage: true }).catch(() => {});
    console.error("Browser flow failed: " + (e?.stack || e) + "\nScreenshot: target/readme/failure.png");
    process.exitCode = 1;
  } finally {
    fixture.kill();
    await browser.close();
  }
})();
