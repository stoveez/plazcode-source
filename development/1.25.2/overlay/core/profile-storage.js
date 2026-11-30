// SPDX-License-Identifier: LicenseRef-PlazCode-Proprietary
// Built from development/1.25.2/ts/core/profile-storage.ts (TypeScript): edit that file, then run node development/1.25.2/ts/build.cjs.
const PlazCodeProfileStorage = (() => {




  const ID = 'plazcode-profile-id';
  const DATA = 'plazcode-profile-data:';
  const LEGACY = 'plazcode-profile-legacy';
  const PENDING = 'plazcode-profile-switch';

  function activeKeys(saved, pairingKeyName) {
    return Object.keys(saved).filter(key => !key.startsWith('plazcode-profile-') && key !== pairingKeyName);
  }

  async function activate(
    storage, keys, incoming,
    pending, prefSync
  ) {
    const swap = async () => {
      await storage.remove(keys);
      // Complete the switch in the same write as the new ID and its active data.
      // An interrupted write leaves the journal and the snapshots ready to retry.
      await storage.set({
        ...incoming,
        [ID]: pending.id,
        [PENDING]: null,
        ...(pending.importLegacy ? { [LEGACY]: null } : {}),
      });
    };
    if (prefSync) {
      prefSync.reset();
      await prefSync.silently(swap);
    } else {
      await swap();
    }
  }

  async function select(
    storage, pairingKeyName, next, prefSync
  ) {
    let saved = await storage.get(null);
    const interrupted = saved[PENDING];
    if (interrupted) {
      // The top-level keys may already be gone. Finish from the staged
      // snapshots before taking any new snapshot of the active workspace.
      const incoming = saved[interrupted.importLegacy ? LEGACY : DATA + interrupted.id] || {};
      await activate(storage, activeKeys(saved, pairingKeyName), incoming, interrupted, prefSync);
      if (interrupted.id === next.id) return true;
      saved = await storage.get(null);
    }

    const previous = saved[ID];
    if (previous === next.id) return false;
    const keys = activeKeys(saved, pairingKeyName);
    const outgoing = Object.fromEntries(keys.map(key => [key, saved[key]]));
    const backup = {};
    if (previous) backup[DATA + previous] = outgoing;
    if (!previous && keys.length) backup[LEGACY] = outgoing;

    const legacy = backup[LEGACY] || saved[LEGACY];
    const target = saved[DATA + next.id];
    const importLegacy = Boolean(next.owns_legacy_data && !target && legacy);
    const pending = { id: next.id, importLegacy };
    await storage.set({ ...backup, [PENDING]: pending });
    await activate(storage, keys, (importLegacy ? legacy : target) || {}, pending, prefSync);
    return true;
  }

  return { select };
})();
