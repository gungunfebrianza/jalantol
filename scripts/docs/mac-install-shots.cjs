// Screenshots for the macOS install guide. Every terminal command runs for
// real, on a Mac, against the release archive in a throwaway home folder; the
// share and its browser page come from the release binary serving demo data
// on 127.0.0.1. The desktop pages are web/drive from <git ref> with a stubbed
// app behind them, so no real folder, sign-in or key can show.
//
//   node scripts/docs/mac-install-shots.cjs <archive.tar.gz> <out dir> [git ref]
//
// Needs macOS, PLAYWRIGHT_CORE and CHROMIUM_PATH. The archive and its .sha256
// file are copied into the throwaway ~/Downloads and marked as quarantined,
// the way Safari marks a download. Nothing outside the work folder changes.
const fs = require("node:fs"), os = require("node:os"), path = require("node:path");
const { spawn, execFileSync } = require("node:child_process");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");

const [archive, out, ref = "HEAD"] = process.argv.slice(2);
if (!archive || !out || process.platform !== "darwin") throw Error("usage on macOS: mac-install-shots.cjs <archive.tar.gz> <out dir> [git ref]");
const root = path.resolve(__dirname, "../..");
const name = path.basename(archive, ".tar.gz");
const version = name.split("-")[1];
// realpath: macOS reports /private/var/... for the temp folder.
const work = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-mac-")));
const home = path.join(work, "nama");
const share = path.join(home, "Berbagi");
const key = "ContohKunciBukanKunciAsli000000000000";
const port = 7533, local = `127.0.0.1:${port}`, shown = "127.0.0.1:7433";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Sizes are set without writing the bytes: nothing here is downloaded.
function file(rel, size, date) {
  const at = path.join(share, rel);
  fs.mkdirSync(path.dirname(at), { recursive: true });
  fs.closeSync(fs.openSync(at, "w"));
  fs.truncateSync(at, size);
  fs.utimesSync(at, new Date(date), new Date(date));
}
function prepare() {
  const dl = path.join(home, "Downloads");
  fs.mkdirSync(dl, { recursive: true });
  for (const f of [archive, archive + ".sha256"]) {
    const to = path.join(dl, path.basename(f));
    fs.copyFileSync(f, to);
    execFileSync("xattr", ["-w", "com.apple.quarantine", "0083;00000000;Safari;", to]);
  }
  file("Foto Liburan/pantai-kuta.jpg", 4200000, "2026-12-20T16:03");
  file("Foto Liburan/sunrise-bromo.jpg", 5100000, "2026-12-21T05:42");
  file("Foto Liburan/tebing-uluwatu.heic", 2900000, "2026-12-21T17:10");
  file("Dokumen/catatan-rapat.docx", 48000, "2026-12-23T14:12");
  file("Dokumen/anggaran-2027.xlsx", 92000, "2026-12-22T09:50");
  file("Video/drone-ijen.mov", 1288000000, "2026-12-19T07:45");
  file("README.txt", 900, "2026-12-24T10:05");
  fs.mkdirSync(path.join(share, "Inbox"));
  for (const [dir, date] of [["Foto Liburan", "2026-12-21T17:10"], ["Dokumen", "2026-12-23T14:12"], ["Video", "2026-12-19T07:45"], ["Inbox", "2026-12-24T08:00"]])
    fs.utimesSync(path.join(share, dir), new Date(date), new Date(date));
}

// What a reader would see: their own home folder, and the default port.
const me = os.userInfo().username, host = os.hostname().replace(/\.local$/, "");
const clean = (s) => s.replaceAll(home, "/Users/nama").replaceAll(local, shown)
  .replace(/^\n+|\s+$/g, "");
function check(s) {
  for (const bad of [me, host, work, os.homedir(), os.tmpdir()])
    if (bad && bad.length > 2 && s.includes(bad)) throw Error("a picture would show " + bad + ":\n" + s);
  return s;
}

