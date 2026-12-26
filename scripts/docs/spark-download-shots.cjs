// Captures real Jalantol browser UI, CLI output, and Desktop Sync screenshots
// for the beginner "Download files from DGX Spark" blog post.
// Nothing touches a real Google account, keyring, or Jalantol data folder.
// Usage:
//   node scripts/docs/spark-download-shots.cjs <jalantol.exe> <out-dir>
const fs = require("node:fs"),
  os = require("node:os"),
  path = require("node:path");
const { spawn, execFileSync } = require("node:child_process");
const { createInterface } = require("node:readline");
const { chromium } = require(process.env.PLAYWRIGHT_CORE);

const [bin, outDir] = process.argv.slice(2);
if (!bin || !outDir) {
  console.error("Usage: node scripts/docs/spark-download-shots.cjs <jalantol-bin> <out-dir>");
  process.exit(2);
}

const repoRoot = path.resolve(__dirname, "..", "..");
const webDir = path.join(repoRoot, "web", "drive");

function makeDemoShare(dir) {
  fs.mkdirSync(path.join(dir, "sampel-gambar"), { recursive: true });
  fs.writeFileSync(path.join(dir, "sampel-gambar", "epoch30-grid.png"), Buffer.alloc(420_000, 0x42));
  fs.writeFileSync(path.join(dir, "sampel-gambar", "loss-curve.png"), Buffer.alloc(185_000, 0x43));
  fs.writeFileSync(path.join(dir, "checkpoint-epoch30.safetensors"), Buffer.alloc(4_800_000, 0x5a));
  fs.writeFileSync(path.join(dir, "laporan-evaluasi.pdf"), Buffer.alloc(640_000, 0x25));
  fs.writeFileSync(
    path.join(dir, "metrics.csv"),
    "epoch,train_loss,val_loss,accuracy\n10,0.412,0.445,0.841\n20,0.238,0.291,0.903\n30,0.142,0.214,0.936\n",
  );
  fs.writeFileSync(
    path.join(dir, "README-eksperimen.txt"),
    "Eksperimen fine-tune v2 di DGX Spark.\nEpoch terbaik: 30 (val_loss 0.214).\n",
  );
}

async function startShare(shareDir) {
  const child = spawn(bin, ["serve", shareDir, "--bind", "127.0.0.1", "--port", "0"], {
    windowsHide: true,
    stdio: ["ignore", "pipe", "pipe"],
  });
  let url = "",
    key = "";
  const rl = createInterface({ input: child.stdout });
  for await (const line of rl) {
    const u = line.match(/http:\/\/127\.0\.0\.1:\d+\//);
    if (u) url = u[0];
    const k = line.match(/Access key:\s*([0-9a-f]{32,})/i);
    if (k) key = k[1];
    if (url && key) break;
  }
  if (!url || !key) {
    child.kill();
    throw Error("Could not read share URL and access key from jalantol serve");
  }
  return { child, url, key };
}

async function captureBrowser(browser, url, key, outDir) {
  const shot = (name) => path.join(outDir, name);
  const page = await browser.newPage({
    viewport: { width: 1120, height: 820 },
    colorScheme: "light",
    reducedMotion: "reduce",
  });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));

  await page.goto(url);
  await page.waitForSelector("#gate:not([hidden])");
  // Show the standard example Tailscale address from the blog instead of 127.0.0.1:<ephemeral>.
  await page.evaluate(() => {
    document.querySelectorAll(".host").forEach((el) => (el.textContent = "100.64.0.10:7433"));
  });
  await page.waitForTimeout(200);
  await page.screenshot({ path: shot("01-browser-login-key.png"), fullPage: true });

  await page.fill("#key", key);
  await page.click("#connect button.primary");
  await page.waitForSelector("#browser:not([hidden])");
  await page.waitForSelector("#rows .row, #rows tr, #rows input[type='checkbox']");
  await page.evaluate(() => {
    document.querySelectorAll(".host").forEach((el) => (el.textContent = "100.64.0.10:7433"));
    const title = document.getElementById("title");
    if (title) title.textContent = "hasil-spark";
  });
  // Select 2 items so the Download ZIP bar is visible too.
  const boxes = page.locator("#rows input[type='checkbox']");
  const count = await boxes.count();
  if (count >= 2) {
    await boxes.nth(0).check();
    await boxes.nth(1).check();
  }
  await page.waitForSelector("#selection:not([hidden])");
  await page.waitForTimeout(250);
  await page.screenshot({ path: shot("02-browser-download-files.png"), fullPage: true });

  await page.close();
  if (errors.length) throw Error("browser UI page errors: " + errors.join("; "));
}

