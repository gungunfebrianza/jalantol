// The pictures and the demo animation at the top of the README, taken from the
// real share page and desktop page against demo data.
//
//   node scripts/docs/readme-shots.cjs <release jalantol> <out dir>
//
// Needs PLAYWRIGHT_CORE, CHROMIUM_PATH and ffmpeg. The address is redrawn as
// 100.64.0.10:7433. desktop-share.png is web/drive/share.html with a stubbed
// app behind it, so no real folder or key can show.
const fs = require("fs"), os = require("os"), path = require("path");
const { spawn, execFileSync } = require("child_process");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");

const [bin, out] = process.argv.slice(2);
if (!bin || !out) throw Error("usage: readme-shots.cjs <jalantol> <out dir>");
const root = path.resolve(__dirname, "../..");
const work = fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-readme-"));
const studio = path.join(work, "Studio");
const key = "ContohKunciBukanKunciAsli000000000000";
const port = 7497, local = `127.0.0.1:${port}`, shown = "100.64.0.10:7433";

// Sizes are set without writing the bytes: nothing here is downloaded.
function file(name, size, date) {
  const at = path.join(studio, name);
  fs.mkdirSync(path.dirname(at), { recursive: true });
  fs.closeSync(fs.openSync(at, "w"));
  fs.truncateSync(at, size);
  fs.utimesSync(at, new Date(date), new Date(date));
}
function demo() {
  file("Datasets/train.parquet", 7e7, "2026-12-20T16:03");
  file("Footage/A001.mov", 9e8, "2026-12-18T06:31");
  file("Renders/teaser.mp4", 4e7, "2026-12-24T17:20");
  fs.mkdirSync(path.join(studio, "Inbox"));
  file("Bromo sunrise.mp4", 391600000, "2026-12-18T06:20");
  file("Color grade v3.cube", 1100000, "2026-12-24T10:05");
  file("Drone pass over Ijen.mov", 1288000000, "2026-12-21T07:45");
  file("Location notes.md", 4800, "2026-12-22T09:50");
  file("Shot list.csv", 33000, "2026-12-23T14:12");
  for (const [dir, date] of [["Datasets", "2026-12-20T16:03"], ["Footage", "2026-12-18T06:31"], ["Inbox", "2026-12-23T01:42"], ["Renders", "2026-12-24T17:20"]])
    fs.utimesSync(path.join(studio, dir), new Date(date), new Date(date));
}

// The address as a visitor on the tailnet would see it, and a pointer that
// glides, for the animation.
async function dress(page) {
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
}

