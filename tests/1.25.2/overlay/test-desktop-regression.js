const fs = require("fs");
const crypto = require("crypto");

const baseline = {
  "core/agent_skills.js": "cd3647191f824b4ff0e1011b0fecad868e198f76",
  "core/animlib.js": "1b86d368f5fe3c756750ccc706e95782d8a1e932",
  "core/config.js": "5474bb62f81fc69dab1ca8b596aa65a64a57571b",
  "core/headless-builder.js": "1f35c3e3009e9f63843faa8d83c9e5aeaa84bfb0",
  "core/luau-knowledge.js": "08efbd4b88b931b21e2260e30e21799dbb060f03",
  "core/main.js": "70dd9de201afdb4564306938a4b2fbfe50a0b369",
  "core/motion-interchange.js": "038afa13a5b59c030a809abf7d617a36f2fae82d",
  "core/motion-preview.js": "73acfacd2eded506966a3dd3b57b8a092d698e57",
  "core/motion-tools.js": "24d3ccf9ff14f4734481a7b0b42f9e3eb632d513",
  "core/parser.js": "4efcdb69148ede8b4e8d7d3226350e0db8a016dd",
  "core/studio_daily.js": "56632a6bd1a81ddeded243ff9d740e4b75a4fa34",
  "core/studio_gui.js": "726793b63c24b3fd128be60e6f3fb98e60a19243",
  "core/studio_plus.js": "c149c47cc7d178e3aa87f39539cc3c1420bff065",
  "core/studio_skills.js": "43bf4111ff4f02508bfd077b15390642885c809e",
  "providers/arena.js": "df35c28346fe65cbff7c941f8d076f3b71a8df5f",
  "providers/chatgpt-cm.js": "ef4237f2e24d523632f631c1ebdcedfb135d1993",
  "providers/chatgpt.js": "6f7d1f33b61895bad7af87383d28b2ef3dd93e82",
  "providers/claude.js": "af347cc2789c9fd1b7ff94763a2edbaace423736",
  "providers/copilot.js": "e34b72afb18e46c19475dddf0d5f9fe63f164422",
  "providers/crax-net.js": "7ae625d13f68d7121b9bdef2aded7f4b58f3d7b9",
  "providers/crax.js": "831afe13f87267603c6820c38ed75030ba2cdc40",
  "providers/deepseek.js": "3c270c0c4ec1617ff781673fb518c5da830c1c01",
  "providers/freebuff.js": "106a23420d6c01a9ae00c3226298e09cb6dba466",
  "providers/gemini.js": "2eb8990c67169a9b602c31c733abf0fef6f0811e",
  "providers/glm.js": "1b71f9d84cf4d0b056ffd5bef8ca485372df7014",
  "providers/kimi.js": "5b65b4f0f5ad5fba4cf7c164bf9f45ab7446db0c",
  "providers/meta.js": "6749a88f0a362db4ddca4dd09ae05554860dd646",
  "providers/notion.js": "af835cf3be8843879301a6dab431e30017daca29",
  "providers/oxalpha.js": "f593a98faa3d0bb3fca34f1015aad24f36b2305b",
  "providers/qwen-net.js": "11b800ed35ada1a080c8a8f37d6328d23d3e4ed6",
  "providers/qwen.js": "7317581d390d1f96b4d14ae6d85b4c907a043564",
  "providers/useai.js": "04c23dab7b6f43383765d20ce35905fac547be8a",
  "providers/mimo.js": "2581bfff4ce8490970705273b2d03096874f0c9e"
};
const requiredProviders = [
  "providers/deepseek.js",
  "providers/chatgpt.js",
  "providers/claude.js",
  "providers/gemini.js",
  "providers/kimi.js",
  "providers/glm.js",
  "providers/qwen.js",
  "providers/arena.js",
  "providers/freebuff.js",
  "providers/crax.js",
  "providers/useai.js",
  "providers/mimo.js",
  "providers/oxalpha.js",
  "providers/notion.js",
  "providers/grok.js",
  "providers/aistudio.js",
  "providers/mistral.js",
  "providers/workbuddy.js"
];