// Runs one command in zsh, as the reader would type it, in the throwaway home.
function zsh(cwd, cmd) {
  const env = { HOME: home, USER: "nama", PATH: "/usr/bin:/bin:/usr/sbin:/sbin", LANG: "en_US.UTF-8", TERM: "xterm-256color" };
  try {
    return execFileSync("/bin/zsh", ["-c", `source ~/.zshrc 2>/dev/null; cd ${cwd} && ${cmd}`], { env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  } catch (e) { return (e.stdout || "") + (e.stderr || ""); }
}
// [cwd, command] pairs, run in order; the prompt shows the folder as zsh does.
const run = (steps) => steps.map(([cwd, cmd]) => [cwd, cmd, check(clean(zsh(cwd, cmd)))]);

async function terminal(browser, file, blocks, width = 980) {
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  const dir = (cwd) => cwd === "~" ? "~" : cwd.split("/").pop();
  const body = blocks.map(([cwd, cmd, output]) =>
    `<div><span class="p">nama@MacBook-Air ${esc(dir(cwd))} %</span> <span class="c">${esc(cmd)}</span></div>` +
    (output ? `<pre>${esc(output)}</pre>` : "")).join("");
  const page = await browser.newPage({ viewport: { width, height: 200 } });
  await page.setContent(`<!doctype html><style>
    body{margin:0;background:#1d1d1f;font-family:-apple-system,"SF Pro Text","Helvetica Neue",sans-serif}
    .w{margin:14px;border-radius:10px;overflow:hidden;box-shadow:0 10px 30px #0009;border:1px solid #4a4a4a}
    .t{background:#323233;color:#cfcfcf;font-size:13px;height:28px;display:flex;align-items:center;justify-content:center;position:relative}
    .d{position:absolute;left:12px;top:8px;display:flex;gap:8px}.d i{width:12px;height:12px;border-radius:50%;display:block}
    .s{background:#1e1e1e;color:#e6e6e6;font:13.5px/1.45 Menlo,"SF Mono",monospace;padding:10px 14px 14px}
    pre{margin:0 0 6px;font:inherit;white-space:pre-wrap}.p{color:#e6e6e6}.c{color:#7ee787;font-weight:600}
  </style><div class="w"><div class="t"><span class="d"><i style="background:#ff5f57"></i><i style="background:#febc2e"></i><i style="background:#28c840"></i></span>nama — -zsh</div><div class="s">${body}</div></div>`);
  const box = await page.locator(".w").boundingBox();
  await page.setViewportSize({ width, height: Math.ceil(box.height + 28) });
  await page.screenshot({ path: path.join(out, file) });
  await page.close();
}

// A desktop page inside a macOS window frame.
async function framed(browser, file, png, title) {
  const data = fs.readFileSync(png).toString("base64");
  const page = await browser.newPage({ viewport: { width: 1200, height: 300 } });
  await page.setContent(`<!doctype html><style>
    body{margin:0;background:#1d1d1f;font-family:-apple-system,"Helvetica Neue",sans-serif}
    .w{display:inline-block;margin:18px;border-radius:10px;overflow:hidden;box-shadow:0 12px 34px #000a;border:1px solid #4a4a4a}
    .t{background:#2c2c2e;color:#d0d0d0;font-size:13px;height:28px;display:flex;align-items:center;justify-content:center;position:relative}
    .d{position:absolute;left:12px;top:8px;display:flex;gap:8px}.d i{width:12px;height:12px;border-radius:50%;display:block}
    img{display:block}
  </style><div class="w"><div class="t"><span class="d"><i style="background:#ff5f57"></i><i style="background:#febc2e"></i><i style="background:#28c840"></i></span>${title}</div><img src="data:image/png;base64,${data}"></div>`);
  const box = await page.locator(".w").boundingBox();
  await page.setViewportSize({ width: Math.ceil(box.width + 36), height: Math.ceil(box.height + 36) });
  await page.screenshot({ path: path.join(out, file) });
  await page.close();
  fs.rmSync(png);
}

// web/drive as it was at `ref`, so the pictures match that release.
function webDrive() {
  const tar = path.join(work, "web.tar");
  execFileSync("git", ["-C", root, "archive", "-o", tar, ref, "web/drive"]);
  execFileSync("tar", ["-xf", tar, "-C", work]);
  return path.join(work, "web", "drive");
}

async function desktop(browser, page, file, state, fill = {}) {
  const app = await browser.newPage({ viewport: { width: 1130, height: 800 }, colorScheme: "dark" });
  await app.addInitScript((state) => {
    // Every command answers with the page's state; keys_status is text.
    window.__TAURI__ = {
      core: { invoke: async (cmd) => cmd === "keys_status" ? "" : structuredClone(state) },
      webview: { getCurrentWebview: () => ({ onDragDropEvent: () => {} }) },
    };
  }, state);
  await app.goto(`file://${page}`);
  await app.waitForTimeout(600);
  for (const [id, value] of Object.entries(fill)) {
    if (typeof value === "boolean") await app.locator("#" + id).setChecked(value);
    else await app.evaluate(([id, value]) => { const f = document.getElementById(id); f.value = value; f.dispatchEvent(new Event("input")); }, [id, value]);
  }
  // The page's own check, as after Browse: it enables the next button.
  await app.evaluate(() => { if (typeof ready === "function") ready(); document.activeElement?.blur(); });
  await app.waitForTimeout(200);
  check(clean(await app.evaluate(() => document.body.innerText + [...document.querySelectorAll("input")].map((i) => i.value).join("\n"))));
  const png = path.join(work, "raw-" + file);
  await app.screenshot({ path: png });
  await app.close();
  await framed(browser, file, png, "Jalantol Drive");
}

(async () => {
  fs.mkdirSync(out, { recursive: true });
  prepare();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  let server;
  try {
    const dl = "~/Downloads", app = "~/Applications/Jalantol";
    await terminal(browser, "01-cek-mac.png", run([["~", "uname -m"], ["~", "sw_vers"]]));
    await terminal(browser, "02-cek-sha256.png", run([
      [dl, `ls ${name}*`],
      [dl, `shasum -a 256 -c ${name}.tar.gz.sha256`],
    ]));
    // From 0.8.5 the folder holds Jalantol.app, and jalantol is a link into it.
    const listing = execFileSync("tar", ["-tzf", archive], { encoding: "utf8" });
    const marked = listing.includes("/Jalantol.app/") ? "Jalantol.app" : "jalantol";
    await terminal(browser, "03-ekstrak-dan-karantina.png", run([
      [dl, `tar -xzf ${name}.tar.gz`],
      [dl, `ls ${name}`],
      [dl, `xattr ${name}/${marked}`],
      [dl, `xattr -dr com.apple.quarantine ${name}`],
      [dl, `xattr ${name}/${marked}`],
    ]));
    await terminal(browser, "04-pindahkan-dan-path.png", run([
      [dl, `mkdir -p ${app}`],
      [dl, `cp -R ${name}/ ${app}/`],
      [dl, `ls ${app}`],
      [dl, `echo 'export PATH="$HOME/Applications/Jalantol:$PATH"' >> ~/.zshrc`],
      [dl, "source ~/.zshrc"],
      [dl, "cd ~"],
      ["~", "which jalantol"],
      ["~", "jalantol --version"],
    ]));
    await terminal(browser, "05-bantuan.png", run([["~", "jalantol --help"]]));

    // The share, from the copy the guide installs.
    const exe = path.join(home, "Applications", "Jalantol", "jalantol");
    server = spawn(exe, ["serve", share, "--write", "--port", String(port)], {
      env: { ...process.env, HOME: home, JALANTOL_TOKEN: key, JALANTOL_CACHE_DIR: path.join(work, "cache") },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let banner = "";
    server.stdout.on("data", (d) => (banner += d));
    for (let i = 0; i < 50 && !banner.includes("Press Ctrl+C"); i++) await sleep(100);
    await terminal(browser, "06-serve.png", [["~", "jalantol serve ~/Berbagi --write", check(clean(banner))]]);

    const open = async (viewport) => {
      const page = await browser.newPage({ viewport, timezoneId: "Asia/Jakarta", locale: "en-US" });
      await page.addInitScript(([local, shown]) => {
        addEventListener("DOMContentLoaded", () => {
          const fix = () => {
            const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
            for (let n; (n = walker.nextNode()); )
              if (n.textContent.includes(local)) n.textContent = n.textContent.replace(local, shown);
          };
          new MutationObserver(fix).observe(document.body, { subtree: true, childList: true, characterData: true });
          fix();
        });
      }, [local, shown]);
      await page.goto(`http://${local}/`);
      return page;
    };
    let page = await open({ width: 1080, height: 720 });
    await page.screenshot({ path: path.join(out, "07-browser-minta-kunci.png") });
    await page.fill("#key", key);
    await page.click("#connect button");
    await page.locator(".item").first().waitFor();
    await page.mouse.move(1070, 10);
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(out, "08-browser-daftar-file.png"), fullPage: true });
    await page.close();

    // The desktop app, with this Mac's defaults.
    const drive = webDrive();
    // From 0.8.5 the suggested device name is the computer's (here "MacBook Air").
    const base = { available: true, starting: false, locked: false, notice: "", restarts: 0, busy: false, port: null, startup: false, log: [], config: null, device: version >= "0.8.5" ? "macbook-air" : "mac" };
    await desktop(browser, path.join(drive, "setup.html"), "09-desktop-setup-awal.png", { ...base, signedIn: false });
    await desktop(browser, path.join(drive, "setup.html"), "10-desktop-setup-terisi.png", { ...base, signedIn: true },
      { device: "macbook-nama", source: "/Users/nama/Documents/Penting", restore: "/Users/nama/Jalantol-Restores" });
    const shareState = { available: true, starting: false, locked: false, notice: "", windows: false, saved: null, running: null };
    await desktop(browser, path.join(drive, "share.html"), "11-desktop-share-pilih-folder.png", shareState,
      { folder: "/Users/nama/Berbagi", tailscale: true, write: true });
    await desktop(browser, path.join(drive, "share.html"), "12-desktop-share-berjalan.png", {
      ...shareState,
      running: { folder: "/Users/nama/Berbagi", write: true, tailscale: true, keep: false, url: "http://100.64.0.10:7433/", key },
    });
    console.log(`Jalantol ${version}; wrote ${fs.readdirSync(out).join(", ")}`);
  } finally {
    await browser.close();
    server?.kill();
    fs.rmSync(work, { recursive: true, force: true });
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
