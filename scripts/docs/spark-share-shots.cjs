// Screenshots for the always-on Spark share guide. Every Windows-side command
// runs for real against shares served by a Jalantol release build on this PC;
// only the displayed address (127.0.0.1:7533 -> 100.64.0.10) and folders change.
// Windows only. It creates a real Task Scheduler task and a Credential Manager
// entry under the test name 127.0.0.1:7533, and removes both at the end.
// Usage: node scripts/docs/spark-share-shots.cjs <jalantol.exe> <out dir>
const fs = require("node:fs"), os = require("node:os"), path = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_CORE);
const { spawn, execFileSync } = require("node:child_process");
const [release, out] = process.argv.slice(2);
const root = path.resolve(__dirname, "../..");
// A fresh folder for the demo share and the "PC" side, removed at the end.
const work = fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-shots-"));
const exe = path.join(work, "pc", "jalantol.exe");
const share = path.join(work, "spark", "hasil-training");
const dest = path.join(work, "pc", "Dari-Spark");
const RUN = "powershell -NoProfile -ExecutionPolicy Bypass -File .\\test-sync.ps1; \"Kode keluar: $LASTEXITCODE\"";
const SHOWN = RUN.replace("test-sync", "sync-spark");
const FIXED = "ContohKunciTetapSpark2026abcdefXYZ0123";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const started = [];

// The demo training folder, the scheduled-sync script from the guide and its
// key file (DPAPI, this account only), all under the work folder.
function prepare() {
  const pc = path.join(work, "pc");
  fs.mkdirSync(pc, { recursive: true });
  fs.copyFileSync(release, exe);
  fs.mkdirSync(path.join(share, "checkpoints"), { recursive: true });
  fs.mkdirSync(path.join(share, "logs"), { recursive: true });
  fs.writeFileSync(path.join(share, "config.yaml"), "model: demo-7b\nbatch_size: 32\nlearning_rate: 0.0003\nsteps: 20000\n");
  // Small enough to write quickly; big enough that the delta sync shows.
  for (const [name, mib] of [["model-step-8000.safetensors", 12], ["model-step-12000.safetensors", 40]]) {
    const fd = fs.openSync(path.join(share, "checkpoints", name), "w");
    for (let i = 0; i < mib; i++) fs.writeSync(fd, require("node:crypto").randomBytes(1 << 20));
    fs.closeSync(fd);
  }
  for (let i = 1; i <= 2002; i++) {
    const step = String(i).padStart(5, "0");
    const loss = (2.5 / Math.sqrt(i) + 0.38).toFixed(4);
    fs.writeFileSync(path.join(share, "logs", `step-${step}.json`), `{"step":${i * 6},"loss":${loss},"lr":0.0003}\n`);
  }
  const script = [
    "# sync-spark.ps1: satu putaran sync dari Spark ke PC ini.",
    "# Key dibaca dari file yang dienkripsi Windows (DPAPI) untuk akun ini saja.",
    '$Spark  = "127.0.0.1:7533"',
    `$Tujuan = "${dest}"`,
    `$Folder = "${pc}"`,
    '$Log    = "$Folder\\sync-spark.log"',
    "",
    "# Log tidak dibiarkan membengkak: sisakan 2.000 baris terakhir.",
    "if ((Test-Path $Log) -and (Get-Item $Log).Length -gt 1MB) {",
    "    (Get-Content $Log -Tail 2000) | Set-Content $Log -Encoding utf8",
    "}",
    "",
    '$key = Import-Clixml "$Folder\\spark-key.xml"',
    "$env:JALANTOL_TOKEN = [Net.NetworkCredential]::new('', $key).Password",
    `"[$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')] Sync dimulai" | Add-Content $Log -Encoding utf8`,
    '& "$Folder\\jalantol.exe" sync $Spark $Tujuan --replace 2>&1 |',
    '    ForEach-Object { "$_" } | Add-Content $Log -Encoding utf8',
    "$hasil = $LASTEXITCODE",
    "Remove-Item Env:JALANTOL_TOKEN",
    `"[$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')] Selesai, kode $hasil" | Add-Content $Log -Encoding utf8`,
    "exit $hasil",
    "",
  ].join("\r\n");
  fs.writeFileSync(path.join(pc, "test-sync.ps1"), "\ufeff" + script);
  execFileSync("powershell.exe", ["-NoProfile", "-Command",
    `ConvertTo-SecureString '${FIXED}' -AsPlainText -Force | Export-Clixml '${path.join(pc, "spark-key.xml")}'`]);
}