function gitBlobSha(path) {
  const body = Buffer.from(fs.readFileSync(path, "utf8").replace(/\r\n/g, "\n"));
  const header = Buffer.from("blob " + body.length + "\0");
  return crypto.createHash("sha1").update(header).update(body).digest("hex");
}

for (const [path, expected] of Object.entries(baseline)) {
  if (!fs.existsSync(path)) throw new Error("Protected PlazCode file missing: " + path);
  const actual = gitBlobSha(path);
  if (actual !== expected) throw new Error("Protected PlazCode file changed: " + path + "\nexpected " + expected + "\nactual   " + actual);
}

for (const path of requiredProviders) {
  if (!fs.existsSync(path)) throw new Error("Supported provider missing: " + path);
}

const manifest = JSON.parse(fs.readFileSync("manifest.json", "utf8"));
if (manifest.version !== "1.25.2") throw new Error("Expected extension version 1.25.2");

const cargoToml = fs.readFileSync("agent/Cargo.toml", "utf8");
const cargoVersion = cargoToml.match(/^version = "([^"]+)"/m)?.[1];
if (!cargoVersion) throw new Error("Could not read desktop package version from agent/Cargo.toml");
if (cargoVersion !== "1.25.2") throw new Error("Unexpected desktop version: " + cargoVersion);
// Provider DOM hardening is intentional and covered by differential and preservation suites.
// Intentional core/main integration is covered by creator/skills regression tests.
// Other core baselines remain protected; native and extension versions match.

const desktopHtml = fs.readFileSync("agent/src/desktop.html", "utf8");
for (const token of [
  'data-page="home"',
  'data-page="tools"',
  'data-page="mcp"',
  'data-page="terminal"',
  'data-page="settings"',
  "/api/desktop/state",
  "/api/desktop/preferences",
  "/api/desktop/restart",
  "/api/desktop/clear-logs",
  "window.ipc.postMessage",
  "Your workspace.",
  'class="hero-name">Choose your <span>AI.</span>'
]) {
  if (!desktopHtml.includes(token)) throw new Error("Desktop WebView contract missing: " + token);
}
for (const forbidden of [
  "BUILD MORE",
  "CODE SMARTER",
  "AI-powered development companion",
  "development control center",
  "swatch-night.jpg",
  "mountain"
]) {
  if (desktopHtml.includes(forbidden)) throw new Error("Removed desktop UI content returned: " + forbidden);
}
for (const removed of ['Model Builder','UI Creator','modelWorkspace','uiWorkspace','PlazCodeCreatorUI','Mountbuilder','__PLAZCODE_CREATOR','__PLAZCODE_HEADLESS']) if (desktopHtml.includes(removed)) throw Error('Removed desktop creator leaked: '+removed);
// Approved localization guards/hooks; behavioral Toolkit/Notifications fixtures remain.
const toolkit=fs.readFileSync('core/toolkit-ui.js','utf8');if(crypto.createHash('sha256').update(toolkit.replace(/\r\n/g,'\n')).digest('hex')!=='77a7dbd18c247f3cad5ca795ef694f8ca4104c25405383db1ded61f412ce3677')throw Error('Toolkit localization baseline changed');
const desktopScript = desktopHtml.match(/<script>([\s\S]*?)<\/script>/)?.[1]?.replace("__PLAZCODE_I18N_CATALOG__", "").replace("__PLAZCODE_I18N__", "").replace("__PLAZCODE_SKILLS_UI__", fs.readFileSync("core/skills-ui.js", "utf8")).replace("__PLAZCODE_WORKSHOP_UI__", fs.readFileSync("core/workshop-ui.js", "utf8")).replace("__PLAZCODE_BYOK_CHAT_UI__", fs.readFileSync("core/byok-chat-ui.js", "utf8")).replace("__PLAZCODE_EXPLORER_UI__", fs.readFileSync("core/explorer-ui.js", "utf8")).replace("__PLAZCODE_TOOLKIT_UI__", fs.readFileSync("core/toolkit-ui.js", "utf8")).replace("__PLAZCODE_TEMPLATE_UI__", fs.readFileSync("core/templates.js", "utf8")).replace("__PLAZCODE_TASK_UI__", fs.readFileSync("core/task-center.js", "utf8")).replace("__PLAZCODE_ACTION_LOG_UI__", fs.readFileSync("core/action-log.js", "utf8")).replace("__PLAZCODE_SAFETY_UI__", fs.readFileSync("core/safety.js", "utf8")).replace("__PLAZCODE_MEDIA_UI__", fs.readFileSync("core/media.js", "utf8")).replace("__PLAZCODE_MEMORY_UI__", fs.readFileSync("core/memory.js", "utf8")).replace("__PLAZCODE_VERSION_UI__", fs.readFileSync("core/version.js", "utf8")).replace("__PLAZCODE_THEME_PRESETS__", fs.readFileSync("core/theme-presets.js", "utf8")).replace("__PLAZCODE_BACKDROP_FX__", fs.readFileSync("core/backdrop-fx.js", "utf8")).replace(/__PLAZCODE_VERSION__/g, "1.19.33");
if (!desktopScript) throw new Error("Desktop WebView script block missing");
new Function(desktopScript);

