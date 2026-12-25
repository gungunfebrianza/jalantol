// Screenshots for the Windows install guide (Post 1).
// Terminal commands run for real against the official Windows release ZIP in a
// throwaway folder; the desktop pages are web/drive from this checkout with a
// stubbed Tauri backend (Windows light mode), so no real account or key shows.
//
//   node scripts/docs/windows-install-shots.cjs <Jalantol-X.Y.Z-windows-x64.zip> <out dir>
//
// Needs Windows, PLAYWRIGHT_CORE and CHROMIUM_PATH.
const fs = require("node:fs"), os = require("node:os"), path = require("node:path");
const { spawn, execFileSync } = require("node:child_process");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");

const [zipArg, out] = process.argv.slice(2);
if (!zipArg || !out) throw Error("usage: windows-install-shots.cjs <release.zip> <out dir>");
const zipPath = path.resolve(zipArg);
const shaPath = zipPath + ".sha256";
const root = path.resolve(__dirname, "../..");
const zipName = path.basename(zipPath);
const dirName = path.basename(zipPath, ".zip");
const version = dirName.split("-")[1];

const work = fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-win-shots-"));
const dl = path.join(work, "Downloads");
const appDir = path.join(work, "Programs", "Jalantol");
const shareDir = path.join(work, "Berbagi");
const DEMO_KEY = "ContohKunciDemoBlogJalantol2026abcdXYZ";
const FIXED_KEY = "ContohKunciTetapWin2026abcdefXYZ012345";
const me = os.userInfo().username;
const host = os.hostname();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const started = [];

function prepare() {
  fs.mkdirSync(dl, { recursive: true });
  fs.mkdirSync(appDir, { recursive: true });
  fs.mkdirSync(shareDir, { recursive: true });
  fs.copyFileSync(zipPath, path.join(dl, zipName));
  fs.copyFileSync(shaPath, path.join(dl, zipName + ".sha256"));
}

const clean = (s) => s.replace(/\r/g, "")
  .replaceAll(dl, "C:\\Users\\nama\\Downloads")
  .replaceAll(appDir, "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol")
  .replaceAll(shareDir, "D:\\Berbagi")
  .replaceAll("127.0.0.1:7537", "127.0.0.1:7433")
  .replaceAll("127.0.0.1:7539", "100.64.0.10:7433")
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

