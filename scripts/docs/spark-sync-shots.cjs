// Screenshots for the DGX Spark -> Windows sync guide (Post 2).
// Every terminal command runs for real with the official Windows release
// binary against demo shares on 127.0.0.1; addresses are displayed as
// 100.64.0.10 and folders as D:\Dari-Spark and D:\Dataset.
//
//   node scripts/docs/spark-sync-shots.cjs <jalantol.exe> <out dir>
//
// Needs Windows, PLAYWRIGHT_CORE and CHROMIUM_PATH.
// Uses JALANTOL_TOKEN and a throwaway JALANTOL_STATE_DIR, so Credential
// Manager, Task Scheduler and your real data folder are left untouched.
const fs = require("node:fs"), os = require("node:os"), path = require("node:path");
const crypto = require("node:crypto");
const { spawn, execFileSync } = require("node:child_process");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");

const [releaseExe, out] = process.argv.slice(2);
if (!releaseExe || !out) throw Error("usage: spark-sync-shots.cjs <jalantol.exe> <out dir>");
const root = path.resolve(__dirname, "../..");
const work = fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-sync-shots-"));
const pcDir = path.join(work, "pc");
const exe = path.join(pcDir, "jalantol.exe");
const sparkTraining = path.join(work, "spark", "hasil-training");
const sparkDatasets = path.join(work, "spark", "datasets");
const destTraining = path.join(pcDir, "Dari-Spark");
const srcDataset = path.join(pcDir, "Dataset");
const statePc = path.join(work, "state-pc");
const stateSpark = path.join(work, "state-spark");

const KEY_RO = "ContohKunciBacaSpark2026abcdefXYZ01234";
const KEY_RW = "ContohKunciTulisSpark2026abcdefXYZ5678";
const BAD_KEY = "ContohKunciSalahSpark2026abcdefXYZ9999";
const me = os.userInfo().username;
const host = os.hostname();
const started = [];

function writeRandomFile(p, bytes) {
  const fd = fs.openSync(p, "w");
  const chunk = 1 << 20;
  let left = bytes;
  while (left > 0) {
    const n = Math.min(chunk, left);
    fs.writeSync(fd, crypto.randomBytes(n));
    left -= n;
  }
  fs.closeSync(fd);
}

function prepare() {
  fs.mkdirSync(pcDir, { recursive: true });
  fs.copyFileSync(releaseExe, exe);
  fs.mkdirSync(path.join(sparkTraining, "checkpoints"), { recursive: true });
  fs.mkdirSync(path.join(sparkTraining, "logs"), { recursive: true });
  fs.mkdirSync(path.join(sparkTraining, "samples"), { recursive: true });
  fs.mkdirSync(sparkDatasets, { recursive: true });
  fs.mkdirSync(path.join(srcDataset, "images"), { recursive: true });

  fs.writeFileSync(path.join(sparkTraining, "README.txt"), "Run 12: demo-7b fine-tune on DGX Spark\n");
  fs.writeFileSync(path.join(sparkTraining, "config.yaml"), "model: demo-7b\nbatch_size: 32\nlearning_rate: 0.0003\nsteps: 20000\n");
  // Realistic checkpoint sizes: 120 MiB and 40 MiB (fast on loopback, big enough for delta sync).
  writeRandomFile(path.join(sparkTraining, "checkpoints", "model-step-8000.safetensors"), 24 << 20);
  writeRandomFile(path.join(sparkTraining, "checkpoints", "model-step-12000.safetensors"), 80 << 20);
  for (let i = 1; i <= 2001; i++) {
    const step = String(i).padStart(5, "0");
    const loss = (2.5 / Math.sqrt(i) + 0.38).toFixed(4);
    fs.writeFileSync(path.join(sparkTraining, "logs", `step-${step}.json`), `{"step":${i * 6},"loss":${loss},"lr":0.0003}\n`);
  }
  for (let i = 1; i <= 24; i++) {
    const idx = String(i).padStart(2, "0");
    writeRandomFile(path.join(sparkTraining, "samples", `sample-${idx}.png`), 150_000);
  }

  // Dataset on Windows PC to push to Spark
  const lines = ["file,label"];
  for (let i = 1; i <= 40; i++) {
    const idx = String(i).padStart(3, "0");
    writeRandomFile(path.join(srcDataset, "images", `foto-${idx}.jpg`), 80_000);
    lines.push(`images/foto-${idx}.jpg,${i % 2 === 0 ? "kucing" : "anjing"}`);
  }
  fs.writeFileSync(path.join(srcDataset, "labels.csv"), lines.join("\n") + "\n");
}