(async () => {
  demo();
  fs.mkdirSync(out, { recursive: true });
  const server = spawn(bin, ["serve", studio, "--write", "--port", String(port)], {
    env: { ...process.env, JALANTOL_TOKEN: key, JALANTOL_CACHE_DIR: path.join(work, "cache") },
    stdio: "ignore",
  });
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH });
  try {
    await new Promise(done => setTimeout(done, 1500));
    const open = async (viewport, scale = 2) => {
      const page = await browser.newPage({ viewport, deviceScaleFactor: scale, timezoneId: "Asia/Jakarta", locale: "en-US" });
      await dress(page);
      await page.goto(`http://${local}/`);
      return page;
    };
    const connect = async page => {
      await page.fill("#key", key);
      await page.click("#connect button");
      await page.locator(".item").first().waitFor();
    };
    const tick = (page, name) => page.locator(".item", { hasText: name }).locator("input[type=checkbox]");

    // Stills.
    let page = await open({ width: 1080, height: 900 });
    await connect(page);
    await tick(page, "Bromo sunrise.mp4").check();
    await tick(page, "Color grade v3.cube").check();
    await page.screenshot({ path: path.join(out, "studio.png"), fullPage: true });
    await page.close();

    page = await open({ width: 420, height: 640 });
    await page.screenshot({ path: path.join(out, "connect.png") });
    await connect(page);
    await page.locator(".item", { hasText: "Inbox" }).locator("button, a").last().click();
    await page.waitForTimeout(600);
    const photo = path.join(work, "Behind the scenes.jpg");
    fs.writeFileSync(photo, require("crypto").randomBytes(6 << 20));
    const net = await page.context().newCDPSession(page);
    await net.send("Network.enable");
    await net.send("Network.emulateNetworkConditions", { offline: false, latency: 20, downloadThroughput: -1, uploadThroughput: 700 * 1024 });
    await page.locator("input[type=file]").setInputFiles(photo);
    await page.waitForTimeout(3500);
    await page.screenshot({ path: path.join(out, "upload.png") });
    await page.close();

    // The desktop app's Share a folder page.
    const app = await browser.newPage({ viewport: { width: 1130, height: 700 }, colorScheme: "dark" });
    await app.addInitScript(state => {
      window.__TAURI__ = { core: { invoke: async () => structuredClone(state) } };
    }, {
      available: true, starting: false, locked: false, notice: "", windows: false,
      running: { folder: "/home/nama/Studio", write: false, tailscale: true, keep: false, url: `http://${shown}/`, key },
    });
    await app.goto(`file://${root}/web/drive/share.html`);
    await app.waitForTimeout(700);
    await app.screenshot({ path: path.join(out, "desktop-share.png"), fullPage: true });
    await app.close();

    // The animation: connect, pick, look around, send a file.
    fs.rmSync(path.join(studio, "Inbox"), { recursive: true });
    fs.mkdirSync(path.join(studio, "Inbox"));
    fs.utimesSync(path.join(studio, "Inbox"), new Date("2026-12-23T01:42"), new Date("2026-12-23T01:42"));
    page = await open({ width: 900, height: 760 }, 1);
    const frames = [];
    const shot = async seconds => {
      const name = path.join(work, `f${String(frames.length).padStart(3, "0")}.png`);
      await page.screenshot({ path: name });
      frames.push([name, seconds]);
    };
    let at = { x: 760, y: 640 };
    const point = () => page.evaluate(({ x, y }) => {
      let p = document.getElementById("demo-pointer");
      if (!p) {
        p = document.createElement("div");
        p.id = "demo-pointer";
        p.innerHTML = '<svg width="26" height="26" viewBox="0 0 24 24"><path d="M5 2l14 11h-7l4 8-3 1.5-4-8-4 5z" fill="#111" stroke="#fff" stroke-width="1.5"/></svg>';
        p.style.cssText = "position:fixed;z-index:99999;pointer-events:none";
        document.body.append(p);
      }
      p.style.left = x + "px";
      p.style.top = y + "px";
    }, at);
    const glide = async target => {
      const box = await target.boundingBox();
      const to = { x: box.x + box.width / 2, y: box.y + box.height / 2 }, from = at;
      for (let i = 1; i <= 7; i++) {
        const t = i / 7, ease = t * t * (3 - 2 * t);
        at = { x: from.x + (to.x - from.x) * ease, y: from.y + (to.y - from.y) * ease };
        await point();
        await shot(0.07);
      }
    };
    await point();
    await shot(1);
    await glide(page.locator("#key"));
    for (let i = 8; i <= key.length; i += 10) {
      await page.fill("#key", key.slice(0, i));
      await shot(0.12);
    }
    await page.fill("#key", key);
    await glide(page.locator("#connect button"));
    await connect(page);
    await point();
    await shot(1.4);
    for (const name of ["Bromo sunrise.mp4", "Color grade v3.cube"]) {
      await glide(tick(page, name));
      await tick(page, name).check();
      await shot(0.5);
    }
    await shot(1.2);
    await glide(page.locator("button", { hasText: "Clear" }));
    await page.locator("button", { hasText: "Clear" }).click();
    await shot(0.4);
    const inbox = page.locator(".item", { hasText: "Inbox" }).locator("button, a").last();
    await glide(inbox);
    await inbox.click();
    await page.waitForTimeout(600);
    await point();
    await shot(0.9);
    await glide(page.locator("#upload"));
    const slow = await page.context().newCDPSession(page);
    await slow.send("Network.enable");
    await slow.send("Network.emulateNetworkConditions", { offline: false, latency: 20, downloadThroughput: -1, uploadThroughput: 1500 * 1024 });
    await page.locator("input[type=file]").setInputFiles(photo);
    for (let i = 0; i < 12; i++) {
      await page.waitForTimeout(350);
      await shot(0.3);
    }
    await page.locator(".item", { hasText: "Behind the scenes" }).waitFor({ timeout: 30000 });
    await point();
    await shot(2.5);

    const list = path.join(work, "frames.txt");
    fs.writeFileSync(list, frames.map(([f, s]) => `file '${f}'\nduration ${s}\n`).join("") + `file '${frames.at(-1)[0]}'\n`);
    execFileSync("ffmpeg", ["-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", list,
      "-vf", "scale=820:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle",
      "-fps_mode", "vfr", "-loop", "0", path.join(out, "demo.gif")]);
    console.log(`${frames.length} frames; wrote ${fs.readdirSync(out).join(", ")}`);
  } finally {
    await browser.close();
    server.kill();
    fs.rmSync(work, { recursive: true, force: true });
  }
})().catch(e => {
  console.error(e);
  process.exit(1);
});
