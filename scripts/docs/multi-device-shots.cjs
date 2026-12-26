// Captures real Jalantol desktop & dashboard UI screenshots for:
//   1. Post #6 (Desktop Share QR code, startup option, CLI service conflict notice)
//   2. Post #10 (One dashboard for multiple computers: Paired Agents, Storage treemap,
//      Cross-device Compare, Analytics)
// Nothing touches a real Google account, keyring or Jalantol data folder.
// Usage:
//   node scripts/docs/multi-device-shots.cjs <share-out-dir> <multi-out-dir>
const fs = require("node:fs"),
  path = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_CORE);

const [shareOut, multiOut] = process.argv.slice(2);
const repoRoot = path.resolve(__dirname, "..", "..");
const webDir = path.join(repoRoot, "web", "drive");

async function serveWeb(page) {
  await page.route("**/*", async (route) => {
    const name = new URL(route.request().url()).pathname.slice(1) || "index.html";
    const file = path.join(webDir, name);
    if (!fs.existsSync(file)) return route.abort();
    await route.fulfill({ path: file });
  });
}

async function captureDesktopShare(browser, outDir) {
  fs.mkdirSync(outDir, { recursive: true });
  const shot = (n) => path.join(outDir, n);
  const page = await browser.newPage({ viewport: { width: 1130, height: 840 }, colorScheme: "light" });
  await serveWeb(page);

  let running = null;
  let cliServices = [];
  const saved = {
    folder: "D:\\foto-liburan",
    write: false,
    tailscale: true,
    keep: true,
    resume: true,
  };
  await page.exposeFunction("invoke", async (cmd, args = {}) => {
    switch (cmd) {
      case "share_status":
        return { running, starting: false, notice: "", startup: true, saved, locked: false, windows: true, available: true };
      case "cli_services":
        return cliServices;
      case "start_share":
        running = { ...args.options, url: "http://100.64.0.10:7433/", key: "ab".repeat(24) };
        return running;
      case "share_activity":
        return;
      default:
        return "";
    }
  });
  await page.addInitScript(() => {
    window.__TAURI__ = { core: { invoke: window.invoke } };
  });

  // 1. Setup screen with Tailscale, Keep key, Resume at startup, Launch at sign-in
  await page.goto("http://desktop.test/share.html");
  await page.waitForSelector("#start:enabled");
  await page.waitForTimeout(200);
  await page.screenshot({ path: shot("01-pilih-folder.png"), fullPage: true });

  // 2. Running share with offline QR code expanded
  await page.click("#start");
  await page.waitForSelector("#running:not([hidden])");
  await page.click("#toggleQr");
  await page.waitForSelector("#qrBox:not([hidden])");
  await page.waitForTimeout(200);
  await page.screenshot({ path: shot("02-sedang-berbagi-qr.png"), fullPage: true });

  // 3. Setup screen showing a conflicting CLI share service on port 7433
  running = null;
  cliServices = [{ name: "share", port: 7433, folder: "D:\\Dokumen", write: false, listening: true }];
  await page.goto("http://desktop.test/share.html");
  await page.waitForSelector("#serviceNotice:not([hidden])");
  await page.waitForTimeout(200);
  await page.screenshot({ path: shot("06-konflik-cli-service.png"), fullPage: true });

  await page.close();
}

