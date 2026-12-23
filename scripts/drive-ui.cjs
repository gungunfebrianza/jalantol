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
    await page.goto(url);
    const click = async (s) => page.locator(s).first().click();
    await page.fill("#owner", "wrong");
    await click("#login button");
    await page.getByText(/Invalid key/).waitFor();
    await page.fill("#owner", "demo");
    await click("#login button");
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
    await page.fill("#daily", "200");
    await click("#submit");
    await page.getByText("200 GB limit").waitFor();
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