async function captureDesktopSync(browser, outDir) {
  const shot = (name) => path.join(outDir, name);
  const page = await browser.newPage({
    viewport: { width: 1120, height: 860 },
    colorScheme: "light",
    reducedMotion: "reduce",
  });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));

  await page.route("**/*", async (route) => {
    const name = new URL(route.request().url()).pathname.slice(1) || "sync.html";
    const file = path.join(webDir, name);
    if (!fs.existsSync(file)) return route.abort();
    await route.fulfill({ path: file });
  });

  const saved = {
    host: "100.64.0.10",
    folder: "D:\\Download-Spark",
    mode: "get",
    delete: false,
    replace: false,
    max_change: 30,
    interval: "1h",
  };
  const last = {
    ok: true,
    code: 0,
    dry: false,
    conflicts: [],
    out: [
      "[2026-12-26 21:40:12] Sync started",
      "GET  README-eksperimen.txt  (78 B)",
      "GET  metrics.csv  (99 B)",
      "GET  laporan-evaluasi.pdf  (640.0 kB)",
      "GET  checkpoint-epoch30.safetensors  (4.8 MB)",
      "GET  sampel-gambar/epoch30-grid.png  (420.0 kB)",
      "GET  sampel-gambar/loss-curve.png  (185.0 kB)",
      "Sync: 6 copied, 0 identical, 0 skipped",
    ].join("\n"),
    err: "",
  };

  await page.exposeFunction("invoke", async (cmd) => {
    switch (cmd) {
      case "sync_status":
        return { saved, locked: false, available: true, running: false, progress: "", last };
      case "sync_key_status":
        return "Key for 100.64.0.10:7433 stored in Windows Credential Manager (fingerprint 0123456789ab)";
      case "sync_schedule":
        throw Error("No scheduled sync");
      case "sync_trash_list":
        return "";
      default:
        return {};
    }
  });
  await page.addInitScript(() => {
    window.__TAURI__ = { core: { invoke: window.invoke } };
  });

  await page.goto("http://desktop.test/sync.html");
  await page.waitForSelector("#host");
  await page.waitForTimeout(400);
  await page.screenshot({ path: shot("03-desktop-sync-download.png"), fullPage: true });
  await page.close();
  if (errors.length) throw Error("desktop sync page errors: " + errors.join("; "));
}

(async () => {
  fs.mkdirSync(outDir, { recursive: true });
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-spark-dl-"));
  const shareDir = path.join(tmp, "hasil-spark");
  const dlDir = path.join(tmp, "download");
  makeDemoShare(shareDir);
  fs.mkdirSync(dlDir, { recursive: true });

  const { child, url, key } = await startShare(shareDir);
  const hostPort = new URL(url).host;
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  try {
    await captureBrowser(browser, url, key, outDir);
    await captureDesktopSync(browser, outDir);

    // Run real `ls` and `get` against the live local share to confirm exact CLI output.
    const env = { ...process.env, JALANTOL_TOKEN: key };
    const lsOut = execFileSync(bin, ["ls", hostPort], { env, encoding: "utf8" });
    const getOut = execFileSync(
      bin,
      ["get", hostPort, "checkpoint-epoch30.safetensors", path.join(dlDir, "checkpoint-epoch30.safetensors")],
      { env, encoding: "utf8" },
    );
    console.log("=== REAL LS OUTPUT ===\n" + lsOut.trim());
    console.log("=== REAL GET OUTPUT ===\n" + getOut.trim());
    console.log("SPARK-DOWNLOAD SHOTS PASSED");
  } finally {
    await browser.close();
    child.kill();
    fs.rmSync(tmp, { recursive: true, force: true });
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