const show = (s) => s.replace(/\r/g, "")
  .replaceAll("sync 127.0.0.1:7533", "sync 100.64.0.10")
  .replaceAll("127.0.0.1:7533", "100.64.0.10:7433")
  .replaceAll(dest, "D:\\Dari-Spark")
  .replaceAll(path.join(work, "pc"), "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol")
  .replaceAll("127.0.0.1-7533", "100.64.0.10")
  .replaceAll(process.env.LOCALAPPDATA, "C:\\Users\\nama\\AppData\\Local")
  .replace(/^\n+|\s+$/g, "");

function serve(key) {
  const env = { ...process.env };
  delete env.JALANTOL_TOKEN;
  if (key) env.JALANTOL_TOKEN = key;
  const p = spawn(exe, ["serve", share, "--port", "7533"], { env, stdio: ["ignore", "pipe", "pipe"] });
  started.push(p);
  return new Promise((resolve, reject) => {
    let text = "";
    p.stdout.on("data", (d) => {
      text += d;
      const m = text.match(/Access key: (\w+)/);
      if (text.includes("Press Ctrl+C")) resolve({ p, key: key || (m ? m[1] : ""), banner: text });
    });
    p.on("exit", (c) => reject(new Error("serve exited " + c + text)));
  });
}
const stop = (p) => new Promise((r) => { if (p.exitCode !== null) return r(); p.once("exit", r); p.kill(); });

// Starts `sync --every`, collecting what it prints; returns helpers to wait on it.
function every(key, seconds) {
  const env = { ...process.env, JALANTOL_TOKEN: key };
  const p = spawn(exe, ["sync", "127.0.0.1:7533", dest, "--replace", "--every", String(seconds)], { env });
  started.push(p);
  let text = "";
  p.stdout.on("data", (d) => (text += d));
  p.stderr.on("data", (d) => (text += d));
  const until = async (pred, ms = 120000) => {
    for (let t = 0; t < ms; t += 200) { if (pred(text)) return; await sleep(200); }
    throw new Error("timeout waiting; got:\n" + text);
  };
  const count = (s) => text.split(s).length - 1;
  return { p, until, count, text: () => text };
}

const ps = (script) => {
  try {
    return execFileSync("powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script],
      { cwd: path.join(work, "pc"), encoding: "utf8" });
  } catch (e) { return e.stdout; }
};

async function terminal(browser, name, blocks, width = 1100) {
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  const body = blocks.map(([cmd, output]) =>
    `<div><span class="p">PS C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol&gt;</span> <span class="c">${esc(cmd)}</span></div>` +
    (output ? `<pre>${esc(output)}</pre>` : "")).join("");
  const page = await browser.newPage({ viewport: { width, height: 200 } });
  await page.setContent(`<!doctype html><style>
    body{margin:0;background:#1f1f1f;font-family:"Segoe UI",sans-serif}
    .w{margin:14px;border-radius:8px;overflow:hidden;box-shadow:0 8px 24px #0008;border:1px solid #444}
    .t{background:#2b2b2b;color:#ddd;font-size:13px;padding:8px 14px;display:flex;justify-content:space-between}
    .t b{font-weight:400}.t i{font-style:normal;letter-spacing:14px;color:#aaa}
    .s{background:#012456;color:#eee;font:14px/1.45 "Cascadia Mono",Consolas,monospace;padding:12px 16px 16px}
    pre{margin:0 0 8px;font:inherit;white-space:pre-wrap}.p{color:#eee}.c{color:#ffff66}
  </style><div class="w"><div class="t"><b>Windows PowerShell</b><i>–▢✕</i></div><div class="s">${body}</div></div>`);
  const box = await page.locator(".w").boundingBox();
  await page.setViewportSize({ width, height: Math.ceil(box.height + 28) });
  await page.screenshot({ path: path.join(out, name) });
  await page.close();
}

