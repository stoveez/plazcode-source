// Run the actual profile selection code with persistent extension storage.
const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');

const background = fs.readFileSync('background.js', 'utf8');
const profileStorage = fs.readFileSync('core/profile-storage.js', 'utf8');
const guard = background.slice(background.indexOf('let accountEpoch ='), background.indexOf('function pairingProtocols()'));
const pairing = 'a'.repeat(64);

function fixture(initial, status, { failActivation = false } = {}) {
  const data = structuredClone(initial);
  let reloads = 0;
  const ctx = vm.createContext({
    pairingKey: pairing,
    PAIRING_KEY: 'plazcode-pairing-key',
    desktopPrefSync: {
      resets: 0,
      reset() { this.resets++; },
      async silently(work) { return work(); },
    },
    AbortSignal,
    fetch: async () => ({ ok: true, json: async () => structuredClone(status) }),
    chrome: {
      runtime: { reload() { reloads++; } },
      storage: { local: {
        async get() { return structuredClone(data); },
        async set(values) {
          if (failActivation && Object.hasOwn(values, 'plazcode-profile-id')) {
            failActivation = false;
            throw new Error('Simulated storage write failure');
          }
          Object.assign(data, structuredClone(values));
        },
        async remove(keys) { for (const key of keys) delete data[key]; },
      } },
    },
  });
  vm.runInContext(profileStorage + '\n' + guard +
    '\nglobalThis.check=ensureAccountContext;globalThis.epoch=()=>accountEpoch;', ctx);
  return { ctx, data, get reloads() { return reloads; } };
}

const statusFor = (id, ownsLegacy = false) => ({
  accounts_enabled: true,
  profile_required: false,
  profile: { id, epoch: id + '-epoch', owns_legacy_data: ownsLegacy },
});

const from = 'old';
const to = 'new';
const initial = {
  'plazcode-pairing-key': pairing,
  'plazcode-profile-id': from,
  'plazcode-profile-data:new': { rsApprovalMode: 'ask' },
  rsPersonalMemory: { private: 'old profile' },
  rsApprovalMode: 'bypass',
};

async function expectSwitch(current) {
  await assert.rejects(current.ctx.check(), /Refresh this AI tab/);
  assert.equal(current.reloads, 1);
}

(async () => {
  const normal = fixture(initial, statusFor(to));
  await expectSwitch(normal);
  assert.equal(normal.data['plazcode-pairing-key'], pairing);
  assert.equal(normal.data.rsApprovalMode, 'ask');
  assert(!('rsPersonalMemory' in normal.data));
  assert.deepEqual(normal.data['plazcode-profile-data:old'].rsPersonalMemory, initial.rsPersonalMemory);
  assert.equal(normal.ctx.desktopPrefSync.resets, 1, 'in-memory preference writes for the old profile are cleared');

  const ready = fixture(normal.data, statusFor(to));
  await ready.ctx.check();
  assert.equal(ready.ctx.epoch(), 'new-epoch');
  assert.equal(ready.reloads, 0);

  const locked = fixture(initial, { accounts_enabled: true, profile_required: true, profile: null });
  await assert.rejects(locked.ctx.check(), /choose a profile/);
  assert.equal(locked.reloads, 0);
  assert.deepEqual(locked.data, initial);

  const headless = fixture(initial, { accounts_enabled: false, profile_required: false, profile: null });
  await headless.ctx.check();
  assert.equal(headless.reloads, 0);
  assert.deepEqual(headless.data, initial);

  const interrupted = fixture(initial, statusFor(to), { failActivation: true });
  await assert.rejects(interrupted.ctx.check(), /Simulated storage write failure/);
  const retry = fixture(interrupted.data, statusFor(to));
  await expectSwitch(retry);
  assert.equal(retry.data.rsApprovalMode, 'ask');
  const returned = fixture(retry.data, statusFor(from));
  await expectSwitch(returned);
  assert.deepEqual(returned.data.rsPersonalMemory, initial.rsPersonalMemory, 'a retry keeps the outgoing backup');

  const interruptedAgain = fixture({
    ...initial,
    'plazcode-profile-data:third': { rsApprovalMode: 'auto' },
  }, statusFor(to), { failActivation: true });
  await assert.rejects(interruptedAgain.ctx.check(), /Simulated storage write failure/);
  const third = fixture(interruptedAgain.data, statusFor('third'));
  await expectSwitch(third);
  assert.deepEqual(third.data['plazcode-profile-data:new'], { rsApprovalMode: 'ask' });
  assert.deepEqual(third.data['plazcode-profile-data:old'].rsPersonalMemory, initial.rsPersonalMemory);
  assert.equal(third.data.rsApprovalMode, 'auto');

  const unpartitioned = {
    rsAppearance: { theme: 'rose' },
    rsPersonalMemory: { private: 'legacy' },
    'plazcode-pairing-key': pairing,
  };
  const guest = fixture(unpartitioned, statusFor('guest'));
  await expectSwitch(guest);
  assert(!('rsPersonalMemory' in guest.data), 'Guest cannot receive unpartitioned settings');
  const original = fixture(guest.data, statusFor('original', true));
  await expectSwitch(original);
  assert.deepEqual(original.data.rsPersonalMemory, unpartitioned.rsPersonalMemory);
  assert.equal(original.data.rsAppearance.theme, 'rose');
  const backToGuest = fixture(original.data, statusFor('guest'));
  await expectSwitch(backToGuest);
  assert(!('rsPersonalMemory' in backToGuest.data));

  const interruptedImport = fixture(unpartitioned, statusFor('original', true), { failActivation: true });
  await assert.rejects(interruptedImport.ctx.check(), /Simulated storage write failure/);
  const importedAfterRetry = fixture(interruptedImport.data, statusFor('original', true));
  await expectSwitch(importedAfterRetry);
  assert.deepEqual(importedAfterRetry.data.rsPersonalMemory, unpartitioned.rsPersonalMemory);

  console.log('PASS extension profiles: settings stay isolated, interrupted switches recover, and Guest keeps legacy data available for its original profile.');
})().catch(error => { console.error(error); process.exitCode = 1; });
