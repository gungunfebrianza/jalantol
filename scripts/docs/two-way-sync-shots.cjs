// Screenshots for the two-way sync post (Mac and Windows). Every command in a
// picture runs for real, in zsh, with the macOS release binary, against a
// demo share the same binary serves on 127.0.0.1. Between pictures the script
// edits the share's folder directly, as someone at the PC would.
//
//   node scripts/docs/two-way-sync-shots.cjs <archive.tar.gz> <out dir>
//
// Needs macOS, PLAYWRIGHT_CORE and CHROMIUM_PATH. Everything happens in a
// throwaway folder that is removed at the end: no key is stored, nothing is
// scheduled, and your own home folder is left alone.
const fs = require("node:fs"), os = require("node:os"), path = require("node:path");
const crypto = require("node:crypto");
const { spawn, execFileSync } = require("node:child_process");
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");

const [archive, out] = process.argv.slice(2);
if (!archive || !out || process.platform !== "darwin") throw Error("usage on macOS: two-way-sync-shots.cjs <archive.tar.gz> <out dir>");
// realpath: macOS reports /private/var/... for the temp folder.
const work = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "jalantol-2way-")));
const home = path.join(work, "nama");            // the Mac, as the reader's home
const pc = path.join(work, "pc", "Proyek");       // D:\Proyek on the PC
const key = "ContohKunciBukanKunciAsli000000000000";
const port = 7533, local = `127.0.0.1:${port}`, shown = "100.64.0.10";

// Files with made-up content of a plausible size.
function put(dir, rel, size, text) {
  const at = path.join(dir, rel);
  fs.mkdirSync(path.dirname(at), { recursive: true });
  fs.writeFileSync(at, text ?? crypto.randomBytes(size));
}
function prepare() {
  execFileSync("tar", ["-xzf", archive, "-C", work]);
  fs.mkdirSync(path.join(home, "Proyek"), { recursive: true });
  put(pc, "catatan-rapat.md", 0, "# Rapat proyek\n\n- tahap 1: riset\n");
  put(pc, "Laporan/anggaran-2027.xlsx", 92_000);
  put(pc, "Laporan/laporan-akhir.docx", 310_000);
  put(pc, "Desain/logo.png", 180_000);
  put(pc, "Desain/logo-lama.png", 150_000);
  put(pc, "Desain/poster-a3.png", 2_400_000);
  put(path.join(home, "Proyek"), "ide-baru.md", 0, "# Ide dari kereta\n\n- poster versi gelap\n");
}

const me = os.userInfo().username, host = os.hostname().replace(/\.local$/, "");
const clean = (s) => s.replaceAll(home, "/Users/nama").replaceAll(local, shown).replace(/^\n+|\s+$/g, "");
function check(s) {
  for (const bad of [me, host, work, os.homedir(), os.tmpdir()])
    if (bad && bad.length > 2 && s.includes(bad)) throw Error("a picture would show " + bad + ":\n" + s);
  return s;
}

// Commands in one zsh session, as the reader types them, with the key in
// JALANTOL_TOKEN (read -rs in the post) and jalantol on PATH. Output and
// errors are merged in order, as a terminal shows them, and `echo $?` shows
// the previous command's exit code.
const bin = path.join(work, path.basename(archive, ".tar.gz"));
const env = { HOME: home, USER: "nama", PATH: `${bin}:/usr/bin:/bin:/usr/sbin:/sbin`, LANG: "en_US.UTF-8", TERM: "xterm-256color", JALANTOL_TOKEN: key };
function zsh(script, timeout) {
  try {
    return execFileSync("/bin/zsh", ["-c", `cd ~ && ${script}`], { env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout });
  } catch (e) { return (e.stdout || "") + (e.stderr || ""); }
}
function run(...cmds) {
  const script = cmds.map((c, i) => `printf '\\036${i}\\036'; ${c === "echo $?" ? "echo $last" : c} 2>&1; last=$?`).join("; ");
  const parts = zsh(script).split(/\x1e\d+\x1e/).slice(1);
  return cmds.map((c, i) => [check(clean(c)), check(clean(parts[i] ?? ""))]);
}
// A command that keeps running (--every), stopped after `ms`. exec, so the
// signal stops jalantol itself, not only zsh.
const runFor = (cmd, ms) => [[check(clean(cmd)), check(clean(zsh(`exec ${cmd} 2>&1`, ms)))]];