function ps(cwd, cmd) {
  try {
    return execFileSync("powershell.exe", ["-NoProfile", "-Command", cmd], {
      cwd,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (e) {
    return (e.stdout || "") + (e.stderr || "");
  }
}

async function terminal(browser, name, promptDir, blocks, width = 1040) {
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  const body = blocks.map(([cmd, output]) =>
    `<div><span class="p">PS ${esc(promptDir)}&gt;</span> <span class="c">${esc(cmd)}</span></div>` +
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

async function desktopPage(browser, htmlFile, outFile, state, fill = {}, fullPage = false) {
  const page = await browser.newPage({ viewport: { width: 1130, height: 820 }, colorScheme: "light" });
  await page.addInitScript((s) => {
    window.__TAURI__ = {
      core: { invoke: async (cmd) => cmd === "keys_status" ? "" : structuredClone(s) },
      webview: { getCurrentWebview: () => ({ onDragDropEvent: () => {} }) },
    };
  }, state);
  await page.goto("file:///" + path.join(root, "web", "drive", htmlFile).replace(/\\/g, "/"));
  await page.waitForTimeout(500);
  for (const [id, value] of Object.entries(fill)) {
    if (typeof value === "boolean") {
      await page.locator("#" + id).setChecked(value);
    } else if (id.startsWith("radio:")) {
      await page.locator(`input[name="${id.slice(6)}"][value="${value}"]`).check();
    } else {
      await page.evaluate(([id, value]) => {
        const f = document.getElementById(id);
        f.value = value;
        f.dispatchEvent(new Event("input"));
        f.dispatchEvent(new Event("change"));
      }, [id, value]);
    }
  }
  await page.evaluate(() => {
    if (typeof ready === "function") ready();
    if (typeof firewall === "function") firewall();
    document.activeElement?.blur();
  });
  await page.waitForTimeout(250);
  check(clean(await page.evaluate(() => document.body.innerText + [...document.querySelectorAll("input")].map((i) => i.value).join("\n"))));
  await page.screenshot({ path: path.join(out, outFile), fullPage });
  await page.close();
}

(async () => {
  fs.mkdirSync(out, { recursive: true });
  prepare();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const log = {};
  try {
    // 1. Live GitHub release page for v0.8.6
    try {
      const gh = await browser.newPage({ viewport: { width: 1120, height: 820 }, colorScheme: "light" });
      await gh.goto(`https://github.com/gungunfebrianza/jalantol/releases/tag/v${version}`, { waitUntil: "networkidle", timeout: 30000 });
      await gh.waitForTimeout(500);
      await gh.screenshot({ path: path.join(out, "01-halaman-rilis-github.png") });
      await gh.close();
    } catch (e) {
      console.warn("Could not capture live GitHub release page:", e.message);
    }

    // 2. SHA-256 verification
    const shaCmd1 = `(Get-FileHash .\\${zipName} -Algorithm SHA256).Hash`;
    const shaCmd2 = `Get-Content .\\${zipName}.sha256`;
    const shaOut1 = check(clean(ps(dl, shaCmd1)));
    const shaOut2 = check(clean(ps(dl, shaCmd2)));
    log.sha256 = { shaOut1, shaOut2 };
    await terminal(browser, "03-cek-sha256.png", "C:\\Users\\nama\\Downloads", [
      [shaCmd1, shaOut1],
      [shaCmd2, shaOut2],
    ]);

    // 3. Extract ZIP & list folder
    const extCmd1 = `Expand-Archive .\\${zipName} -DestinationPath .`;
    const extCmd2 = `Get-ChildItem .\\${dirName}`;
    ps(dl, extCmd1);
    const extOut2 = check(clean(ps(dl, extCmd2)));
    log.extract = extOut2;
    await terminal(browser, "02-ekstrak-zip.png", "C:\\Users\\nama\\Downloads", [
      [extCmd1, ""],
      [extCmd2, extOut2],
    ]);

    // Copy extracted files to Programs\Jalantol
    ps(dl, `Copy-Item .\\${dirName}\\* '${appDir}' -Recurse -Force`);
    const exe = path.join(appDir, "jalantol.exe");

    // 4. --version and --help
    const verOut = check(clean(ps(appDir, ".\\jalantol.exe --version")));
    const helpOut = check(clean(ps(appDir, ".\\jalantol.exe --help")));
    log.version = verOut;
    log.help = helpOut;
    await terminal(browser, "04-versi-dan-bantuan.png", "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol", [
      [".\\jalantol.exe --version", verOut],
      [".\\jalantol.exe --help", helpOut],
    ], 1180);

    // 5. jalantol serve --write
    const srv = spawn(exe, ["serve", shareDir, "--write", "--port", "7537"], {
      env: { ...process.env, JALANTOL_TOKEN: undefined },
      stdio: ["ignore", "pipe", "pipe"],
    });
    started.push(srv);
    let banner = "";
    await new Promise((resolve, reject) => {
      srv.stdout.on("data", (d) => {
        banner += d;
        if (banner.includes("Press Ctrl+C")) resolve();
      });
      srv.on("exit", (c) => reject(new Error("serve exited " + c + ": " + banner)));
    });
    srv.kill();
    const maskedBanner = check(clean(banner).replace(/Access key: [0-9a-fA-F]+/, "Access key: " + DEMO_KEY));
    log.serve = maskedBanner;
    await terminal(browser, "05-serve-berjalan.png", "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol", [
      ['.\\jalantol.exe serve "D:\\Berbagi" --write', maskedBanner],
    ]);

    // 6. Desktop Setup (initial and filled) — 0.8.6 with 3 tabs
    const setupBase = {
      available: true, starting: false, locked: false, notice: "",
      restarts: 0, busy: false, port: null, startup: false, log: [],
      config: null, device: "laptop-budi",
    };
    await desktopPage(browser, "setup.html", "10-desktop-setup-awal.png", { ...setupBase, signedIn: false });
    await desktopPage(browser, "setup.html", "11-desktop-setup-terisi.png", { ...setupBase, signedIn: true },
      { device: "laptop-budi", source: "D:\\Dokumen Penting", restore: "D:\\Jalantol-Restores" }
    );

    // 7. Desktop Share a folder (setup with new 0.8.5+ checkboxes & running)
    const shareBase = { available: true, starting: false, locked: false, notice: "", windows: true, saved: null, running: null };
    await desktopPage(browser, "share.html", "17-desktop-share-pilih-folder.png", shareBase,
      { folder: "D:\\Berbagi", tailscale: true, write: true, keep: true, resume: true },
      true
    );
    await desktopPage(browser, "share.html", "18-desktop-share-berjalan.png", {
      ...shareBase,
      running: { folder: "D:\\Berbagi", write: true, tailscale: true, keep: true, resume: true, url: "http://100.64.0.10:7433/", key: DEMO_KEY },
    }, {}, true);

    // 8. NEW: Desktop Sync a folder (0.8.5+ tab on Windows)
    const syncResult = {
      ok: true,
      out: "ADD  catatan-rapat.md  (4.2 kB)\nADD  Foto Liburan/pantai-kuta.jpg  (4.2 MB)\nTransferred 4.2 MB in 0.3 s (14.0 MB/s)\nSync: 2 received, 12 identical",
      err: "",
      conflicts: [],
    };
    const syncApp = await browser.newPage({ viewport: { width: 1130, height: 860 }, colorScheme: "light" });
    await syncApp.addInitScript(([res]) => {
      window.__TAURI__ = {
        core: {
          invoke: async (cmd) => {
            if (cmd === "sync_status") return {
              available: true, locked: false, running: false,
              saved: { host: "100.64.0.10", folder: "D:\\Proyek", mode: "two-way", delete: true, replace: false },
            };
            if (cmd === "sync_key_status") return "A key for 100.64.0.10:7433 is stored in Windows Credential Manager (fingerprint 03dcd41308e1).";
            if (cmd === "sync_schedule") return "Scheduled Jalantol\\Sync 100.64.0.10 to Proyek\nLast sync: ok at 2026-12-25 10:00:05";
            if (cmd === "run_sync") return res;
            return null;
          },
        },
      };
    }, [syncResult]);
    await syncApp.goto("file:///" + path.join(root, "web", "drive", "sync.html").replace(/\\/g, "/"));
    await syncApp.waitForTimeout(500);
    await syncApp.click("#run");
    await syncApp.waitForTimeout(400);
    await syncApp.evaluate(() => document.activeElement?.blur());
    check(clean(await syncApp.evaluate(() => document.body.innerText + [...document.querySelectorAll("input")].map((i) => i.value).join("\n"))));
    await syncApp.screenshot({ path: path.join(out, "20-desktop-sync-folder.png"), fullPage: true });
    await syncApp.close();

    // 9. NEW: Windows service install + status (real Task Scheduler, cleaned up immediately)
    const svcInstall = ps(appDir, `.\\jalantol.exe service install "${shareDir}" --name demo-shot --bind 127.0.0.1 --port 7539 2>&1 | ForEach-Object { "$_" }`);
    await sleep(1000);
    const svcStatus = ps(appDir, `.\\jalantol.exe service status --name demo-shot 2>&1 | ForEach-Object { "$_" }`);
    const cleanSvc = (s) => check(clean(s)
      .replace(/Access key: [0-9a-fA-F]{48}/, "Access key: 3f9a1c0e7b2d4a6f8e1b5c9d0a7e3f2b6c4d8e0a1b9f7c5d")
      .replace(/fingerprint(:?) [0-9a-f]{12}/g, "fingerprint$1 4a9e8b2c1d0f")
      .replaceAll("Share demo-shot", "Share share")
      .replaceAll("share-demo-shot.log", "share-share.log")
      .replaceAll("127.0.0.1:7539", "100.64.0.10:7433")
      .replace(/\n?Note: the service runs [^\n]+/g, "")
    );
    const outInst = cleanSvc(svcInstall);
    const outStat = cleanSvc(svcStatus);
    log.service = { outInst, outStat };
    await terminal(browser, "21-windows-service.png", "C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol", [
      ['.\\jalantol.exe service install "D:\\Berbagi"', outInst],
      ['.\\jalantol.exe service status', outStat],
    ]);

    fs.writeFileSync(path.join(out, "windows-install-shots.json"), JSON.stringify(log, null, 2));
    console.log("windows-install-shots done:", version);
  } finally {
    await browser.close();
    for (const p of started) if (p.exitCode === null) p.kill();
    try {
      const exe = path.join(appDir, "jalantol.exe");
      if (fs.existsSync(exe)) {
        ps(appDir, `.\\jalantol.exe service uninstall --name demo-shot`);
      }
    } catch {}
    await sleep(800);
    fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
  }
})().catch((e) => {
  console.error(e);
  for (const p of started) if (p.exitCode === null) p.kill();
  process.exit(1);
});