class FakeClassList {
  constructor(initial = []) {
    this.values = new Set(initial);
  }
  add(name) { this.values.add(name); }
  toggle(name, force) {
    if (force === undefined) {
      if (this.values.has(name)) this.values.delete(name);
      else this.values.add(name);
      return this.values.has(name);
    }
    if (force) this.values.add(name);
    else this.values.delete(name);
    return !!force;
  }
  contains(name) {
    return this.values.has(name);
  }
}

class FakeElement {
  constructor(id = "", attrs = {}, classes = []) {
    this.id = id;
    this.attrs = { ...attrs };
    this.classList = new FakeClassList(classes);
    this.listeners = {};
    this.style = { setProperty(name,value) { this[name]=value; } };
    this.dataset = {};
    this.children = [];
    this.innerHTML = "";
    this.textContent = "";
    this.value = "";
    this.disabled = false;
    this.scrollTop = 0;
    this.scrollHeight = 0;
    this.onclick = null;
  }
  querySelector(selector) { this.queries ||= new Map(); if (!this.queries.has(selector)) this.queries.set(selector, new FakeElement()); return this.queries.get(selector); }
  querySelectorAll() { return []; }
  hasAttribute(name) { return Object.prototype.hasOwnProperty.call(this.attrs,name); }
  toggleAttribute(name,force) { const enabled=force===undefined?!this.hasAttribute(name):force;if(enabled)this.attrs[name]="";else delete this.attrs[name];return enabled; }
  contains() { return false; }
  setAttribute(name, value) { this.attrs[name] = String(value); }
  replaceChildren(...children) { this.children = children; }
  append(...children) { this.children.push(...children); for(const child of children) if(child&&typeof child==='object')child.parentElement=this; }
  prepend(...children) { this.children.unshift(...children); }
  getContext() { return new Proxy({}, { get: () => () => {} }); }
  appendChild(child) { this.children.push(child); return child; }
  getAttribute(name) {
    return Object.prototype.hasOwnProperty.call(this.attrs, name) ? this.attrs[name] : null;
  }
  addEventListener(name, fn) {
    this.listeners[name] = fn;
  }
  closest() {
    return null;
  }
}