async function terminal(browser, file, blocks, width = 980) {
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  const body = blocks.map(([cmd, output]) =>
    `<div><span class="p">nama@MacBook-Air ~ %</span> <span class="c">${esc(cmd)}</span></div>` +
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

const sync = `jalantol sync ${local} ~/Proyek --two-way`;
let server;
(async () => {
  fs.mkdirSync(out, { recursive: true });
  prepare();
  // The PC's share; HOME keeps its hash cache in the work folder too.
  server = spawn(path.join(bin, "jalantol"), ["serve", pc, "--write", "--port", String(port)],
    { env: { ...process.env, HOME: path.join(work, "pc"), JALANTOL_TOKEN: key }, stdio: "ignore" });
  await new Promise((r) => setTimeout(r, 1500));
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH });
  const shots = {};
  const shot = async (file, blocks) => { shots[file] = blocks; await terminal(browser, file, blocks); };

  await shot("01-dry-run.png", run(`${sync} --dry-run`));
  await shot("02-sync-pertama.png", run(sync, sync));

  // At the PC: a new budget. On the Mac: a line in the meeting notes.
  put(pc, "Laporan/anggaran-2027.xlsx", 95_000);
  await shot("03-edit-dua-sisi.png", run(`echo "- tahap 2: desain poster" >> ~/Proyek/catatan-rapat.md`, sync));

  await shot("04-hapus-kembali.png", run("rm ~/Proyek/Desain/logo-lama.png", sync, "ls ~/Proyek/Desain"));

  // Both sides edit the notes before the next sync.
  fs.appendFileSync(path.join(pc, "catatan-rapat.md"), "- tahap 2: cetak brosur (PC)\n");
  await shot("05-konflik.png", run(`echo "- tahap 3: pameran (Mac)" >> ~/Proyek/catatan-rapat.md`, sync, "echo $?"));

  await shot("06-simpan-dua-versi.png", run(`mv ~/Proyek/catatan-rapat.md ~/Proyek/"catatan-rapat (Mac).md"`, sync, "ls ~/Proyek"));

  // Merged by hand on the Mac, the extra copy deleted on both sides.
  fs.appendFileSync(path.join(home, "Proyek", "catatan-rapat.md"), "- tahap 3: pameran\n");
  for (const dir of [pc, path.join(home, "Proyek")]) fs.rmSync(path.join(dir, "catatan-rapat (Mac).md"));
  run(sync);
  // A conflict in the report, merged on the Mac afterwards.
  put(pc, "Laporan/laporan-akhir.docx", 312_000);
  put(path.join(home, "Proyek"), "Laporan/laporan-akhir.docx", 315_000);
  run(sync);
  put(path.join(home, "Proyek"), "Laporan/laporan-akhir.docx", 318_000);
  const push = `jalantol sync ${local} ~/Proyek --push --replace`;
  await shot("07-pilih-versi-mac.png", run(`${push} --dry-run`, push, sync));

  // A simulated attack on the PC: every file overwritten. Kept for the
  // picture only; the originals come back from the Mac right after.
  const files = execFileSync("find", [pc, "-type", "f", "!", "-name", ".*"], { encoding: "utf8" }).trim().split("\n");
  for (const f of files) fs.writeFileSync(f, "ENCRYPTED " + crypto.randomBytes(64).toString("hex"));
  await shot("08-max-change.png", run(`${sync} --max-change 30`, "echo $?"));
  run(push);

  // --every keeps running; this stops it after the first run.
  await shot("09-every.png", runFor(`${sync} --max-change 30 --every 300`, 3000));

  fs.writeFileSync(path.join(out, "two-way-sync-shots.json"), JSON.stringify(shots, null, 2));
  await browser.close();
})().catch((e) => { console.error(e); process.exitCode = 1; }).finally(() => {
  server?.kill();
  fs.rmSync(work, { recursive: true, force: true });
});
