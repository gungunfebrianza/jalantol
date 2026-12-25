// Renders desktop/icons/icon.svg into the icons the builds use:
//   icon.png       128 px, the tray and window icon
//   icon-1024.png  the source for Jalantol.app's icon (scripts/package-macos.sh)
//   icon.ico       16 to 256 px for the Windows programs
//
//   PLAYWRIGHT_CORE=.../node_modules/playwright-core CHROMIUM_PATH=.../chrome \
//     node scripts/render-icons.cjs
//
// Run it after changing icon.svg and commit the results.
const fs = require("node:fs"), path = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
const dir = path.join(__dirname, "..", "desktop", "icons");
const svg = fs.readFileSync(path.join(dir, "icon.svg"), "utf8");

(async () => {
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const page = await browser.newPage();
  const render = async (size) => {
    await page.setViewportSize({ width: size, height: size });
    await page.setContent(
      `<style>html,body{margin:0;background:transparent}svg{display:block;width:${size}px;height:${size}px}</style>${svg}`,
    );
    return page.screenshot({ omitBackground: true, clip: { x: 0, y: 0, width: size, height: size } });
  };
  fs.writeFileSync(path.join(dir, "icon.png"), await render(128));
  fs.writeFileSync(path.join(dir, "icon-1024.png"), await render(1024));
  // An .ico of PNG images (Windows Vista and later), largest last.
  const sizes = [16, 24, 32, 48, 64, 128, 256];
  const images = [];
  for (const size of sizes) images.push(await render(size));
  const header = Buffer.alloc(6 + 16 * sizes.length);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(sizes.length, 4);
  let offset = header.length;
  sizes.forEach((size, i) => {
    const at = 6 + 16 * i;
    header.writeUInt8(size % 256, at); // 0 means 256
    header.writeUInt8(size % 256, at + 1);
    header.writeUInt16LE(1, at + 4); // planes
    header.writeUInt16LE(32, at + 6); // bits per pixel
    header.writeUInt32LE(images[i].length, at + 8);
    header.writeUInt32LE(offset, at + 12);
    offset += images[i].length;
  });
  fs.writeFileSync(path.join(dir, "icon.ico"), Buffer.concat([header, ...images]));
  await browser.close();
  console.log("Rendered icon.png, icon-1024.png and icon.ico in desktop/icons");
})();