(async () => {
  fs.mkdirSync(out, { recursive: true });
  prepare();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const log = {};
  try {
    const cmd = ".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark --replace --every 10";
    // 1. A share with a fresh key per start: pre-sync first so the picture stays compact,
    //    then the loop stops after a restart with a new key.
    let a = await serve();
    execFileSync(exe, ["sync", "127.0.0.1:7533", dest], { env: { ...process.env, JALANTOL_TOKEN: a.key }, stdio: "ignore" });
    let s = every(a.key, 10);
    await s.until((t) => t.includes("Next sync at"));
    await stop(a.p);
    const b = await serve();
    log.keys = [a.key, b.key];
    await s.until((t) => s.p.exitCode !== null);
    await stop(b.p);
    log.random = s.text();
    await terminal(browser, "01-sync-berhenti-kunci-baru.png", [[cmd, show(s.text())]]);

    // 2. A fixed key: the loop rides out the restart.
    a = await serve(FIXED);
    s = every(FIXED, 10);
    await s.until((t) => t.includes("Next sync at"));
    await stop(a.p);
    await s.until((t) => t.includes("Next attempt in"));
    a = await serve(FIXED);
    log.banner = a.banner;
    await s.until((t) => s.count("Next sync at") >= 2, 180000);
    await stop(s.p);
    log.fixed = s.text();
    await terminal(browser, "02-sync-bertahan-restart.png", [[cmd, show(s.text())]]);

    // 3. The scheduled script, by hand, then its log.
    fs.rmSync(path.join(work, "pc", "sync-spark.log"), { force: true });
    const ckpt = path.join(share, "checkpoints", "model-step-12000.safetensors");
    const fd = fs.openSync(ckpt, "r+");
    fs.writeSync(fd, require("node:crypto").randomBytes(1 << 20), 0, 1 << 20, 20 << 20);
    fs.closeSync(fd);
    fs.writeFileSync(path.join(share, "logs", "step-02003.json"), '{"step":12024,"loss":0.4391,"lr":0.0003}\n');
    const run = show(ps(RUN));
    const tail = show(ps("Get-Content .\\sync-spark.log -Tail 8"));
    await terminal(browser, "03-script-sync-manual.png", [
      [SHOWN, run],
      ["Get-Content .\\sync-spark.log -Tail 8", tail],
    ]);

    // 4. The same script while the Spark share is down.
    await stop(a.p);
    const failed = show(ps(RUN));
    const tail2 = show(ps("Get-Content .\\sync-spark.log -Tail 3"));
    await terminal(browser, "04-script-sync-gagal.png", [
      [SHOWN, failed],
      ["Get-Content .\\sync-spark.log -Tail 3", tail2],
    ]);

    // 5. The 0.8.3 way: store the key, schedule the sync, check it.
    a = await serve(FIXED);
    const J = "& '" + exe + "'";
    const saved = show(ps(`'${FIXED}' | ${J} key save 127.0.0.1:7533 2>&1 | ForEach-Object { "$_" }`));
    const status = show(ps(`${J} key status 127.0.0.1:7533`));
    await terminal(browser, "05-key-save.png", [
      [".\\jalantol.exe key save 100.64.0.10", saved],
      [".\\jalantol.exe key status 100.64.0.10", status],
    ]);
    const sched = show(ps(`${J} sync 127.0.0.1:7533 '${dest}' --replace --schedule 1h 2>&1 | ForEach-Object { "$_" }`));
    await terminal(browser, "06-schedule.png", [[".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark --replace --schedule 1h", sched]]);
    const logFile = sched.split("\n").find((l) => l.startsWith("Log: ")).slice(5).replace("C:\\Users\\nama\\AppData\\Local", process.env.LOCALAPPDATA).replace("100.64.0.10", "127.0.0.1-7533");
    const task = sched.split("\n")[0].replace(/^Scheduled /, "").replace(/: every.*/, "").replace("100.64.0.10", "127.0.0.1-7533");
    fs.rmSync(logFile, { force: true });
    fs.writeFileSync(path.join(share, "logs", "step-02004.json"), '{"step":12036,"loss":0.4388,"lr":0.0003}\n');
    execFileSync("schtasks.exe", ["/Run", "/TN", task]);
    for (let i = 0; i < 120 && !(fs.existsSync(logFile) && fs.readFileSync(logFile, "utf8").includes("Finished")); i++) await sleep(500);
    await sleep(1500);
    const st = show(ps(`${J} sync 127.0.0.1:7533 '${dest}' --schedule-status`));
    const lg = show(ps(`Get-Content -Encoding utf8 '${logFile}'`));
    await terminal(browser, "07-schedule-status.png", [
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark --schedule-status", st],
      [".\\jalantol.exe schedules", show(ps(`${J} schedules`))],
    ]);

    // 5b. Show what the compact --quiet log and a failed --schedule-status look like.
    await stop(a.p);
    execFileSync("schtasks.exe", ["/Run", "/TN", task]);
    for (let i = 0; i < 120 && (fs.readFileSync(logFile, "utf8").split("Finished:").length - 1) < 2; i++) await sleep(500);
    await sleep(1500);
    const stFail = show(ps(`${J} sync 127.0.0.1:7533 '${dest}' --schedule-status`));
    const lgBoth = show(ps(`Get-Content -Encoding utf8 '${logFile}'`));
    const shownLogPath = show(logFile);
    await terminal(browser, "08-schedule-log-dan-gagal.png", [
      [`Get-Content -Encoding utf8 ${shownLogPath}`, lgBoth],
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark --schedule-status", stFail],
    ]);

    // 5c. Desktop app Sync a folder tab with hourly background sync enabled.
    const syncApp = await browser.newPage({ viewport: { width: 1130, height: 930 }, colorScheme: "light" });
    await syncApp.addInitScript(([stText]) => {
      window.__TAURI__ = {
        core: {
          invoke: async (cmd) => {
            if (cmd === "sync_status") return {
              available: true, locked: false, running: false,
              saved: { host: "100.64.0.10", folder: "D:\\Dari-Spark", mode: "get", delete: false, replace: true },
            };
            if (cmd === "sync_key_status") return "A key for 100.64.0.10:7433 is stored in Windows Credential Manager (fingerprint 03dcd41308e1).";
            if (cmd === "sync_schedule") return stText;
            return null;
          },
        },
      };
    }, [st]);
    await syncApp.goto("file:///" + path.join(root, "web", "drive", "sync.html").replace(/\\/g, "/"));
    await syncApp.waitForTimeout(500);
    await syncApp.evaluate(() => document.activeElement?.blur());
    await syncApp.screenshot({ path: path.join(out, "09-desktop-schedule.png") });
    await syncApp.close();

    log.schedule = { saved, status, sched, st, lg, stFail, lgBoth };
    fs.rmSync(logFile, { force: true });

    // 6. A key that is too short is refused before the share starts.
    log.short = ps(`$env:JALANTOL_TOKEN='rahasia123'; & '${exe}' serve '${share}' --port 7533 2>&1 | ForEach-Object { "$_" }`);
    fs.writeFileSync(path.join(out, "log.json"), JSON.stringify(log, null, 2));
    console.log("shots done");
  } finally {
    await browser.close();
    for (const p of started) if (p.exitCode === null) p.kill();
    // The test-named schedule and stored key go even when a step failed.
    const J = "& '" + exe + "'";
    ps(`${J} sync 127.0.0.1:7533 '${dest}' --unschedule; ${J} key forget 127.0.0.1:7533`);
    await sleep(1000);
    fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
  }
})().catch((e) => { console.error(e); for (const p of started) if (p.exitCode === null) p.kill(); process.exit(1); });