async function captureMultiDevice(browser, outDir) {
  fs.mkdirSync(outDir, { recursive: true });
  const shot = (n) => path.join(outDir, n);

  // 1. Desktop setup screen with Encryption and paired devices filled
  const setup = await browser.newPage({ viewport: { width: 1130, height: 860 }, colorScheme: "light" });
  await serveWeb(setup);
  await setup.exposeFunction("invoke", async (cmd) => {
    switch (cmd) {
      case "diagnostics":
        return { available: true, device: "studio", signedIn: true, port: 0, locked: false, startup: true, restarts: 0 };
      case "keys_status":
        return "Backup key: stored on this computer · fingerprint 0123456789ab\nRecovery key: stored on this computer · fingerprint 89abcdef0123";
      default:
        return "";
    }
  });
  await setup.addInitScript(() => {
    window.__TAURI__ = { core: { invoke: window.invoke }, webview: { getCurrentWebview: () => ({ onDragDropEvent: () => {} }) } };
  });
  await setup.goto("http://desktop.test/setup.html");
  await setup.waitForSelector("#verified:not([hidden])");
  await setup.evaluate(() => {
    document.querySelector("#setup details").open = true;
    document.getElementById("source").value = "D:\\Studio";
    document.getElementById("restore").value = "D:\\Jalantol-Restores";
    document.getElementById("encrypt").checked = true;
    document.getElementById("peers").value = "mac=macbook:7440, spark=spark:7440";
    document.getElementById("startup").checked = true;
    document.getElementById("start").disabled = false;
    document.getElementById("missing").textContent = "";
  });
  await setup.waitForTimeout(200);
  await setup.screenshot({ path: shot("01-desktop-setup-peers.png"), fullPage: true });
  await setup.close();

  // 2-5. Real Jalantol Drive Dashboard with 3 paired devices (studio, mac, spark)
  const dash = await browser.newPage({ viewport: { width: 1280, height: 1180 }, colorScheme: "light", reducedMotion: "reduce" });
  await serveWeb(dash);
  const nowSec = 1798200000;
  const prefs = {
    speed: 40,
    budget: 600,
    quiet: false,
    paused: false,
    drain: false,
    dedup: true,
    monthly: true,
    autokit: true,
    notify: false,
    idle_minutes: 15,
    scrub_files: 0,
    auto_repair: false,
    archive_days: 90,
    keep_models: 3,
    workers: 2,
    disk_mbps: 0,
    scan_mbps: 0,
    min_free_gb: 5,
    min_age_seconds: 15,
  };
  const overview = {
    devices: ["studio", "mac", "spark"],
    drive: {
      storageQuota: {
        usage: String(6_420_000_000_000),
        usageInDrive: String(1_850_000_000_000),
        limit: String(20_000_000_000_000),
      },
      user: { emailAddress: "nama@contoh.com" },
    },
    prefs,
    prefs_rev: 1,
    spent: 184_200_000_000,
    accounting: {
      ack: 184_200_000_000,
      retry: 120_000_000,
      pending: 0,
      samples: [
        ["2026-12-26", 6_420_000_000_000],
        ["2026-12-24", 6_310_000_000_000],
        ["2026-12-22", 6_180_000_000_000],
        ["2026-12-20", 5_980_000_000_000],
      ],
    },
    tls: "4f9a8c12e7b3d051a6c2f890e1d4b732",
    grants: {
      mac: "browse, upload, restore, admin",
      spark: "browse, upload",
    },
    growth: 73_000_000_000,
  };

  const makeDevice = (name, platform, verified, bytes, avoided, snaps, pathPrefix, readonly = false) => ({
    device: name,
    last: "Archive",
    saved: String(avoided),
    power: "",
    jobs: [],
    schedules: [
      { id: 1, source: "", dest: "Archive", rule: "daily@02:00", next: nowSec + 36000, error: "" },
    ],
    history: [
      {
        id: 101,
        state: "done",
        hold: false,
        hash: "a1b2c3d4e5f6",
        checksum: "a1b2c3d4e5f6",
        attempts: 1,
        created: nowSec - 3600,
        path: pathPrefix,
        total: bytes,
        size: bytes,
        done: bytes,
        error: "",
        dest: "Archive",
        encrypted: true,
        remote: "1AbCdEfGhIjKlMnOp",
        finished: nowSec - 3500,
      },
    ],
    folders: [{ dest: "Archive", bytes, files: verified }],
    older: Math.round(bytes * 0.12),
    encrypted: true,
    count: 0,
    proven: { at: nowSec - 7200, ok: true, path: pathPrefix, detail: "Verified" },
    kit: { at: nowSec - 3000, file: `jalantol-${name}-2026-12-26-020500.jtkit`, newer: 0, drive: nowSec - 2900 },
    info: {
      verified,
      scrub: null,
      limits: { workers: 2, chunk_mib: 64, mbps: 40 },
      source: name === "studio" ? "D:\\Studio" : name === "mac" ? "/Users/nama/Studio" : "/home/nama/datasets",
      health: "",
      events: [
        { at: nowSec - 3500, op: "backup", detail: `Snapshot #${snaps} completed (${verified} files)` },
        { at: nowSec - 7200, op: "restore", detail: `Test restore passed (${pathPrefix})` },
      ],
      snapshots: [
        { id: snaps, at: nowSec - 3500, source: "", dest: "Archive", files: verified, excluded: 0 },
        { id: snaps - 1, at: nowSec - 89900, source: "", dest: "Archive", files: verified - 1, excluded: 0 },
      ],
      invalid: 0,
      remaining: 0,
      latest: nowSec - 3500,
      audit: "All versions checked",
      auditAt: nowSec - 86400,
      checked: nowSec - 1800,
      available: 420_000_000_000,
      scanned: verified,
      readonly,
      platform,
      congested: false,
      held: [],
      trashed: 0,
      deleted: 0,
    },
  });

  const devMap = {
    studio: makeDevice("studio", "windows", 42, 124_000_000_000, 18_000_000_000, 14, "Footage/Sunrise.mov"),
    mac: makeDevice("mac", "macos", 28, 85_000_000_000, 18_000_000_000, 11, "Exports/Final.mp4"),
    spark: makeDevice("spark", "linux", 19, 50_000_000_000, 0, 9, "Training/epoch-30.safetensors"),
  };

  const inventoryItems = {
    studio: [
      { id: 1, key: "studio:1:0", path: "Footage/Sunrise.mov", dest: "Archive", size: 86e9, hash: "hash0a1b2c3d4e5f", remote: "rem0", modified: nowSec - 20000000, finished: nowSec - 3500, alias: false },
      { id: 2, key: "studio:2:1", path: "Photos/RAW.zip", dest: "Archive", size: 28e9, hash: "hash3a1b2c3d4e5f", remote: "rem3", modified: nowSec - 12000000, finished: nowSec - 3500, alias: false },
      { id: 3, key: "studio:3:2", path: "Audio/Studio.wav", dest: "Archive", size: 18e9, hash: "hash4a1b2c3d4e5f", remote: "rem4", modified: nowSec - 5000000, finished: nowSec - 3500, alias: true },
      { id: 4, key: "studio:4:3", path: "Render/Forest.blend", dest: "Archive", size: 10e9, hash: "hash6a1b2c3d4e5f", remote: "rem6", modified: nowSec - 2000000, finished: nowSec - 3500, alias: false },
    ],
    mac: [
      { id: 5, key: "mac:5:0", path: "Exports/Final.mp4", dest: "Archive", size: 49e9, hash: "hash1a1b2c3d4e5f", remote: "rem1", modified: nowSec - 14000000, finished: nowSec - 4200, alias: false },
      { id: 6, key: "mac:6:1", path: "Audio/Studio.wav", dest: "Archive", size: 18e9, hash: "hash4a1b2c3d4e5f", remote: "rem4", modified: nowSec - 5000000, finished: nowSec - 4200, alias: false },
    ],
    spark: [
      { id: 7, key: "spark:7:0", path: "Training/epoch-30.safetensors", dest: "Archive", size: 36e9, hash: "hash2a1b2c3d4e5f", remote: "rem2", modified: nowSec - 9000000, finished: nowSec - 5100, alias: false },
      { id: 8, key: "spark:8:1", path: "Data/samples.parquet", dest: "Archive", size: 14e9, hash: "hash5a1b2c3d4e5f", remote: "rem5", modified: nowSec - 6000000, finished: nowSec - 5100, alias: false },
    ],
  };

  const errors = [];
  dash.on("pageerror", (e) => errors.push(e.message));
  await dash.exposeFunction("invoke", async (cmd, args = {}) => {
    if (cmd === "diagnostics") return { available: true, device: "studio", signedIn: true, port: 7440, locked: false, startup: true, restarts: 0 };
    if (cmd !== "drive_request") return {};
    const body = args.body || {};
    switch (body.op) {
      case "login":
        return { session: "desktop" };
      case "overview":
        return overview;
      case "status":
        return devMap[body.device] || devMap.studio;
      case "inventory":
        return { items: inventoryItems[body.device] || [], more: false, after: 0 };
      case "matches":
        return { items: [] };
      default:
        return {};
    }
  });
  await dash.addInitScript(() => {
    window.__TAURI__ = { core: { invoke: window.invoke } };
  });

  await dash.goto("http://desktop.test/index.html");
  await dash.waitForSelector("#main");
  await dash.waitForTimeout(800);
  await dash.locator("#notice").evaluate((e) => (e.hidden = true)).catch(() => {});

  // 2. Devices tab (all 3 paired devices, Mutual TLS, per-device grants)
  await dash.click('[data-tab="Devices"]');
  await dash.waitForSelector(".entry");
  await dash.waitForTimeout(400);
  await dash.evaluate(() => window.scrollTo(0, 0));
  await dash.screenshot({ path: shot("02-dashboard-devices.png"), fullPage: true });

  // 3. Storage tab (multi-device treemap grouped by Device, shared references save 18 GB)
  await dash.click('[data-tab="Storage"]');
  await dash.waitForSelector(".st-map");
  await dash.click('[data-storage="groupBy"][data-name="Device"]');
  await dash.waitForTimeout(400);
  await dash.evaluate(() => {
    document.getElementById("notice").hidden = true;
    window.scrollTo(0, 0);
  });
  await dash.screenshot({ path: shot("03-dashboard-storage-treemap.png"), fullPage: true });

  // 4. Storage Compare matching files dialog
  await dash.click('[data-storage="compare"]');
  await dash.getByText("Compare matching files").waitFor();
  await dash.waitForTimeout(300);
  await dash.screenshot({ path: shot("04-dashboard-storage-compare.png") });
  await dash.click("#close");
  await dash.waitForTimeout(200);

  // 5. Analytics tab
  await dash.click('[data-tab="Analytics"]');
  await dash.waitForSelector(".entry");
  await dash.waitForTimeout(400);
  await dash.evaluate(() => window.scrollTo(0, 0));
  await dash.screenshot({ path: shot("05-dashboard-analytics.png"), fullPage: true });

  await dash.close();
  if (errors.length) throw Error("dashboard page errors: " + errors.join("; "));
}

(async () => {
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  try {
    await captureDesktopShare(browser, shareOut);
    await captureMultiDevice(browser, multiOut);
    console.log("MULTI-DEVICE + DESKTOP-SHARE SHOTS PASSED");
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