async function runDesktopInteractionRegression() {
  const ids = [...desktopHtml.matchAll(/id="([^"]+)"/g)].map((m) => m[1]);
  const elementsById = new Map(ids.map((id) => [id, new FakeElement(id)]));

  const pages = [...desktopHtml.matchAll(/<section class="([^"]*\bpage\b[^"]*)" id="([^"]+)"/g)].map((m) => {
    const classes = m[1].split(/\s+/).filter(Boolean);
    const el = elementsById.get(m[2]) || new FakeElement(m[2]);
    el.classList = new FakeClassList(classes);
    elementsById.set(m[2], el);
    return el;
  });

  const navButtons = [...desktopHtml.matchAll(/<button class="([^"]*\bnavbtn\b[^"]*)" data-page="([^"]+)"/g)].map((m) => {
    return new FakeElement("", { "data-page": m[2] }, m[1].split(/\s+/).filter(Boolean));
  });

  const goButtons = [...desktopHtml.matchAll(/data-go="([^"]+)"/g)].map((m) => {
    return new FakeElement("", { "data-go": m[1] });
  });

  const ipcButtons = [...desktopHtml.matchAll(/data-ipc="([^"]+)"/g)].map((m) => {
    return new FakeElement("", { "data-ipc": m[1] });
  });

  const selectPrefs = [];
  const togglePrefs = [];
  const dynamicFilters = [];
  const dynamicMcp = [];
  const ipcMessages = [];

  const document = {
    readyState: "complete",
    documentElement: new FakeElement("html"),
    createElement() { return new FakeElement(); },
    createDocumentFragment() { return new FakeElement(); },
    getElementById(id) {
      return elementsById.get(id) || null;
    },
    querySelector(selector) {return this.querySelectorAll(selector)[0]||null;},
    querySelectorAll(selector) {
      if (selector === ".page") return pages;
      if (selector === ".navbtn") return navButtons;
      if (selector === "[data-page]") return navButtons;
      if (selector === "[data-go]") return goButtons;
      if (selector === "[data-ipc]") return ipcButtons;
      if (selector === "select[data-pref]") return selectPrefs;
      if (selector === ".toggle[data-pref]") return togglePrefs;
      if (selector === "[data-filter]") return dynamicFilters;
      if (selector === "[data-mcp]") return dynamicMcp;
      return [];
    },
    addEventListener() {}
  };

  const window = {
    localStorage: { values:new Map(),getItem(key){return this.values.get(key)||null;},setItem(key,value){this.values.set(key,value);} },
    ipc: {
      postMessage(message) {
        ipcMessages.push(String(message));
      }
    },
    addEventListener() {},
    setTimeout,
    clearTimeout,
    setInterval() {
      return 1;
    }
  };

  const fakeState = {
    bridge_connected: true,
    studio_running: true,
    mcp_alive: true,
    roblox_connected: true,
    workspace_ready: true,
    workspace_root: "C:\\PlazCodeWorkspace",
    tools: [],
    servers: [],
    logs: [],
    fatal: null,
    preferences: {},
    browser_agent: { canCoWork: true, canQueue: true, canStop: true, cowork: { enabled: true, pending: [{ id: 1, preview: "Follow-up task", status: "queued" }] } }
  };

  const fakeUpdate = { installed:"1.19.33",latest:"1.19.33",checked_at:Date.now(),check_error:null,background:false,available:true,busy:false,message:"Update available.",release_notes:[{version:"1.19.33",title:"Release notes",summary:"Exact <text> stays literal",added:["New notes"],improved:["Better layout"],fixed:[]}] };
  function fetch(url, options) {
    if (String(url).includes("/api/desktop/update") && options && options.method === "POST") { fakeUpdate.busy=true; fakeUpdate.message="Downloading update…"; }
    const body = String(url).includes("/api/mcp/catalog")
      ? { servers: [] }
      : String(url).includes("/api/desktop/update") ? fakeUpdate : String(url).includes("/api/memory") ? { automatic: true, entries: [] } : fakeState;
    return Promise.resolve({
      ok: true,
      status: 200,
      json() {
        return Promise.resolve(body);
      }
    });
  }

  const vm = require("vm");
  vm.runInNewContext(desktopScript, {
    document,
    window,
    crypto: require("node:crypto").webcrypto,
    fetch,
    Headers,
    AbortController,
    console,
    Promise,
    Object,
    Array,
    String,
    JSON,
    Error,
    RegExp,
    setTimeout,
    clearTimeout,
    requestAnimationFrame: () => 1,
    cancelAnimationFrame: () => {},
    setInterval: () => 1,
    clearInterval: () => {}
  }, { timeout: 2000 });

  if (!window.PlazCodeDesktop || typeof window.PlazCodeDesktop.go !== "function") {
    throw new Error("Desktop UI bootstrap did not expose PlazCodeDesktop.go");
  }
  if (!ipcMessages.includes("ui-ready")) {
    throw new Error("Desktop UI did not emit ui-ready");
  }

  for (const pageName of ["home", "tools", "mcp", "terminal", "settings", "updates"]) {
    window.PlazCodeDesktop.go(pageName);
    const page = elementsById.get("page-" + pageName);
    if (!page || !page.classList.contains("active")) {
      throw new Error("Desktop navigation failed for page: " + pageName);
    }
    for (const other of pages) {
      if (other !== page && other.classList.contains("active")) {
        throw new Error("Multiple desktop pages active after navigating to: " + pageName);
      }
    }
    const nav = navButtons.find((button) => button.getAttribute("data-page") === pageName);
    if (!nav || !nav.classList.contains("active")) {
      throw new Error("Desktop nav active state failed for page: " + pageName);
    }
  }

  await new Promise(resolve => setTimeout(resolve, 0));
  await window.PlazCodeDesktop.refresh();
  if (elementsById.get("coworkPrompt").placeholder !== "Follow up") throw new Error("Active Co-work placeholder missing");
  if (elementsById.get("homeCowork").getAttribute("aria-pressed") !== "true") throw new Error("Co-work toggle did not sync from browser");
  if (elementsById.get("coworkDialog").hidden) throw new Error("Co-work mode must show the inline chat");
  if (elementsById.get("coworkList").children.length !== 1) throw new Error("Queue preview missing");
  if (elementsById.get("sideStudioStatus").textContent !== "Studio connected") throw new Error("Connected Studio indicator missing");
  if (elementsById.get("studioVal").textContent !== "Connected") throw new Error("Connected Studio card missing");
  // 1.24.17: Studio open with a running helper but an OFFLINE editor link is not "Connected".
  fakeState.roblox_connected = false; await window.PlazCodeDesktop.refresh();
  if (elementsById.get("sideStudioStatus").textContent !== "Studio open · not linked") throw new Error("Studio + helper without the editor link must not say connected");
  if (elementsById.get("studioVal").textContent !== "Open") throw new Error("Unlinked Studio card must say Open");
  fakeState.mcp_alive = false; await window.PlazCodeDesktop.refresh();
  if (elementsById.get("sideStudioStatus").textContent !== "Studio open · not linked") throw new Error("Unlinked Studio indicator missing");
  fakeState.studio_running = false; await window.PlazCodeDesktop.refresh();
  if (elementsById.get("sideStudioStatus").textContent !== "Studio closed") throw new Error("Closed Studio indicator missing");
  if (elementsById.get("studioVal").textContent !== "Offline") throw new Error("Closed Studio card must say Offline");
  fakeState.browser_agent.canStop = false;
  fakeState.browser_agent.cowork.enabled = false;
  fakeState.browser_agent.canQueue = false;
  await window.PlazCodeDesktop.refresh();
  if (!elementsById.get("coworkDialog").hidden) throw new Error("Co-work off must hide its inline chat");
  if (!elementsById.get("queueCowork").disabled) throw new Error("Co-work off must block queue submission");
  if (elementsById.get("coworkPrompt").placeholder !== "Message") throw new Error("Idle placeholder missing");
  fakeState.browser_agent.activity=[{id:'manual-fold-test',label:'Working',done:false}];await window.PlazCodeDesktop.refresh();
  elementsById.get("homeActivity").open=true;
  fakeState.browser_agent.activity[0].done=true;fakeState.browser_agent.activity[0].label='Worked';await window.PlazCodeDesktop.refresh();
  if(!elementsById.get("homeActivity").open)throw new Error("Completion must retain the expanded desktop work panel");
  elementsById.get("homeActivity").open=false;await window.PlazCodeDesktop.refresh();
  if(elementsById.get("homeActivity").open)throw new Error("Polling must retain a manually folded work panel");

  window.PlazCodeDesktop.go("updates"); await new Promise(resolve => setTimeout(resolve, 0));
  if (elementsById.get("installUpdate").disabled) throw new Error("Available update must be installable");
  if (!elementsById.get("sidebarVersion").textContent.includes("(Up to date)")) throw new Error("Current version indicator missing");
  fakeUpdate.latest="1.19.34";window.PlazCodeDesktop.go("updates");await new Promise(resolve=>setTimeout(resolve,0));
  if (!elementsById.get("sidebarVersion").textContent.includes("- Outdated") || elementsById.get("updateInstalled").style.color!=="#ff696c") throw new Error("Outdated version indicator missing");
  fakeUpdate.check_error="Offline";window.PlazCodeDesktop.go("updates");await new Promise(resolve=>setTimeout(resolve,0));
  if (!elementsById.get("titleVersion").textContent.includes("- Outdated")) throw new Error("A known outdated version must stay red when the next check fails");
  fakeUpdate.check_error=null;fakeUpdate.latest="1.19.33";fakeUpdate.busy=true;fakeUpdate.background=true;
  window.PlazCodeDesktop.go("updates");await new Promise(resolve=>setTimeout(resolve,0));
  if (!elementsById.get("updateOverlay").hidden) throw new Error("Automatic check must not open update overlay");
  if(elementsById.get("checkUpdates").disabled || elementsById.get("installUpdate").disabled)throw new Error("Automatic checks must keep manual update controls available");
  fakeUpdate.busy=false;fakeUpdate.background=false;window.PlazCodeDesktop.go("updates");await new Promise(resolve=>setTimeout(resolve,0));
  const notes=elementsById.get("updateReleaseNotes").children;
  if (notes.length !== 1 || notes[0].children[0].textContent !== "PlazCode v1.19.33: Release notes" || notes[0].children[1].textContent !== "Exact <text> stays literal") throw new Error("Release note rendering failed");
  const firstNote=notes[0];window.PlazCodeDesktop.go("updates");await new Promise(resolve=>setTimeout(resolve,0));
  if(elementsById.get("updateReleaseNotes").children[0] !== firstNote)throw new Error("Polling reset release expansion");
  elementsById.get("installUpdate").onclick(); await new Promise(resolve => setTimeout(resolve, 0));
  if (elementsById.get("updateOverlay").hidden || !elementsById.get("installUpdate").disabled) throw new Error("Update progress/double-click guard missing");
  fakeUpdate.busy=false; fakeUpdate.error="Download failed";
  window.PlazCodeDesktop.go("updates"); await new Promise(resolve => setTimeout(resolve, 0));
  if (elementsById.get("updateError").textContent !== "Download failed" || elementsById.get("closeUpdateError").hidden) throw new Error("Update error feedback missing");
  elementsById.get("closeUpdateError").onclick();
  if (!elementsById.get("updateOverlay").hidden) throw new Error("Update error overlay did not close");
  for (const target of ["chatgpt","deepseek","claude","github"]) {
    const button=ipcButtons.find(button=>button.getAttribute("data-ipc") === "open:"+target);
    if (!button || typeof button.onclick !== "function") throw new Error("Browser shortcut missing: "+target);
    button.onclick();if (!ipcMessages.includes("open:"+target)) throw new Error("Browser shortcut IPC failed: "+target);
  }
  elementsById.get("desktopTheme").value="cyan";elementsById.get("desktopTheme").onchange();
  if(document.documentElement.dataset.desktopTheme !== "cyan" || document.documentElement.style["--orange"] !== "#27c1e7")throw new Error("Theme palette did not apply");
  elementsById.get("desktopGlow").value="off";elementsById.get("desktopGlow").onchange();
  elementsById.get("desktopGradients").value="off";elementsById.get("desktopGradients").onchange();
  if(JSON.parse(window.localStorage.getItem("plazcodeDesktopAppearance")).gradients !== "off" || document.documentElement.style["--theme-glow"] !== "0")throw new Error("Appearance selection did not persist");
  elementsById.get("resetAppearance").onclick();if(document.documentElement.dataset.desktopTheme !== "default")throw new Error("Default theme restore failed");
  const minimize = ipcButtons.find((button) => button.getAttribute("data-ipc") === "minimize");
  if (!minimize || typeof minimize.onclick !== "function") {
    throw new Error("Desktop minimize IPC button was not bound");
  }
  minimize.onclick();
  if (!ipcMessages.includes("minimize")) {
    throw new Error("Desktop minimize IPC message was not emitted");
  }
}

