const fs = require("node:fs"),
  assert = require("node:assert/strict");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
const { spawn } = require("node:child_process");
const { createInterface } = require("node:readline");
(async () => {
  const bin = process.argv[2];
  const fixture = spawn(bin, ["dashboard_fixture", "--ignored", "--nocapture"], {
    windowsHide: true,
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
    await click("#login button");
    await page.getByText(/Invalid key/).waitFor();
    await page.fill("#owner", "demo");
    await click("#login button");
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
    await click("[data-op=inspect]");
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
      if (!/^((setup|share)\.(html|js|css)|index\.html|(drive|workspace)\.(js|css)|(tokens|components)\.css|storage\.js)$/.test(name)) return route.abort();
      await route.fulfill({path:"web/drive/"+name});
    });
    let signedIn=false, port=0, locked=false, startup=false, sharing=null, opened=false, saved=null;
    const paths=["/source","/restore","/shared"];
    await desktop.exposeFunction("invoke",async (cmd,args={})=>{
      switch(cmd) {
        case "diagnostics": return {available:true,device:"studio",signedIn,port,locked,startup,restarts:0};
        case "startup": startup=args.enable; return;
        case "pick": assert.equal(args.purpose,["source","restore","share"][3-paths.length]); return paths.shift();
        case "connect_google": assert.equal(args.path,"/test.json"); signedIn=true; return;
        case "start_drive":
          assert.deepEqual(args.config,{device:"studio",source:"/source",restore:"/restore",encrypt:false,peers:[]});
          port=7543;return;
        case "unlock":locked=false;return;
        case "share_status": {
          const running=sharing&&(locked?{folder:sharing.folder,write:sharing.write,tailscale:sharing.tailscale}:sharing);
          return {running,starting:false,notice:"",saved:locked?null:saved,locked,windows:true,available:true};
        }
        case "share_activity": return;
        case "start_share":
          assert(!locked);
          assert.deepEqual(args.options,{folder:"/shared",write:true,tailscale:false});
          assert(!sharing);
          saved=args.options;
          sharing={...args.options,url:"http://127.0.0.1:7433/",key:"ab".repeat(24)};
          return sharing;
        case "stop_share": sharing=null; return;
        case "open_share": assert(sharing); opened=true; return;
        case "drive_request":
          if(args.body.op==="login")return {session:"desktop"};
          if(args.body.op==="lock"){locked=true;return {};}
          assert(!locked);
          return (await page.request.post(url+"/api",{headers:{Authorization:"Bearer demo"},data:args.body})).json();
        default:throw Error(cmd);
      }
    });
    await desktop.addInitScript(()=>{
      window.__TAURI__={core:{invoke:window.invoke},webview:{getCurrentWebview:()=>({
        onDragDropEvent:cb=>{window.drop=cb;}
      })}};
    });
    await desktop.goto("http://desktop.test/setup.html");
    await desktop.waitForSelector("#sign:enabled");
    await desktop.screenshot({path:"target/readme/setup.png",fullPage:true});
    await desktop.evaluate(()=>window.drop({payload:{type:"drop",paths:["/test.json"]}}));
    await desktop.waitForSelector("#verified");
    for(const selector of ["#chooseSource","#chooseRestore","#startup","#start"]) await desktop.click(selector);
    await desktop.waitForSelector("#main");
    assert(startup);
    // The desktop dashboard links to folder sharing; a browser one does not.
    assert(await desktop.locator("#shareFolder").isVisible());
    assert(!(await page.locator("#shareFolder").isVisible()));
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
    await desktop.check("#write");
    await desktop.click("#start");
    await desktop.waitForSelector("#running:not([hidden])");
    assert.equal(await desktop.inputValue("#url"), "http://127.0.0.1:7433/");
    assert.equal(await desktop.getAttribute("#key", "type"), "password");
    await desktop.click("#reveal");
    assert.equal(await desktop.getAttribute("#key", "type"), "text");
    await desktop.click("#open");
    assert(opened);
    // Leaving the window hides the key; coming back to a locked desktop hides
    // the address and key at once, without waiting for the next poll, but
    // still allows stopping.
    await desktop.evaluate(() => dispatchEvent(new Event("blur")));
    assert.equal(await desktop.getAttribute("#key", "type"), "password");
    locked=true;
    await desktop.evaluate(() => dispatchEvent(new Event("focus")));
    await desktop.waitForSelector("#lockedStop:not([hidden])", {timeout:2000});
    assert.equal(await desktop.inputValue("#key"), "");
    assert(!(await desktop.content()).includes("ab".repeat(24)));
    await desktop.click("#lockedStop");
    await desktop.waitForSelector("#lockedStop[hidden]", {state:"attached"});
    assert(!sharing);
    await desktop.click("#unlock");
    await desktop.waitForSelector("#setup:not([hidden])");
    // The last folder and options are offered again, also after an unlock.
    locked=true;
    await desktop.reload();
    await desktop.waitForSelector("#locked:not([hidden])");
    await desktop.click("#unlock");
    await desktop.waitForSelector("#start:enabled");
    assert.equal(await desktop.inputValue("#folder"), "/shared");
    assert(await desktop.isChecked("#write"));
    await desktop.close();
    assert.deepEqual(errors, []);
    console.log("Browser flow passed");
  } catch (e) {
    console.log(await page.locator("body").innerText());
    throw e;
  } finally {
    fixture.kill();
    await browser.close();
  }
})();
