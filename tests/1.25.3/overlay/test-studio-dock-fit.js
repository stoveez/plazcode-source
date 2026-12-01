// SPDX-License-Identifier: LicenseRef-PlazCode-Proprietary
// Studio dock (1.25.3): the window grows with its content (a red "bridge disconnected" banner used to push the
// prompt row and the buttons out of a window that stayed small), minimize/restore and close buttons work, and
// quitting PlazCode can never hang (it used to need Task Manager).
const fs = require("fs");
const assert = require("node:assert/strict");
const read = f => fs.readFileSync(f, "utf8");
let page = read("agent/src/studio_dock.html");
const core = n => read("core/" + n).replace(/<\//g, "<\\/");
page = page.replace("__PLAZCODE_I18N_CATALOG__", () => core("i18n-catalog.js")).replace("__PLAZCODE_I18N__", () => core("i18n.js")).replace("__PLAZCODE_MEDIA_UI__", () => core("media.js")).replace("__PLAZCODE_THEME_PRESETS__", () => core("theme-presets.js")).replace("__PLAZCODE_BACKDROP_FX__", () => core("backdrop-fx.js")).replace("__PLAZCODE_VERSION__", "test");
const dockRs = read("agent/src/studio_dock.rs"), mainRs = read("agent/src/main.rs");
assert(/DOCK_PILL_HEIGHT_LOGICAL: i32 = 48/.test(dockRs) && !/requested_height_logical\.clamp\(DOCK_MIN_HEIGHT_LOGICAL/.test(dockRs), "the window may shrink to the minimized height");
assert(/std::thread::spawn\(\|\| \{ std::thread::sleep\(Duration::from_secs\(6\)\); std::process::exit\(0\); \}\)/.test(mainRs) && /tokio::time::timeout\(Duration::from_secs\(4\)/.test(mainRs), "quitting has a time limit and a watchdog");
(async () => {
  // Same rule as the other real-browser checks: skip where no Chromium is installed (native jobs), unless required.
  let browser = null, why = "";
  if (process.env.PLAZCODE_TEST_BROWSER !== "skip") {
    try { const { chromium } = require("playwright"); const exe = process.env.PLAZCODE_CHROMIUM; browser = await chromium.launch(exe ? { executablePath: exe, args: ["--no-sandbox"] } : {}); } catch (error) { why = String((error && error.message) || error); }
  } else why = "PLAZCODE_TEST_BROWSER=skip";
  if (!browser) {
    if (process.env.PLAZCODE_REQUIRE_BROWSER === "1") throw new Error("Chromium is required for the Studio dock check: " + why);
    console.log("PASS Studio dock source checks; SKIP real-browser dock layout check (" + why.slice(0, 120) + ")"); return;
  }
  const p = await browser.newPage({ viewport: { width: 680, height: 88 } });
  await p.addInitScript(() => { window.__PLAZCODE_DOCK_BOOT__ = { apiUrl: "http://dock.test", key: "k" }; window.ipc = { postMessage: m => { (window.__ipc = window.__ipc || []).push(m); } }; });
  await p.route("http://dock.test/**", r => r.fulfill({ status: 401, contentType: "application/json", body: JSON.stringify({ error: "Unauthorized" }) }));
  await p.route("http://dock.test/", r => r.fulfill({ status: 200, contentType: "text/html", body: page }));
  await p.goto("http://dock.test/"); await p.waitForTimeout(1200);
  const fit = async () => {
    const h = (await p.evaluate(() => window.__ipc)).filter(x => x.startsWith("dock:height:")).map(x => +x.split(":")[2]).pop();
    await p.setViewportSize({ width: 680, height: h }); await p.waitForTimeout(250);
    return { h, m: await p.evaluate(() => { const r = s => { const e = document.querySelector(s), b = e.getBoundingClientRect(); return { bottom: Math.round(b.bottom), shown: getComputedStyle(e).display !== "none" }; }; return { strip: r(".dock-strip-row"), min: r("#dockMinBtn"), hide: r("#dockHideBtn") }; }) };
  };
  let r = await fit();
  assert(r.m.strip.bottom <= r.h && r.m.hide.bottom <= r.h, "normal dock fits");
  await p.evaluate(() => window.__plazcodeDockState({ bridge_connected: false, browser_agent: {}, providers: [] })); await p.waitForTimeout(500);
  r = await fit();
  assert(r.h > 100, "the window grows for the banner (" + r.h + ")");
  assert(r.m.strip.bottom <= r.h + 1 && r.m.min.bottom <= r.h && r.m.hide.bottom <= r.h, "prompt row and both buttons stay visible with the banner");
  await p.click("#dockMinBtn"); await p.waitForTimeout(400);
  r = await fit();
  assert(r.h <= 64 && !r.m.strip.shown && r.m.min.bottom <= r.h && r.m.hide.bottom <= r.h, "minimized dock is a short strip that keeps both buttons (" + r.h + ")");
  assert.equal(await p.evaluate(() => document.getElementById("dockMinBtn").title), "Restore dock");
  await p.click("#dockMinBtn"); await p.waitForTimeout(400);
  r = await fit();
  assert(r.m.strip.shown && r.m.strip.bottom <= r.h + 1, "restoring brings the prompt row back");
  await p.click("#dockHideBtn");
  assert((await p.evaluate(() => window.__ipc)).includes("dock:hide"), "the close button closes the dock");
  await browser.close();
  console.log("PASS Studio dock: the window grows with its content (banner no longer cuts off the prompt and buttons), minimize/restore and close work, and quitting is time-limited with a watchdog.");
})().catch(e => { console.error(e); process.exit(1); });
