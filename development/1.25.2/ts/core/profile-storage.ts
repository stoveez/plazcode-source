// SPDX-License-Identifier: LicenseRef-PlazCode-Proprietary
// Built from development/1.25.2/ts/core/profile-storage.ts (TypeScript): edit that file, then run node development/1.25.2/ts/build.cjs.
const PlazCodeProfileStorage = (() => {
  type DesktopProfile = { id: string; owns_legacy_data?: boolean };
  type PrefSync = { reset(): void; silently(work: () => Promise<void>): Promise<void> };

  async function select(
    storage: ChromeStorageArea, pairingKeyName: string, next: DesktopProfile, prefSync: PrefSync | null
  ): Promise<boolean> {
    const saved = await storage.get(null);
    const previous = saved['plazcode-profile-id'];
    if (previous === next.id) return false;
    const keys = Object.keys(saved).filter(key => !key.startsWith('plazcode-profile-') && key !== pairingKeyName);
    const outgoing = Object.fromEntries(keys.map(key => [key, saved[key]]));
    if (previous) await storage.set({['plazcode-profile-data:' + previous]: outgoing});
    const incoming = saved['plazcode-profile-data:' + next.id] || (next.owns_legacy_data && !previous ? outgoing : {});
    const swap = async () => {
      await storage.remove(keys);
      await storage.set({...incoming, 'plazcode-profile-id': next.id});
    };
    if (prefSync) {
      prefSync.reset();
      await prefSync.silently(swap);
    } else {
      await swap();
    }
    return true;
  }

  return { select };
})();
