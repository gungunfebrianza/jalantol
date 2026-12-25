// Captures the ransomware post's screenshots: the repository's dashboard
// fixture (real agent code, encrypted catalog, simulated Google Drive with real
// upload times) and the debug CLI pointed at the same simulated Drive.
// Nothing touches a real Google account, keyring or Jalantol data folder.
// Usage:
//   node scripts/docs/ransomware-shots.cjs <fixture test exe> <debug jalantol.exe> <out>
//   node scripts/docs/ransomware-shots.cjs --extra-only <jalantol.exe> <out>
const fs = require("node:fs"),
  os = require("node:os"),
  net = require("node:net"),
  path = require("node:path"),
  crypto = require("node:crypto");
const { chromium } = require(process.env.PLAYWRIGHT_CORE);
const { spawn, execFileSync } = require("node:child_process");
const { createInterface } = require("node:readline");

const extraOnly = process.argv[2] === "--extra-only";
const [fixtureExe, cli, out] = extraOnly
  ? [null, process.argv[3], process.argv[4]]
  : process.argv.slice(2);
const shot = (name) => path.join(out, name);
const SHOWN_SOURCE = "D:\\Dokumen Penting", SHOWN_RESTORE = "D:\\Pulihan";
const HOME = "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol";
const log = (...a) => console.log(...a);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const NOTE = "BACA-INI-UNTUK-MEMULIHKAN-FILE.txt";

const ps = (cmd, cwd, env = {}) =>
  execFileSync("powershell.exe", ["-NoProfile", "-Command", cmd], { cwd, env: { ...process.env, ...env }, encoding: "utf8" })
    .replace(/\r/g, "").replace(/^\n+|\s+$/g, "");

async function terminal(browser, name, prompt, blocks, width = 1000) {
  for (const text of [prompt, ...blocks.flat()])
    if (/[A-Z]:\\Users\\(?!nama\\)|AppData\\Local\\Temp|\.tmp[A-Za-z0-9]{6}/.test(text)) throw Error(name + ": private path left in: " + text);
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  const body = blocks
    .map(([cmd, output]) =>
      (cmd.startsWith("#") ? `<div class="m">${esc(cmd)}</div>` :
        `<div><span class="p">PS ${esc(prompt)}&gt;</span> <span class="c">${esc(cmd)}</span></div>`) +
      (output ? `<pre>${esc(output)}</pre>` : ""))
    .join("");
  const page = await browser.newPage({ viewport: { width, height: 200 }, deviceScaleFactor: 1 });
  await page.setContent(`<!doctype html><style>
    body{margin:0;background:#1f1f1f;font-family:"Segoe UI",sans-serif}
    .w{margin:14px;border-radius:8px;overflow:hidden;box-shadow:0 8px 24px #0008;border:1px solid #444}
    .t{background:#2b2b2b;color:#ddd;font-size:13px;padding:8px 14px;display:flex;justify-content:space-between}
    .t b{font-weight:400}.t i{font-style:normal;letter-spacing:14px;color:#aaa}
    .s{background:#012456;color:#eee;font:14px/1.45 "Cascadia Mono",Consolas,monospace;padding:12px 16px 16px}
    pre{margin:0 0 8px;font:inherit;white-space:pre-wrap}.p{color:#eee}.c{color:#ffff66}.m{color:#8fd18f}
  </style><div class="w"><div class="t"><b>Windows PowerShell</b><i>–▢✕</i></div><div class="s">${body}</div></div>`);
  const box = await page.locator(".w").boundingBox();
  await page.setViewportSize({ width, height: Math.ceil(box.height + 28) });
  await page.screenshot({ path: shot(name) });
  await page.close();
}

async function lines(child, want) {
  const got = {};
  for await (const line of createInterface({ input: child.stdout })) {
    for (const k of want) if (line.startsWith(k + " ")) got[k] = line.slice(k.length + 1).trim();
    if (want.every((k) => got[k])) break;
  }
  return got;
}

