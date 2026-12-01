// Exercise the real Linux app with a saved registry from the account-based release.
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { createCipheriv, randomBytes } = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { chromium } = require('playwright');

const first = '12345678-1234-4234-8234-123456789abc';
const second = '87654321-4321-4321-8321-123456789abc';
const guest = '00000000-0000-0000-0000-000000000001';
const picture = 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';
const origin = 'http://127.0.0.1:3000';

function sealRegistry(registry, key) {
  const nonce = randomBytes(12);
  const cipher = createCipheriv('aes-256-gcm', key, nonce);
  cipher.setAAD(Buffer.from('PlazCode remembered profiles v1'));
  const ciphertext = Buffer.concat([cipher.update(JSON.stringify(registry)), cipher.final(), cipher.getAuthTag()]);
  return JSON.stringify({version: 1, nonce: nonce.toString('hex'), ciphertext: ciphertext.toString('base64')});
}

(async () => {
  if (process.platform !== 'linux') return;
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'plazcode-local-upgrade-'));
  const config = path.join(tmp, 'config');
  const root = path.join(config, 'PlazCode');
  const home = path.join(tmp, 'home');
  const bin = path.join(tmp, 'bin');
  const launch = path.join(tmp, 'launch');
  const install = path.join(tmp, 'install');
  const binary = path.join(install, 'PlazCode');
  const registry = path.join(root, 'accounts.v1.json');
  const oldKeyPath = path.join(root, 'accounts-local-key');
  const saved = id => path.join(root, 'profiles', id);
  const oldKey = randomBytes(32);
  const expiredToken = 'a'.repeat(64);
  const envelope = sealRegistry({
    first_profile: first,
    profiles: {
      [first]: {id: first, username: 'Builder', token: expiredToken, expires_at: 1, ui_migrated: true},
      [second]: {id: second, username: 'Artist', token: null, expires_at: 0, ui_migrated: false},
    },
  }, oldKey);
  let agent, browser, bridgeKey, lastLog;

  async function stop() {
    if (!agent) return;
    if (agent.exitCode === null && agent.signalCode === null) {
      await new Promise(resolve => { agent.once('exit', resolve); agent.kill(); });
    }
    agent = null;
  }

  async function call(route, body, epoch, authenticated = true) {
    const headers = { 'Content-Type': 'application/json' };
    if (authenticated) headers.Authorization = 'Bearer ' + bridgeKey;
    if (epoch) headers['X-PlazCode-Profile'] = epoch;
    return fetch(origin + route, {
      method: body === undefined ? 'GET' : 'POST', headers,
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  }

  async function start() {
    fs.rmSync(launch, {force: true});
    lastLog = path.join(tmp, 'native.log');
    const log = fs.openSync(lastLog, 'w');
    agent = spawn(binary, [], {
      cwd: install,
      env: {...process.env, HOME: home, LOCALAPPDATA: config, XDG_CONFIG_HOME: config,
        PATH: bin + path.delimiter + process.env.PATH, PLAZCODE_TEST_LAUNCH: launch,
        PLAZCODE_WORKSPACE_ROOT: path.join(tmp, 'workspace')},
      stdio: ['ignore', log, log],
    });
    fs.closeSync(log);
    for (let attempt = 0; attempt < 150; attempt++) {
      if (fs.existsSync(launch) && fs.statSync(launch).size) {
        bridgeKey = fs.readFileSync(path.join(root, 'bridge-key'), 'utf8').trim();
        const portal = await call('/api/desktop/profiles');
        if (portal.ok) return { url: fs.readFileSync(launch, 'utf8').trim(), portal: await portal.json() };
      }
      if (agent.exitCode !== null) break;
      await delay(100);
    }
    throw Error('PlazCode did not open the desktop');
  }

  try {
    for (const dir of [root, home, bin, install]) fs.mkdirSync(dir, {recursive: true});
    fs.copyFileSync(process.env.PLAZCODE_TEST_BINARY || 'agent/target/debug/PlazCode', binary);
    fs.chmodSync(binary, 0o755);
    fs.cpSync('PlazCode-Extension', path.join(install, 'PlazCode-Extension'), {recursive: true});
    fs.writeFileSync(path.join(bin, 'google-chrome'),
      '#!/bin/sh\ncase "$1" in --app=*) printf "%s" "${1#--app=}" > "$PLAZCODE_TEST_LAUNCH";; esac\n',
      {mode: 0o700});
    fs.writeFileSync(registry, envelope);
    fs.writeFileSync(oldKeyPath, oldKey);
    fs.writeFileSync(path.join(root, 'first-profile'), first);
    const firstSkill = {id: 'legacy-skill', title: 'Existing skill', description: 'A saved profile skill',
      domain: 'all', steps: ['Inspect'], verification: ['Verify'], confirmed: true};
    for (const [id, theme] of [[first, 'rose'], [second, 'emerald'], [guest, 'ocean']]) {
      const folder = saved(id);
      fs.mkdirSync(folder, {recursive: true});
      fs.writeFileSync(path.join(folder, '.profile-ready'), '1');
      fs.writeFileSync(path.join(folder, 'plazcode-settings.json'), JSON.stringify({
        rsAutoUpdate: false, rsAppearance: {theme, glow: 'subtle', gradients: 'on'},
      }));
      fs.writeFileSync(path.join(folder, 'memory.json'), JSON.stringify({
        automatic: true, entries: [{id: 1, text: id === first ? 'Builder memory' : 'Other memory', source: 'manual'}],
        next_id: 2,
      }));
    }
    fs.writeFileSync(path.join(saved(first), 'profile-picture.json'), JSON.stringify(picture));
    fs.writeFileSync(path.join(saved(first), 'skills.json'), JSON.stringify({skills: {[firstSkill.id]: firstSkill}}));

    const { url, portal } = await start();
    assert.equal(portal.active.id, first);
    assert.equal(portal.active.username, 'Builder');
    assert.equal(portal.active.migrate_ui, false, 'do not bring back previously deleted appearance data');
    assert.deepEqual(new Set(portal.profiles.map(profile => profile.id)), new Set([first, second, guest]));
    assert(!JSON.stringify(portal).includes(expiredToken));
    assert.equal(fs.readFileSync(registry, 'utf8'), envelope);
    assert(!fs.readFileSync(path.join(root, 'local-profiles.v1.json'), 'utf8').includes(expiredToken));
    assert.equal((await call('/api/desktop/profiles', undefined, undefined, false)).status, 401);
    assert.equal((await call('/api/desktop/profiles', {action: 'switch', id: second})).status, 400);
    assert.equal((await call('/api/desktop/profiles', {action: 'login'}, portal.active.epoch)).status, 422);
    const pictureResponse = await call('/api/desktop/profile-picture?id=' + first);
    assert.equal((await pictureResponse.json()).picture, picture);
    assert.equal(pictureResponse.headers.get('cache-control'), 'no-store');

    const savedSkills = await (await call('/api/skills', {action: 'list'}, portal.active.epoch)).json();
    assert(savedSkills.skills.some(skill => skill.id === firstSkill.id));
    const memory = await (await call('/api/memory', undefined, portal.active.epoch)).json();
    assert.equal(memory.entries[0].text, 'Builder memory');

    browser = await chromium.launch({headless: true, args: ['--no-sandbox'],
      ...(process.env.PLAZCODE_CHROMIUM ? {executablePath: process.env.PLAZCODE_CHROMIUM} : {})});
    const page = await browser.newPage({viewport: {width: 1280, height: 800}, reducedMotion: 'reduce'});
    const pageErrors = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await page.goto(url);
    await page.waitForFunction(() => window.PlazCodeDesktop && !document.querySelector('#nxSplash'));
    assert.equal(await page.locator('#profileSignIn, #page-account input[type=password]').count(), 0);
    assert.equal(await page.locator('#updateOverlay').isVisible(), false, 'background checks leave the local workspace usable');
    await page.locator('[data-page=account]:visible').first().click();
    await page.locator('#localProfileControls').waitFor({state: 'visible'});
    assert.equal(await page.locator('#localProfileSelect').inputValue(), first);
    assert.equal(await page.locator('#page-account h2').textContent(), 'Builder');
    assert.equal(await page.locator('#profileAccountAvatar img').getAttribute('src'), picture);
    if (process.env.PLAZCODE_PROFILE_SCREENSHOT) {
      await page.screenshot({path: process.env.PLAZCODE_PROFILE_SCREENSHOT});
    }

    await page.locator('#profileSwitchForm .pc-effort-trigger').click();
    await page.getByRole('option', {name: 'Artist', exact: true}).click();
    await page.locator('#localProfileSwitch').click();
    await page.waitForFunction(id => window.PlazCodeDesktop &&
      sessionStorage.getItem('plazcode-profile-context') === id &&
      document.querySelector('#page-account h2')?.textContent === 'Artist', second);
    const switched = (await (await call('/api/desktop/profiles')).json()).active;
    assert.equal(switched.id, second);
    assert.notEqual(switched.epoch, portal.active.epoch);
    assert.equal((await call('/api/preferences', undefined, portal.active.epoch)).status, 409);
    const prefs = await (await call('/api/preferences', undefined, switched.epoch)).json();
    assert.equal(prefs.rsAppearance.theme, 'emerald');
    const skills = await (await call('/api/skills', {action: 'list'}, switched.epoch)).json();
    assert(!skills.skills.some(skill => skill.id === firstSkill.id));
    const secondMemory = await (await call('/api/memory', undefined, switched.epoch)).json();
    assert.equal(secondMemory.entries[0].text, 'Other memory');
    assert(fs.existsSync(path.join(saved(first), 'skills.json')));
    assert(fs.existsSync(path.join(saved(guest), 'memory.json')));

    await page.locator('[data-page=account]:visible').first().click();
    await page.locator('#localProfileName').fill('Offline workspace');
    await page.locator('#profileCreateForm button').click();
    await page.waitForFunction(() => document.querySelector('#page-account h2')?.textContent === 'Offline workspace');
    assert.deepEqual(pageErrors, []);

    await browser.close();
    browser = null;
    await stop();
    // An imported installation no longer depends on its old account registry.
    fs.renameSync(registry, registry + '.prior');
    fs.renameSync(oldKeyPath, oldKeyPath + '.prior');
    const reopened = await start();
    assert.equal(reopened.portal.active.username, 'Offline workspace');
    assert(reopened.portal.profiles.some(profile => profile.username === 'Builder' && profile.id === first));
    assert.equal(reopened.portal.profiles.length, 4);
    console.log('PASS local upgrade opens expired and remembered profiles without sign-in, keeps stored data isolated, and persists the last workspace.');
  } catch (error) {
    if (lastLog && fs.existsSync(lastLog)) console.error(fs.readFileSync(lastLog, 'utf8').slice(-6000));
    throw error;
  } finally {
    if (browser) await browser.close();
    await stop();
    fs.rmSync(tmp, {recursive: true, force: true});
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
