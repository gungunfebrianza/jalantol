// Captures the Drive backup and recovery post's screenshots from the repository's
// dashboard fixture (real agent code, encrypted catalog, simulated Google Drive)
// and the 0.8.1 release CLI.
// Usage: node scripts/docs/drive-backup-shots.cjs <fixture test exe> <release jalantol.exe> <repo> <out>
const fs = require("node:fs"),
  os = require("node:os"),
  path = require("node:path"),
  crypto = require("node:crypto");
const { chromium } = require(process.env.PLAYWRIGHT_CORE);
const { spawn, execFileSync } = require("node:child_process");
const { createInterface } = require("node:readline");

const [fixtureExe, cli, repo, out] = process.argv.slice(2);
const shot = (name) => path.join(out, name);
const SHOWN_SOURCE = "D:\\Dokumen Penting", SHOWN_RESTORE = "D:\\Jalantol-Restores";
const log = (...a) => console.log(...a);

const ps = (cmd, cwd, env = {}) =>
  execFileSync("powershell.exe", ["-NoProfile", "-Command", cmd], { cwd, env: { ...process.env, ...env }, encoding: "utf8" })
    .replace(/\r/g, "").replace(/^\n+|\s+$/g, "");

// A faithful rendering of real PowerShell output (every command runs for real).
async function terminal(browser, name, prompt, blocks, width = 980) {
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

function seed(root, round) {
  const put = (rel, bytes, when) => {
    const p = path.join(root, rel);
    fs.mkdirSync(path.dirname(p), { recursive: true });
    fs.writeFileSync(p, bytes);
    if (when) fs.utimesSync(p, when, when);
  };
  const rand = (n) => crypto.randomBytes(n);
  if (round === 1) {
    put("Administrasi/KTP-scan.pdf", rand(412_000), new Date(2026, 2, 3, 9, 12));
    put("Administrasi/Kartu-Keluarga.pdf", rand(388_000), new Date(2026, 2, 3, 9, 15));
    put("Administrasi/Ijazah-S1.pdf", rand(1_204_000), new Date(2025, 7, 20, 14, 2));
    put("Pajak/SPT-Tahunan-2025.pdf", rand(256_000), new Date(2026, 2, 28, 20, 41));
    put("Foto Keluarga/2026/lebaran-01.jpg", rand(3_100_000), new Date(2026, 2, 31, 10, 5));
    put("Foto Keluarga/2026/lebaran-02.jpg", rand(2_870_000), new Date(2026, 2, 31, 10, 7));
    put("Foto Keluarga/2026/ulang-tahun-adik.jpg", rand(2_450_000), new Date(2026, 6, 14, 19, 30));
    put("Kerja/Laporan-Q3.docx", rand(184_000), new Date(2026, 9, 2, 16, 45));
    put("Kerja/Anggaran-2027.xlsx", rand(96_000), new Date(2026, 11, 20, 11, 18));
  } else {
    put("Kerja/Anggaran-2027.xlsx", rand(101_000), new Date(2026, 11, 24, 15, 2));
    put("Kerja/Proposal-Klien-Baru.docx", rand(142_000), new Date(2026, 11, 24, 15, 30));
    put("Foto Keluarga/2026/natal-01.jpg", rand(2_960_000), new Date(2026, 11, 24, 18, 10));
    fs.rmSync(path.join(root, "Kerja/Laporan-Q3.docx"));
  }
}

(async () => {
  fs.mkdirSync(out, { recursive: true });
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const procs = [];
  // A fresh folder for demo data, removed at the end.
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-shots-"));
  try {
    // 1. Keys, made by the real CLI (offline commands; nothing touches a Drive login).
    const home = "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol";
    const dir = path.dirname(cli);
    const backupKey = ps(".\\jalantol.exe drive keygen", dir);
    const recoveryKey = ps(".\\jalantol.exe drive keygen", dir);
    await terminal(browser, "01-buat-kunci.png", home, [
      ["# Kunci enkripsi backup (JALANTOL_BACKUP_KEY)", ""],
      [".\\jalantol.exe drive keygen", backupKey],
      ["# Kunci recovery kit (JALANTOL_RECOVERY_KEY)", ""],
      [".\\jalantol.exe drive keygen", recoveryKey],
    ]);
    await terminal(browser, "02-bantuan-drive.png", home, [[".\\jalantol.exe drive --help", ps(".\\jalantol.exe drive --help", dir)]]);

    // 2. The fixture agent: encrypted catalog, kit key from the environment.
    const fixture = spawn(fixtureExe, ["dashboard_fixture", "--ignored", "--nocapture"], {
      env: { ...process.env, JALANTOL_FIXTURE_ENCRYPTED: "1", JALANTOL_FIXTURE_SECONDS: "900", JALANTOL_RECOVERY_KEY: recoveryKey },
      stdio: ["ignore", "pipe", "inherit"],
      windowsHide: true,
    });
    procs.push(fixture);
    const f = await lines(fixture, ["Test source", "Test restore", "Test dashboard"]);
    const source = f["Test source"], restore = f["Test restore"], url = f["Test dashboard"];
    log("fixture", url);
    seed(source, 1);

    const page = await browser.newPage({ viewport: { width: 1280, height: 860 } });
    page.setDefaultTimeout(30000);
    const hideNotice = () => page.locator("#notice").evaluate((el) => (el.hidden = true)).catch(() => {});
    const tab = async (name) => { await page.click(`[data-tab="${name}"]`); await page.waitForTimeout(900); };
    await page.goto(url);
    await page.fill("#owner", "demo");
    await page.locator("#login button").first().click();
    await page.waitForSelector("#new");
    await page.waitForTimeout(1200);

    const upload = async (previewShot, doneShot) => {
      await page.locator("#new").first().click();
      await page.waitForSelector("#source:enabled");
      await page.waitForTimeout(800);
      await page.locator("#submit").first().click();
      await page.getByText("Queue upload", { exact: true }).waitFor({ timeout: 60000 });
      await page.waitForTimeout(500);
      if (previewShot) await page.screenshot({ path: shot(previewShot) });
      await page.locator("#submit").first().click();
      await page.waitForFunction(() => /Queue complete/.test(document.body.innerText), null, { timeout: 120000 });
      await page.waitForTimeout(1500);
      await hideNotice();
      if (doneShot) await page.screenshot({ path: shot(doneShot) });
    };

    // 3. First backup.
    await upload("03-preview-terenkripsi.png", "04-backup-pertama-selesai.png");

    // 4. A nightly schedule.
    await tab("Schedules");
    await page.click("#new");
    await page.waitForSelector("#source:enabled");
    await page.selectOption("#when", "daily");
    await page.fill("#time", "02:00");
    await page.waitForTimeout(600);
    await page.screenshot({ path: shot("05-jadwal-baru.png") });
    await page.click("#submit");
    await page.getByText("Save schedule", { exact: true }).waitFor().catch(() => {});
    await page.waitForTimeout(600);
    await page.screenshot({ path: shot("05b-jadwal-konfirmasi.png") });
    await page.click("#submit");
    await page.waitForTimeout(1500);
    await hideNotice();
    await page.screenshot({ path: shot("06-jadwal-tersimpan.png") });

    // 5. Recovery before any test restore: "Never proven".
    await tab("Recovery");
    await hideNotice();
    await page.screenshot({ path: shot("07-recovery-belum-terbukti.png") });

    // 6. Changes during the week, then a second backup.
    seed(source, 2);
    await tab("Transfers");
    await upload(null, null);

    // 7. Snapshots, compare, restore a folder (wait for the second snapshot to be sealed).
    for (let i = 0; ; i++) {
      await tab("Backups");
      if ((await page.locator('[data-do="diff"]').count()) >= 2) break;
      if (i > 60) throw Error("second snapshot never appeared");
      await page.waitForTimeout(2000);
    }
    await hideNotice();
    await page.screenshot({ path: shot("08-daftar-snapshot.png") });
    await page.locator('[data-do="diff"]').last().click();
    await page.waitForSelector("#compare");
    await page.locator("#submit").first().click();
    await page.waitForFunction(() => document.getElementById("delta")?.textContent.length > 0);
    await page.waitForTimeout(500);
    await page.screenshot({ path: shot("09-bandingkan-snapshot.png") });
    await page.keyboard.press("Escape");
    await page.waitForTimeout(400);
    await page.locator('[data-do="snapshot"]').last().click();
    await page.waitForSelector("#target");
    await page.waitForTimeout(400);
    await page.screenshot({ path: shot("10-restore-folder-dialog.png") });
    await page.locator("#submit").first().click();
    await page.waitForTimeout(3000);
    await page.screenshot({ path: shot("10b-restore-dimulai.png") });
    log("after restore:", await page.locator("#dialog").isVisible(), await page.locator("#dialog").innerText().catch(() => ""));
    if (await page.locator("#dialog").isVisible()) await page.keyboard.press("Escape");
    await page.waitForTimeout(3000);
    await tab("Activity log");
    await hideNotice();
    await page.screenshot({ path: shot("10c-activity-restore.png") });

    // 8. Verify contents and export a recovery kit. Both ask for confirmation first.
    const confirmed = async (label, dialogShot, resultShot) => {
      await tab("Recovery");
      await page.getByRole("button", { name: label, exact: true }).first().click();
      await page.waitForTimeout(800);
      if (await page.locator("#dialog[open]").count()) {
        if (dialogShot) await page.screenshot({ path: shot(dialogShot) });
        log(label, "dialog:", (await page.locator("#dialog").innerText()).replace(/\s+/g, " "));
        await page.locator("#dialog #submit").click();
        for (let i = 0; i < 60 && (await page.locator("#dialog[open]").count()); i++) await page.waitForTimeout(500);
        if (await page.locator("#dialog[open]").count()) {
          log(label, "still open:", (await page.locator("#dialog").innerText()).replace(/\s+/g, " "));
          await page.screenshot({ path: shot("x-" + resultShot) });
          await page.keyboard.press("Escape");
        }
      }
      await page.waitForTimeout(2500);
      log(label, "notice:", await page.locator("#notice").innerText().catch(() => ""));
      if (resultShot) await page.screenshot({ path: shot(resultShot) });
    };
    await tab("Recovery");
    await page.getByRole("button", { name: "Test restore", exact: true }).first().click();
    await page.waitForSelector("#dialog[open]");
    await page.waitForTimeout(500);
    await page.screenshot({ path: shot("11a-test-restore-konfirmasi.png") });
    await page.locator("#dialog #submit").click();
    await page.getByText(/Test restore passed/).first().waitFor({ timeout: 120000 });
    await page.waitForTimeout(800);
    log("test restore notice:", await page.locator("#notice").innerText());
    await page.screenshot({ path: shot("11-recovery-terbukti.png") });
    await hideNotice();
    await confirmed("Verify contents", null, null);
    // Export a kit: the agent writes it, then the dashboard offers a copy elsewhere.
    await tab("Recovery");
    await page.getByRole("button", { name: "Export recovery kit", exact: true }).first().click();
    await page.waitForSelector("#dialog[open]");
    await page.waitForTimeout(500);
    await page.screenshot({ path: shot("12-ekspor-kit.png") });
    await page.locator("#dialog #submit").click();
    await page.getByText("Recovery kit saved", { exact: true }).waitFor();
    await hideNotice();
    // Show the reader's restore folder instead of the fixture's temporary one.
    await page.evaluate(([from, to]) => {
      const walk = document.createTreeWalker(document.getElementById("dialog"), NodeFilter.SHOW_TEXT);
      for (let n; (n = walk.nextNode()); ) n.textContent = n.textContent.split(from).join(to);
    }, [restore.replace(/^\\\\\?\\/, ""), SHOWN_RESTORE]);
    await page.waitForTimeout(500);
    log("kit dialog:", (await page.locator("#dialog").innerText()).replace(/\s+/g, " "));
    await page.screenshot({ path: shot("12b-kit-selesai.png") });
    const [download] = await Promise.all([page.waitForEvent("download"), page.locator("#dialog #submit").click()]);
    await download.saveAs(path.join(work, "downloaded-" + download.suggestedFilename()));
    log("downloaded", download.suggestedFilename());
    await page.keyboard.press("Escape");
    await tab("Recovery");
    await hideNotice();
    await page.screenshot({ path: shot("13-recovery-akhir.png") });
    await page.getByRole("button", { name: "Turn on monthly test restore" }).click();
    await page.getByText(/Monthly test restore on \//).first().waitFor();
    await page.getByRole("button", { name: "Keep a recovery kit on Drive", exact: true }).click();
    await page.getByText(/copy on Drive/).first().waitFor({ timeout: 120000 });
    await tab("Recovery");
    await page.waitForTimeout(800);
    await hideNotice();
    await page.screenshot({ path: shot("13b-bulanan-aktif.png") });

    // 9. What landed in the restore folder, shown with the reader's paths.
    const show = (s) => s.split(restore).join(SHOWN_RESTORE).split(source).join(SHOWN_SOURCE);
    const tree = ps("Get-ChildItem -Recurse -File -Name", restore);
    log(tree);
    await terminal(browser, "14-isi-folder-restore.png", SHOWN_RESTORE, [["Get-ChildItem -Recurse -File -Name", show(tree)]]);
    await page.close();

    // 10. The kit opened offline with the recovery key, by the release CLI.
    const kit = fs.readdirSync(restore).find((n) => n.endsWith(".jtkit"));
    fs.copyFileSync(path.join(restore, kit), path.join(work, kit));
    const env = { JALANTOL_RECOVERY_KEY: recoveryKey };
    const summary = ps(`& '${cli}' drive unpack .\\${kit} --summary`, work, env);
    const summaryJson = ps(`& '${cli}' drive unpack .\\${kit} --summary --json`, work, env);
    log(summary);
    fs.writeFileSync(path.join(work, "summary.json"), summaryJson);
    await terminal(browser, "15-buka-kit-offline.png", "D:\\Arsip-Aman", [
      ["# Kunci recovery sudah ada di $env:JALANTOL_RECOVERY_KEY", ""],
      [`.\\jalantol.exe drive unpack .\\${kit} --summary`, summary],
    ]);
    for (const [name, cmd] of [
      ["16-bantuan-restore-kit.png", "restore-kit"],
      ["17-bantuan-restore-drive.png", "restore-drive"],
      ["18-bantuan-recover.png", "recover"],
      ["19-bantuan-keys.png", "keys"],
      ["26-bantuan-fetch-kit.png", "fetch-kit"],
    ])
      await terminal(browser, name, home, [[`.\\jalantol.exe drive ${cmd} --help`, ps(`.\\jalantol.exe drive ${cmd} --help`, dir)]]);

    // 11. The desktop setup page itself, with its agent calls answered in place:
    // the kit's snapshot list is the real summary read above.
    const desktop = await browser.newPage({ viewport: { width: 1130, height: 800 } });
    await desktop.route("http://desktop.test/**", async (route) => {
      const name = new URL(route.request().url()).pathname.slice(1);
      if (!/^(setup|share)\.(html|js|css)$|^(tokens|components)\.css$/.test(name)) return route.abort();
      await route.fulfill({ path: path.join(repo, "web/drive", name) });
    });
    const code = crypto.randomBytes(32).toString("hex").match(/.{8}/g).join("-");
    const kitShown = "E:\\Cadangan\\" + kit;
    await desktop.exposeFunction("invoke", async (cmd, args = {}) => {
      switch (cmd) {
        case "diagnostics":
          return { available: true, device: "windows", signedIn: true, port: 0, locked: false, startup: true, restarts: 0, notice: "",
            config: { device: "laptop-baru", source: "D:\\Dokumen Penting", restore: "D:\\Jalantol-Restores", encrypt: true, peers: [] } };
        case "keys_status": return "Backup key: not set\nRecovery key: not set";
        case "recovery_code": return code;
        case "pick": return args.purpose === "kit" ? kitShown : "D:\\Pulihan";
        case "kit_summary": return JSON.parse(summaryJson);
        default: throw Error(cmd);
      }
    });
    await desktop.addInitScript(() => {
      window.__TAURI__ = { core: { invoke: window.invoke }, webview: { getCurrentWebview: () => ({ onDragDropEvent: () => {} }) } };
    });
    await desktop.goto("http://desktop.test/setup.html?locked");
    await desktop.waitForSelector("#verified:not([hidden])");
    await desktop.waitForTimeout(800);
    await desktop.evaluate(() => { document.querySelector("aside details").open = true; });
    await desktop.click("#showCode");
    await desktop.evaluate(() => { document.querySelector("aside details").open = false; });
    await desktop.waitForFunction(() => document.getElementById("code").textContent.length > 0);
    await desktop.evaluate(() => document.getElementById("code").scrollIntoView({ block: "center" }));
    await desktop.waitForTimeout(400);
    await desktop.screenshot({ path: shot("20-desktop-kode-recovery.png") });
    await desktop.click("#codeSaved");
    await desktop.evaluate(() => { document.querySelector("#setup details").open = true; });
    await desktop.evaluate(() => document.getElementById("backupKey").scrollIntoView({ block: "center" }));
    await desktop.waitForTimeout(400);
    await desktop.screenshot({ path: shot("21-desktop-simpan-kunci.png") });
    await desktop.evaluate(() => { document.querySelector("#setup details").open = false; document.getElementById("fromKit").open = true; });
    await desktop.click("#chooseKit");
    await desktop.click("#readKit");
    await desktop.waitForSelector("#kitSnapshot:enabled");
    await desktop.selectOption("#kitSnapshot", "2");
    await desktop.click("#chooseKitInto");
    await desktop.evaluate(() => document.getElementById("runKit").scrollIntoView({ block: "center" }));
    await desktop.waitForTimeout(400);
    await desktop.screenshot({ path: shot("22-desktop-restore-kit.png") });
    await desktop.close();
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