runDesktopInteractionRegression().catch(error => { console.error(error); process.exitCode = 1; });

if (!cargoToml.includes('wry = { version = "0.57.0"') || !cargoToml.includes('tao = { version = "0.37.0"')) {
  throw new Error("WebView2/Tao desktop renderer dependencies missing");
}
if (cargoToml.includes("eframe =")) throw new Error("Legacy egui renderer dependency returned");

for (const token of [
  ".shell{min-width:0;min-height:0;",
  ".content{flex:1 1 auto;min-height:0;",
  "overflow-y:auto",
  "scrollbar-gutter:stable",
  'id="content"',
  "Content.scrollTop = 0"
]) {
  if (!desktopHtml.includes(token)) {
    throw new Error("Desktop scroll contract missing: " + token);
  }
}

const guiRs = fs.readFileSync("agent/src/gui.rs", "utf8");
for (const token of ['.with_initialization_script(initialization)', '.with_url(&desktop_url)', '.with_navigation_handler']) {
  if (!guiRs.includes(token)) throw new Error("Same-origin desktop startup contract missing: " + token);
}
const mainRs = fs.readFileSync("agent/src/main.rs", "utf8");
if (!mainRs.includes("ready_rx).await") || !mainRs.includes("let _ = ready.send(());")) throw new Error("Desktop must wait for bridge bind before opening");
if (!mainRs.includes('.route("/desktop-ui", get(desktop_shell_handler))')) throw new Error("Credential-free desktop shell missing");
for (const entry of manifest.content_scripts || []) {
  for (const path of entry.js || []) {
    if (!fs.existsSync(path)) throw new Error("Manifest references missing JS: " + path);
  }
  for (const path of entry.css || []) {
    if (!fs.existsSync(path)) throw new Error("Manifest references missing CSS: " + path);
  }
}