function serve(folder, port, key, write = false) {
  const args = ["serve", folder, "--port", String(port)];
  if (write) args.push("--write");
  const env = { ...process.env, JALANTOL_TOKEN: key, JALANTOL_STATE_DIR: stateSpark };
  const p = spawn(exe, args, { env, stdio: ["ignore", "pipe", "pipe"] });
  started.push(p);
  return new Promise((resolve, reject) => {
    let text = "";
    p.stdout.on("data", (d) => {
      text += d;
      if (text.includes("Press Ctrl+C")) resolve(p);
    });
    p.on("exit", (c) => reject(new Error("serve exited " + c + ": " + text)));
  });
}

const clean = (s) => s.replace(/\r/g, "")
  .replaceAll("127.0.0.1:7533", "100.64.0.10")
  .replaceAll("127.0.0.1:7534", "100.64.0.10:7434")
  .replaceAll(destTraining, "D:\\Dari-Spark")
  .replaceAll(srcDataset, "D:\\Dataset")
  .replaceAll(pcDir, "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol")
  .replaceAll(process.env.LOCALAPPDATA, "C:\\Users\\nama\\AppData\\Local")
  .replace(/^\n+|\s+$/g, "");

function check(s) {
  for (const bad of [host, work, os.homedir(), os.tmpdir()]) {
    if (bad && bad.length > 2 && s.toLowerCase().includes(bad.toLowerCase())) {
      throw Error("a picture would show private text (" + bad + "):\n" + s);
    }
  }
  if (me && me.length > 2 && me.toLowerCase() !== "user" && s.toLowerCase().includes(me.toLowerCase())) {
    throw Error("a picture would show private text (" + me + "):\n" + s);
  }
  if (s.toLowerCase().includes("\\users\\" + me.toLowerCase())) {
    throw Error("a picture would show home folder for " + me + ":\n" + s);
  }
  return s.split("\n").map((l) => l.trimEnd()).join("\n");
}