const FILES = [
  ["Administrasi/KTP-scan.pdf", 412_000, new Date(2026, 2, 3, 9, 12)],
  ["Administrasi/Kartu-Keluarga.pdf", 388_000, new Date(2026, 2, 3, 9, 15)],
  ["Pajak/SPT-Tahunan-2025.pdf", 256_000, new Date(2026, 2, 28, 20, 41)],
  ["Foto Keluarga/2026/lebaran-01.jpg", 3_100_000, new Date(2026, 2, 31, 10, 5)],
  ["Foto Keluarga/2026/lebaran-02.jpg", 2_870_000, new Date(2026, 2, 31, 10, 7)],
  ["Kerja/Laporan-Q3.docx", 184_000, new Date(2026, 9, 2, 16, 45)],
  ["Kerja/Anggaran-2027.xlsx", 96_000, new Date(2026, 11, 20, 11, 18)],
];

function seed(root, keep) {
  for (const [rel, size, when] of FILES) {
    const p = path.join(root, rel);
    fs.mkdirSync(path.dirname(p), { recursive: true });
    const bytes = crypto.randomBytes(size);
    fs.writeFileSync(p, bytes);
    fs.utimesSync(p, when, when);
    const k = path.join(keep, rel);
    fs.mkdirSync(path.dirname(k), { recursive: true });
    fs.writeFileSync(k, bytes);
  }
}

// A harmless stand-in for ransomware: every file's content is replaced with
// noise in place, and a note is left. Only the fixture's own temporary folder.
function attack(root) {
  for (const [rel, size] of FILES) fs.writeFileSync(path.join(root, rel), crypto.randomBytes(size + 512));
  fs.writeFileSync(path.join(root, NOTE),
    "SIMULASI UNTUK ARTIKEL INI. Bukan ransomware sungguhan.\r\n" +
    "Semua file kamu sudah dienkripsi. Untuk mendapatkannya kembali,\r\n" +
    "kirim tebusan ke alamat di bawah ini dalam 72 jam...\r\n");
}

// RFC 3339 in Western Indonesia Time, to the second.
function wib(date) {
  const t = new Date(date.getTime() + 7 * 3600 * 1000).toISOString().slice(0, 19);
  return t + "+07:00";
}

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, "127.0.0.1", () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
    srv.on("error", reject);
  });
}

function runCli(cliPath, args, env) {
  try {
    const stdout = execFileSync(cliPath, args, {
      env: { ...process.env, ...env },
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
    });
    return { code: 0, text: stdout.replace(/\r/g, "").trim() };
  } catch (e) {
    const merged = [e.stdout, e.stderr]
      .filter(Boolean)
      .map((b) => b.toString("utf8"))
      .join("\n")
      .replace(/\r/g, "")
      .trim();
    return { code: typeof e.status === "number" ? e.status : 1, text: merged };
  }
}

async function waitPort(port) {
  for (let i = 0; i < 60; i++) {
    const ok = await new Promise((resolve) => {
      const sock = net.connect(port, "127.0.0.1");
      sock.once("connect", () => { sock.destroy(); resolve(true); });
      sock.once("error", () => { sock.destroy(); resolve(false); });
    });
    if (ok) return;
    await sleep(150);
  }
  throw Error("demo share did not start on port " + port);
}