// 2026-11-20: the settings sharing moved to core/pref-sync.js (split as you go); the contract covers both files.
const background = fs.readFileSync("background.js", "utf8") + fs.readFileSync("core/pref-sync.js", "utf8");
for (const token of [
  "DESKTOP_PREF_KEYS",
  "/api/preferences",
  "_plazcodePersisted",
  "initialDesktopPreferencesSync",
  "pullDesktopPreferences",
  "pushDesktopPreferences",
  "desktop_tools_snapshot",
  "/api/tools/browser",
  "chrome.runtime.onMessage.addListener",
  "sendResponse"
]) {
  if (!background.includes(token)) throw new Error("Desktop relay contract missing: " + token);
}

const main = fs.readFileSync("core/main.js", "utf8");
for (const token of [
  "desktopBrowserTools",
  "syncDesktopToolSnapshot",
  "SWEEP_ACTIVE_MS",
  "SWEEP_IDLE_MS",
  "releaseMediaUrl",
  "clearMediaFiles",
  "nextDelay = document.hidden ? 1000",
  "e.t - lastDiagDomAt >= 2000"
]) {
  if (!main.includes(token)) throw new Error("Long-chat/tool catalog regression guard missing: " + token);
}

if (main.includes("barRaf = requestAnimationFrame(placeBar);")) {
  throw new Error("High-frequency perpetual placeBar requestAnimationFrame loop returned");
}
if (main.includes("rsInterval(scheduleSweep, 1500)")) {
  throw new Error("Old high-frequency fallback sweep returned");
}

const providerNames = requiredProviders.map((p) => p.split("/").pop());
console.log("desktop regression: protected", Object.keys(baseline).length, "core/provider files");
console.log("desktop regression: supported provider adapters present:", providerNames.join(", "));
console.log("desktop regression: notion remains experimental; authorized result-paste/deadline changes are hash-protected");
console.log("desktop regression: PASS");