function ps(cmd, token) {
  const env = { ...process.env, JALANTOL_STATE_DIR: statePc };
  if (token) env.JALANTOL_TOKEN = token;
  else delete env.JALANTOL_TOKEN;
  try {
    return execFileSync("powershell.exe", ["-NoProfile", "-Command", cmd], {
      cwd: pcDir,
      env,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (e) {
    return (e.stdout || "") + (e.stderr || "");
  }
}

async function terminal(browser, name, blocks, width = 1080) {
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  const body = blocks.map(([cmd, output]) =>
    `<div><span class="p">PS C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol&gt;</span> <span class="c">${esc(cmd)}</span></div>` +
    (output ? `<pre>${esc(output)}</pre>` : "")
  ).join("");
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
  const sRo = await serve(sparkTraining, 7533, KEY_RO, false);
  const sRw = await serve(sparkDatasets, 7534, KEY_RW, true);
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const log = {};
  try {
    // 1. ls
    const ls1 = check(clean(ps(".\\jalantol.exe ls 127.0.0.1:7533", KEY_RO)));
    const ls2 = check(clean(ps(".\\jalantol.exe ls 127.0.0.1:7533 checkpoints", KEY_RO)));
    log.ls = { ls1, ls2 };
    await terminal(browser, "01-ls-isi-share.png", [
      [".\\jalantol.exe ls 100.64.0.10", ls1],
      [".\\jalantol.exe ls 100.64.0.10 checkpoints", ls2],
    ]);

    // 2. sync --dry-run
    const dry = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${destTraining}' --dry-run | Select-Object -Last 6`, KEY_RO)));
    log.dry = dry;
    await terminal(browser, "02-sync-dry-run.png", [
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark --dry-run | Select-Object -Last 6", dry],
    ]);

    // 3. First sync + second sync (identical)
    const sync1 = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${destTraining}' 2>&1 | ForEach-Object { "$_" } | Select-Object -Last 4`, KEY_RO)));
    const sync2 = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${destTraining}' 2>&1 | ForEach-Object { "$_" }`, KEY_RO)));
    log.first = { sync1, sync2 };
    await terminal(browser, "03-sync-pertama.png", [
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark | Select-Object -Last 4", sync1],
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark", sync2],
    ]);

    // 4. Checkpoint updated + new log: without --replace, then with --replace (DELTA)
    const ckpt = path.join(sparkTraining, "checkpoints", "model-step-12000.safetensors");
    const fd = fs.openSync(ckpt, "r+");
    fs.writeSync(fd, crypto.randomBytes(2 << 20), 0, 2 << 20, 30 << 20);
    fs.closeSync(fd);
    fs.writeFileSync(path.join(sparkTraining, "logs", "step-02002.json"), '{"step":12012,"loss":0.4352,"lr":0.0003}\n');

    const skipOut = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${destTraining}' 2>&1 | ForEach-Object { "$_" }`, KEY_RO)));
    const repOut = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${destTraining}' --replace 2>&1 | ForEach-Object { "$_" }`, KEY_RO)));
    log.delta = { skipOut, repOut };
    await terminal(browser, "04-sync-replace-delta.png", [
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark", skipOut],
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark --replace", repOut],
    ]);

    // 5. Push dataset from Windows to Spark (port 7434)
    const pushOut = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7534 '${srcDataset}' --push 2>&1 | ForEach-Object { "$_" } | Select-Object -Last 4`, KEY_RW)));
    log.push = pushOut;
    await terminal(browser, "05-sync-push.png", [
      [".\\jalantol.exe sync 100.64.0.10:7434 D:\\Dataset --push | Select-Object -Last 4", pushOut],
    ]);

    // 6. Errors: wrong key (401) and push to read-only share
    const errKey = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${destTraining}' 2>&1 | ForEach-Object { "$_" }`, BAD_KEY)));
    const errRo = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${srcDataset}' --push 2>&1 | ForEach-Object { "$_" }`, KEY_RO)));
    log.errors = { errKey, errRo };
    await terminal(browser, "06-error-kunci-dan-read-only.png", [
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark", errKey],
      [".\\jalantol.exe sync 100.64.0.10 D:\\Dataset --push", errRo],
    ]);

    // 7. NEW: --max-change safeguard when a script accidentally overwrites >50% of files on Spark
    // Overwrite all 24 samples + config + README + 1200 logs to exceed 50% of 2030 files
    for (let i = 1; i <= 1200; i++) {
      const step = String(i).padStart(5, "0");
      fs.writeFileSync(path.join(sparkTraining, "logs", `step-${step}.json`), `{"corrupted":true}\n`);
    }
    const maxChgOut = check(clean(ps(`.\\jalantol.exe sync 127.0.0.1:7533 '${destTraining}' --replace --max-change 50 2>&1 | ForEach-Object { "$_" }; "Kode keluar: $LASTEXITCODE"`, KEY_RO)));
    log.maxChange = maxChgOut;
    await terminal(browser, "07-sync-max-change.png", [
      ['.\\jalantol.exe sync 100.64.0.10 D:\\Dari-Spark --replace --max-change 50; "Kode keluar: $LASTEXITCODE"', maxChgOut],
    ]);

    // 8. NEW: Desktop Sync a folder tab configured for DGX Spark -> Windows
    const syncApp = await browser.newPage({ viewport: { width: 1130, height: 860 }, colorScheme: "light" });
    await syncApp.addInitScript(([res]) => {
      window.__TAURI__ = {
        core: {
          invoke: async (cmd) => {
            if (cmd === "sync_status") return {
              available: true, locked: false, running: false,
              saved: { host: "100.64.0.10", folder: "D:\\Dari-Spark", mode: "get", delete: false, replace: true },
            };
            if (cmd === "sync_key_status") return "A key for 100.64.0.10:7433 is stored in Windows Credential Manager (fingerprint 03dcd41308e1).";
            if (cmd === "sync_schedule") return "Scheduled Jalantol\\Sync 100.64.0.10 to Dari-Spark\nLast sync: ok at 2026-12-25 08:00:04";
            if (cmd === "run_sync") return res;
            return null;
          },
        },
      };
    }, [{
      ok: true,
      out: repOut,
      err: "",
      conflicts: [],
    }]);
    await syncApp.goto("file:///" + path.join(root, "web", "drive", "sync.html").replace(/\\/g, "/"));
    await syncApp.waitForTimeout(500);
    await syncApp.click("#run");
    await syncApp.waitForTimeout(400);
    await syncApp.evaluate(() => document.activeElement?.blur());
    check(clean(await syncApp.evaluate(() => document.body.innerText + [...document.querySelectorAll("input")].map((i) => i.value).join("\n"))));
    await syncApp.screenshot({ path: path.join(out, "08-desktop-sync-spark.png"), fullPage: true });
    await syncApp.close();

    fs.writeFileSync(path.join(out, "spark-sync-shots.json"), JSON.stringify(log, null, 2));
    console.log("spark-sync-shots done");
  } finally {
    await browser.close();
    for (const p of started) if (p.exitCode === null) p.kill();
    await new Promise((r) => setTimeout(r, 600));
    fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
  }
})().catch((e) => {
  console.error(e);
  for (const p of started) if (p.exitCode === null) p.kill();
  process.exit(1);
});