// Captures supplemental CLI + Desktop screenshots:
//   12-restore-kit-desktop.png   (Desktop GUI recovery from .jtkit on a clean PC)
//   13-sync-max-change-berhenti.png (Real CLI sync --max-change 30 exit code 5)
//   14-desktop-sync-safety-limit.png (Desktop Sync Safety limit + .jalantol-trash)
//   15-trash-list-restore.png    (Real CLI jalantol trash list + trash restore)
async function captureExtras(browser, cliPath, work, procs) {
  const repoRoot = path.resolve(__dirname, "..", "..");
  const webDir = path.join(repoRoot, "web", "drive");
  const cleanOut = (s, replacements) => {
    let outStr = s.replace(/\\\\\?\\/g, "");
    for (const [from, to] of replacements) {
      outStr = outStr.split(from).join(to).split(from.replace(/\\/g, "/")).join(to);
    }
    if (/[A-Z]:\\Users\\(?!nama\\)|AppData\\Local\\Temp|\.tmp[A-Za-z0-9]{6}/.test(outStr)) {
      throw Error("private path left in: " + outStr);
    }
    return outStr;
  };

  // 12. Desktop app: Restore from a recovery kit (new computer) selecting Snapshot #1
  const setupPage = await browser.newPage({ viewport: { width: 1130, height: 860 }, colorScheme: "light" });
  await setupPage.route("**/*", async (route) => {
    const name = new URL(route.request().url()).pathname.slice(1);
    const p = path.join(webDir, name);
    if (!fs.existsSync(p)) return route.abort();
    await route.fulfill({ path: p });
  });
  await setupPage.exposeFunction("invoke", async (cmd, args = {}) => {
    switch (cmd) {
      case "diagnostics": return { available: true, device: "studio-baru", signedIn: true, port: 7543, locked: false, startup: true, restarts: 0 };
      case "keys_status": return "Backup key: stored on this computer · fingerprint 0123456789ab\nRecovery key: stored on this computer · fingerprint 89abcdef0123";
      case "drive_kits": return [{ device: "studio", at: "2026-12-25T04:08:00Z" }];
      case "fetch_drive_kit": return "C:\\Users\\nama\\Downloads\\jalantol-studio-2026-12-25.jtkit";
      case "kit_summary": return {
        device: "studio", exported: 1798146480, versions: 15, flagged: 0,
        snapshots: [
          { snapshot: 2, at: 1798146443, dest: "Archive", source: "", files: 8, bytes: 7_310_000 },
          { snapshot: 1, at: 1798146420, dest: "Archive", source: "", files: 7, bytes: 7_306_000 },
        ],
      };
      case "pick": return args.purpose === "kit_out" ? SHOWN_RESTORE : "C:\\Users\\nama\\Downloads\\jalantol-studio-2026-12-25.jtkit";
      case "restore_progress": return "";
      case "restore_from_kit": return { folder: SHOWN_RESTORE + "\\Restored snapshot 1", summary: "Restored and verified 7 files" };
      default: return {};
    }
  });
  await setupPage.addInitScript(() => {
    window.__TAURI__ = { core: { invoke: window.invoke }, webview: { getCurrentWebview: () => ({ onDragDropEvent: () => {} }) } };
  });
  await setupPage.goto("http://desktop.test/setup.html");
  await setupPage.waitForSelector("#running:not([hidden])");
  await setupPage.evaluate(() => { document.querySelector("#fromKit").open = true; });
  await setupPage.click("#driveKit");
  await setupPage.waitForTimeout(200);
  await setupPage.click("#readKit");
  await setupPage.waitForSelector("#kitSnapshot:enabled");
  await setupPage.selectOption("#kitSnapshot", "1");
  await setupPage.click("#chooseKitInto");
  await setupPage.click("#runKit");
  await setupPage.getByText(/Restored and verified 7 files/).waitFor();
  await setupPage.waitForTimeout(200);
  await setupPage.screenshot({ path: shot("12-restore-kit-desktop.png"), fullPage: true });
  await setupPage.close();

  // 13. Real CLI: sync --replace --max-change 30 stopping with exit code 5
  const isolatedLocalAppData = path.join(work, "localappdata");
  fs.mkdirSync(isolatedLocalAppData, { recursive: true });
  const demoToken = "00".repeat(24);
  const cliEnv = { JALANTOL_TOKEN: demoToken, LOCALAPPDATA: isolatedLocalAppData };

  const share1 = path.join(work, "share-mc");
  const local1 = path.join(work, "local-mc");
  const keep1 = path.join(work, "keep-mc");
  seed(share1, keep1);
  const port1 = await freePort();
  const srv1 = spawn(cliPath, ["serve", share1, "--bind", "127.0.0.1", "--port", String(port1)], {
    env: { ...process.env, ...cliEnv },
    stdio: ["ignore", "ignore", "ignore"],
    windowsHide: true,
  });
  procs.push(srv1);
  await waitPort(port1);
  const initSync = runCli(cliPath, ["sync", `127.0.0.1:${port1}`, local1, "--replace"], cliEnv);
  if (initSync.code !== 0) throw Error("initial sync failed: " + initSync.text);
  attack(share1);
  const blocked = runCli(cliPath, ["sync", `127.0.0.1:${port1}`, local1, "--replace", "--max-change", "30"], cliEnv);
  if (blocked.code !== 5) throw Error(`expected exit code 5 from --max-change, got ${blocked.code}: ${blocked.text}`);
  srv1.kill();
  await terminal(browser, "13-sync-max-change-berhenti.png", HOME, [
    [`.\\jalantol.exe sync 100.64.0.10:7433 "${SHOWN_SOURCE}" --replace --max-change 30`,
      cleanOut(blocked.text, [[local1, SHOWN_SOURCE], [`127.0.0.1:${port1}`, "100.64.0.10:7433"]])],
    ["$LASTEXITCODE", String(blocked.code)],
  ], 1120);

  // 14. Desktop app: Sync a folder showing Safety limit (30%) + Trash (.jalantol-trash)
  const syncPage = await browser.newPage({ viewport: { width: 1130, height: 920 }, colorScheme: "light" });
  await syncPage.route("**/*", async (route) => {
    const name = new URL(route.request().url()).pathname.slice(1);
    const p = path.join(webDir, name);
    if (!fs.existsSync(p)) return route.abort();
    await route.fulfill({ path: p });
  });
  await syncPage.exposeFunction("invoke", async (cmd, args = {}) => {
    switch (cmd) {
      case "sync_status": return {
        saved: { host: "100.64.0.10", folder: SHOWN_SOURCE, mode: "two-way", delete: true, replace: false, max_change: 30, interval: "1d" },
        locked: false, available: true, running: false, progress: "", last: null,
      };
      case "sync_key_status": return "Key for 100.64.0.10:7433 stored in Windows Credential Manager (fingerprint 0123456789ab)";
      case "sync_schedule": return "Jalantol\\Sync 100.64.0.10 to Dokumen Penting\nLast sync: ok at 04:07";
      case "sync_trash_list": return [
        "2026-12-25  Administrasi/KTP-scan.pdf  (412.0 kB)",
        "2026-12-25  Kerja/Laporan-Q3.docx  (184.0 kB)",
        "2 files in D:\\Dokumen Penting\\.jalantol-trash.",
      ].join("\n");
      case "share_activity": return;
      default: return "";
    }
  });
  await syncPage.addInitScript(() => { window.__TAURI__ = { core: { invoke: window.invoke } }; });
  await syncPage.goto("http://desktop.test/sync.html");
  await syncPage.waitForSelector("#viewLog:not([hidden])");
  await syncPage.click("#trashBox summary");
  await syncPage.click("#checkTrash");
  await syncPage.waitForSelector("#trashList li button");
  await syncPage.waitForTimeout(200);
  await syncPage.screenshot({ path: shot("14-desktop-sync-safety-limit.png"), fullPage: true });
  await syncPage.close();

  // 15. Real CLI: two-way --delete moves deleted files to .jalantol-trash, then trash list & restore
  const share2 = path.join(work, "share-tr");
  const local2 = path.join(work, "local-tr");
  const keep2 = path.join(work, "keep-tr");
  seed(share2, keep2);
  const port2 = await freePort();
  const srv2 = spawn(cliPath, ["serve", share2, "--bind", "127.0.0.1", "--port", String(port2), "--write"], {
    env: { ...process.env, ...cliEnv },
    stdio: ["ignore", "ignore", "ignore"],
    windowsHide: true,
  });
  procs.push(srv2);
  await waitPort(port2);
  const firstTwoWay = runCli(cliPath, ["sync", `127.0.0.1:${port2}`, local2, "--two-way", "--delete"], cliEnv);
  if (firstTwoWay.code !== 0) throw Error("first two-way sync failed: " + firstTwoWay.text);
  // Simulate deleting 2 files on the other side, then running two-way --delete.
  fs.rmSync(path.join(share2, "Administrasi", "KTP-scan.pdf"));
  fs.rmSync(path.join(share2, "Kerja", "Laporan-Q3.docx"));
  const delSync = runCli(cliPath, ["sync", `127.0.0.1:${port2}`, local2, "--two-way", "--delete"], cliEnv);
  if (delSync.code !== 0) throw Error("delete two-way sync failed: " + delSync.text);
  srv2.kill();
  const trashList = runCli(cliPath, ["trash", "list", local2], cliEnv);
  if (trashList.code !== 0) throw Error("trash list failed: " + trashList.text);
  const trashRestore = runCli(cliPath, ["trash", "restore", local2, "Kerja/Laporan-Q3.docx"], cliEnv);
  if (trashRestore.code !== 0) throw Error("trash restore failed: " + trashRestore.text);
  await terminal(browser, "15-trash-list-restore.png", HOME, [
    [`.\\jalantol.exe trash list "${SHOWN_SOURCE}"`, cleanOut(trashList.text, [[local2, SHOWN_SOURCE]])],
    [`.\\jalantol.exe trash restore "${SHOWN_SOURCE}" Kerja/Laporan-Q3.docx`, cleanOut(trashRestore.text, [[local2, SHOWN_SOURCE]])],
  ], 1120);
}

