---
title: New version checklist
updated: 2026-10-28
---
# When the version number changes (1.24.26, 1.24.27, ...)

Many notes, rules and scripts name the current version, published **1.24.26**, working development **1.24.27**. When the owner moves to a new number, update all of them in one commit, so no AI follows a stale path. Do not touch old `development/<old version>` folders; they stay as history.

## Steps
1. Copy the latest finished development tree (`development/<old>`) to `development/<new>` and its test tree (`tests/<old>`) to `tests/<new>`; rename the workflows `publish-<new>.yml` and `validate-<new>.yml`; change the version inside the scripts (details: [releasing](releasing.md)). Keep all test files out of `development/<new>/` (under `tests/<new>/`) and file any version design/plan/info notes under `docs/version-notes/<new>/` instead of inside `development/<new>/`.
2. Find every mention in notes and rules: `git grep -n "1\.24\.25" -- . ':!development' ':!build-src*'`. Change the live ones (current version, release branch name, test-zip names, build folder `build-src-<new>`). Leave historical lines (milestones, decisions) as they were.
3. Files that always carry it: `CLAUDE.md`, `AGENTS.md`, `docs/HANDOFF.md`, `docs/MAINTAINER-GUIDE.md`, `docs/TASK-BOARD.md`, and these vault notes: Home, app-and-guides, build-and-tests, open-work, owner-rules, project-overview, releasing, test-builds, vault-memory.
4. Rewrite [`../NOW.md`](../NOW.md) and say plainly what moved to the new version and what is still open.
5. Re-pin the protected files' hashes in the new overlay's `test-desktop-regression.js` ([build-and-tests](build-and-tests.md)).
6. Copy the changed notes into the owner's PC vault folder and refresh `.pc-sync.json`.
7. The feature guide is version independent, but `guides/build_guides.py` takes the newest overlay's `core/feature-guide.js`: copy it into the new overlay unchanged (the test `test-feature-guide.js` goes with it).
8. Never change the updater addresses (`latest.json`, release download URLs) while doing this.
9. Also: the copied `ultralab/ultracode.template.js` names its folder, so run `development/<new>/ultralab/build_ultralab.py` once after the copy (test-ultralab-generated fails otherwise); in the overlay change only the real version spots (manifest version and title, SOURCE.txt line 1, agent/Cargo.toml and the plazcode-agent entry in Cargo.lock, the version checks in test-desktop-regression.js and test-clickup-provider.js, and the two version patterns in test-update-handoff.py — missed in the 1.24.28 bump, which failed the Windows/Mac update-handoff step); reset VALIDATED_SHA/VALIDATION_RUN in the new publish workflow; add `build-src-*/` stays ignored. Done this way for 1.24.24 on 2026-10-25.

**Line endings (missed in the 1.25.1 bump, Windows `test-licenses.py` failed):** copy the three `development/<old>/...` lines in `.gitattributes` (starter-skills `-text`, dependency-notices `-text`, `overlay/LICENSE text eol=lf`) for `development/<new>/`.

Publication pins: reset to the single-quoted placeholders `VALIDATED_SHA: 'SET_VALIDATED_SHA_AFTER_SUCCESS'` and `VALIDATION_RUN: 'SET_VALIDATION_RUN_AFTER_SUCCESS'`; replace both with the exact successful source/run before publishing. Run the new version's test-promote-permissions.py before starting publication.

**1.24.30 owner rule (2026-11-01): no source ZIP distribution.** Packaging/promotion create no source archive and CI excludes source ZIP uploads. Hash-only `source-proof.json` reports bind prepared source to Windows/Mac validation; promotion reconstructs from the exact checkout and checks both. Keep `PLAZCODE_PUBLISH_SOURCE=0`. Preserve old releases and licence notices; retained GPL corresponding-source obligations remain unresolved before a public release.

**Latest licensing decision (2026-11-01, supersedes earlier GPL-gap status):** owner confirmed ownership of all first-party code and rejected future GPL terms. First-party 1.24.30 is now proprietary (LICENSE / LicenseRef-PlazCode-Proprietary); current headers/Rust metadata/root/browser notices updated, normal user content/use retained. Old GPL releases and third-party licences remain. Root package notices now come from current source; dependency notices ship in runtime. No source ZIP distribution; no Luraph. See license-and-branding-review.md. Full replacement validation/test ZIPs pending.