(async () => {
  fs.mkdirSync(out, { recursive: true });
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const procs = [];
  // A fresh folder for demo data, removed at the end.
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-shots-"));
  const result = {};
  try {
    if (extraOnly) {
      await captureExtras(browser, cli, work, procs);
      log("extra shots done");
      return;
    }
    const fixture = spawn(fixtureExe, ["dashboard_fixture", "--ignored", "--nocapture"], {
      env: { ...process.env, JALANTOL_FIXTURE_ENCRYPTED: "1", JALANTOL_FIXTURE_SECONDS: "1200", JALANTOL_FIXTURE_REAL_TIME: "1", JALANTOL_RECOVERY_KEY: "0a".repeat(32) },
      stdio: ["ignore", "pipe", "inherit"],
      windowsHide: true,
    });
    procs.push(fixture);
    const f = await lines(fixture, ["Test source", "Test restore", "Test dashboard", "Test google"]);
    const source = f["Test source"], restore = f["Test restore"], url = f["Test dashboard"], google = f["Test google"];
    log("fixture", url, google);
    // The fixture's own sample files are not part of this story.
    fs.rmSync(path.join(source, "Footage"), { recursive: true, force: true });
    fs.rmSync(path.join(source, "Notes.txt"), { force: true });
    const clean = path.join(work, "asli");
    seed(source, clean);

    const plain = (p) => p.replace(/^\\\\\?\\/, "");
    const shown = (s) => {
      const out = s.split(plain(restore)).join(SHOWN_RESTORE).split(plain(source)).join(SHOWN_SOURCE)
        .split(path.join(work, "pulihan")).join(SHOWN_RESTORE);
      // Never draw a real home or temp folder into a picture.
      if (/[A-Z]:\\Users\\(?!nama\\)|AppData\\Local\\Temp|\.tmp[A-Za-z0-9]{6}/.test(out)) throw Error("private path left in: " + out);
      return out;
    };
    const page = await browser.newPage({ viewport: { width: 1280, height: 860 } });
    page.setDefaultTimeout(30000);
    const hideNotice = () => page.locator("#notice").evaluate((el) => (el.hidden = true)).catch(() => {});
    const tab = async (name) => { await page.click(`[data-tab="${name}"]`); await page.waitForTimeout(900); };
    await page.goto(url);
    await page.fill("#owner", "demo");
    await page.locator("#login button").first().click();
    await page.waitForSelector("#new");
    await page.waitForTimeout(1200);
    const done = async () => {
      await page.waitForFunction(() => /Queue complete/.test(document.body.innerText), null, { timeout: 120000 });
      await page.waitForTimeout(1500);
      await hideNotice();
    };
    // The New upload dialog up to its preview; returns the submit label.
    const preview = async (when) => {
      await tab("Transfers");
      await page.locator("#new").first().click();
      await page.waitForSelector("#source:enabled");
      await page.waitForTimeout(800);
      if (when) await page.selectOption("#when", when);
      await page.locator("#submit").first().click();
      await page.waitForFunction(() => /Queue upload|Upload anyway|Save schedule/.test(document.getElementById("submit")?.textContent || ""), null, { timeout: 60000 });
      await page.waitForTimeout(500);
      return page.locator("#submit").first().textContent();
    };

    // 1. The clean backup, and a nightly schedule for it.
    await preview();
    await page.locator("#submit").first().click();
    await done();
    await preview("daily");
    await page.locator("#submit").first().click();
    await page.waitForTimeout(1500);
    await hideNotice();
    await sleep(2500);

    // 2. The attack.
    attack(source);
    const listing = ps("Get-ChildItem -Recurse -File | Format-Table Name, Length, LastWriteTime -AutoSize | Out-String -Width 120", source);
    const note = ps(`Get-Content '.\\${NOTE}'`, source);
    await terminal(browser, "01-file-teracak.png", SHOWN_SOURCE, [
      ["Get-ChildItem -Recurse -File | Format-Table Name, Length, LastWriteTime", listing],
      [`Get-Content .\\${NOTE}`, note],
    ]);

    // 3. The nightly run comes ("Run now" stands in for 01:00) and is held.
    await tab("Schedules");
    await page.locator('[data-op="run"]').first().click();
    for (let i = 0; ; i++) {
      await tab("Schedules");
      if (/held/.test(await page.locator("main").innerText())) break;
      if (i > 40) throw Error("the scheduled run was never held");
      await page.waitForTimeout(1500);
    }
    await hideNotice();
    await page.screenshot({ path: shot("02-jadwal-ditahan.png") });
    await tab("Overview");
    await page.waitForTimeout(800);
    await hideNotice();
    await page.screenshot({ path: shot("03-peringatan-overview.png") });
    result.held = await page.locator(".entry.warn").first().innerText();

    // 4. A manual upload shows the same warning before anything is queued;
    //    in this story someone chooses Upload anyway without looking.
    const label = await preview();
    if (label.trim() !== "Upload anyway") throw Error("no guard warning in the preview: " + label);
    await page.screenshot({ path: shot("04-pratinjau-peringatan.png") });
    // The folder's guard setting, further down the same dialog.
    await page.locator("#guardmode").scrollIntoViewIfNeeded();
    await page.waitForTimeout(300);
    await page.screenshot({ path: shot("04b-pengaturan-penjaga.png") });
    await page.locator("#submit").first().click();
    await done();

    // 5. Two snapshots; comparing them shows every file changed at once.
    for (let i = 0; ; i++) {
      await tab("Backups");
      if ((await page.locator('[data-do="diff"]').count()) >= 2) break;
      if (i > 60) throw Error("second snapshot never appeared");
      await page.waitForTimeout(2000);
    }
    await hideNotice();
    await page.screenshot({ path: shot("05-dua-snapshot.png") });
    await page.locator('[data-do="diff"]').last().click();
    await page.waitForSelector("#compare");
    await page.locator("#submit").first().click();
    await page.waitForFunction(() => document.getElementById("delta")?.textContent.length > 0);
    await page.waitForTimeout(500);
    await page.screenshot({ path: shot("06-bandingkan-semua-berubah.png") });
    await page.keyboard.press("Escape");
    await page.waitForTimeout(400);

    // 6. The CLI against the same simulated Drive, with neither catalog nor kit.
    const env = {
      JALANTOL_TEST_GOOGLE: google,
      JALANTOL_TEST_DATA: path.join(work, "cli-data"),
      JALANTOL_VAULT_KEY: "08".repeat(32),
      JALANTOL_BACKUP_KEY: "09".repeat(32),
    };
    const J = `& '${cli}' drive restore-drive --device studio`;
    const run = (args) => {
      try { return ps(`${J} ${args} 2>&1 | ForEach-Object { "$_" }`, work, env); } catch (e) { return String(e.stdout || e); }
    };
    result.timeline = run("--timeline");
    const rows = result.timeline.split("\n").filter((l) => /--before /.test(l) && /^\d{4}-/.test(l));
    result.before = rows[rows.length - 1].split("--before ")[1].split(/\s/)[0];
    result.compareDamaged = run(`--before ${result.before} --compare '${source}'`);
    result.restore = run(`--before ${result.before} '${path.join(work, "pulihan")}'`);
    result.compareRestored = run(`--before ${result.before} --compare '${path.join(work, "pulihan")}'`);
    log(result.timeline, "\n---\n", result.compareDamaged, "\n---\n", result.restore, "\n---\n", result.compareRestored);
    await terminal(browser, "07-timeline.png", HOME, [
      [".\\jalantol.exe drive restore-drive --device studio --timeline", shown(result.timeline)],
    ], 1180);
    await terminal(browser, "08-compare-folder-rusak.png", HOME, [
      [`.\\jalantol.exe drive restore-drive --device studio --before ${result.before} --compare '${SHOWN_SOURCE}'`, shown(result.compareDamaged)],
    ], 1180);
    await terminal(browser, "09-restore-sebelum.png", HOME, [
      [`.\\jalantol.exe drive restore-drive --device studio --before ${result.before} ${SHOWN_RESTORE}`, shown(result.restore)],
      [`.\\jalantol.exe drive restore-drive --device studio --before ${result.before} --compare ${SHOWN_RESTORE}`, shown(result.compareRestored)],
    ], 1180);

    // 7. The same recovery in the dashboard: restore the older snapshot.
    await tab("Backups");
    await page.locator('[data-do="snapshot"]').last().click();
    await page.waitForSelector("#target");
    await page.waitForTimeout(400);
    await page.screenshot({ path: shot("10-restore-snapshot-lama.png") });
    await page.keyboard.press("Escape");

    // 8. Prevention: a proven restore and a kit kept on Drive.
    await tab("Recovery");
    await page.getByRole("button", { name: "Test restore", exact: true }).first().click();
    await page.waitForSelector("#dialog[open]");
    await page.locator("#dialog #submit").click();
    await page.getByText(/Test restore passed/).first().waitFor({ timeout: 120000 });
    await hideNotice();
    await page.getByRole("button", { name: "Turn on monthly test restore" }).click();
    await page.getByText(/Monthly test restore on \//).first().waitFor();
    await page.getByRole("button", { name: "Keep a recovery kit on Drive", exact: true }).click();
    await page.getByText(/copy on Drive/).first().waitFor({ timeout: 120000 });
    await tab("Recovery");
    await page.waitForTimeout(800);
    await hideNotice();
    await page.screenshot({ path: shot("11-recovery-siap.png") });
    await page.close();
    await captureExtras(browser, cli, work, procs);
    fs.writeFileSync(path.join(out, "result.json"), JSON.stringify(result, null, 2));
    log("shots done");
  } finally {
    for (const p of procs) p.kill();
    await browser.close();
    // The killed processes may still hold files for a moment.
    fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
