---
title: Releasing an update
updated: 2026-10-28
---
# Releasing

**Current (2026-11-28): 1.25.1 published** (record at the bottom). Previous: 1.25.0 published (see its record at the bottom). Previous: 1.24.36 (validation 44936501888 on `137838e6`, publish 44941406099 from `release/1.24.36-publish`, pin commit `11798940`). The next version needs the new-version checklist. The steps below were written for 1.24.30: read every `1.24.30` in them as the current version.

Official releases live in the public repo `stoveez/PlazCode`, branch `main`: only zips and the feeds. They are prepared and published from the private repo, branch `release/1.24.30-publish`, by the workflow `publish-1.24.30.yml`. Nothing is rebuilt at publish time. Private `main` is the old line and is not used for releases.

## Steps (walk the owner through them in plain words every time)
1. Owner makes the repo public.
2. Full validation (`validate-1.24.30.yml`) green on the exact final commit, on Windows, Mac and Linux, including the Mac desktop test and Firefox checks.
3. Write the plain release notes in `development/1.24.30/release-entry.json` (under 2,000 characters). Put `VALIDATION_RUN` and `VALIDATED_SHA` in `publish-1.24.30.yml`. Dry run into `stoveez/plazcode-publish-test`; check the feeds, checksums and release page.
4. Ask the owner for a clear yes to publish THAT exact update. Then set `PUBLIC_REPO` back to `stoveez/PlazCode` and start the workflow (secret `PUBLIC_REPO_TOKEN`; never print it).
5. Verify the live `latest.json`, `latest-macos.json` and one download (version, link, sha256). An older installed copy must still update.
6. Remind the owner to set the repo back to Private.

Read `publish-1.24.30.yml` and `development/1.24.30/promote.py` before the first real publish. Moving work into `release/1.24.30-publish` needs the owner's clear yes. See also [owner-rules](owner-rules.md).

## Extra details
- Release text must stay under 2,000 characters (checked once: about 1,360).
- `PLAZCODE_QUICK` skips the Mac desktop test; only for small fixes the owner approves.
- For a new version number, copy the 1.24.22 workflows and `development/1.24.24` to the new number and update the names inside. One release branch per version. Then update every note that names the version: [new-version-checklist](new-version-checklist.md).
- Practice runs go to the throwaway repo `stoveez/plazcode-publish-test` first. Never push to the public repo by hand; only the publish workflow writes there.
- The private repo's own `main` is the old line (about 105 commits behind `claude/plazcode-dev` on 2026-10-24). Do not use it for a release.
- Release description wording and bold marks: always follow [release-format](release-format.md) (plain words, under 2,000 characters, no role mention).

## The main-ancestry gate (learned 2026-10-25, 1.24.22)
The publish workflow gates on `git merge-base --is-ancestor origin/main HEAD` and later pushes the release commit to `main`. That release commit lives OFF the `claude/plazcode-dev` line, so after one release `main` no longer sits on dev's history and the next publish from dev fails the gate ("Keep the private build record"). Two things fix it, both now done:
1. The workflow fetches the LIVE main first: `git fetch origin main:refs/remotes/origin/main` then `--is-ancestor refs/remotes/origin/main HEAD` (a stale cached `origin/main` made the check look fine locally while CI saw the real, newer main).
2. After each publish, merge `origin/main` back into `claude/plazcode-dev` with `git merge -s ours` (keeps dev's exact source, just records main as a parent) so the next release descends from main. Done for 1.24.22. Do this again after 1.24.23.
If a publish still fails this gate, on the publish branch run `git fetch origin main:refs/remotes/origin/main && git merge -s ours origin/main` (source stays identical) before re-running.

## 1.24.25 publication lessons (2026-10-26)
- A new publication branch's first push did not register its workflow; a follow-up change to the publication file on the existing branch did.
- Use one global single-quoted VALIDATED_SHA/VALIDATION_RUN pair. Double-quoted YAML is valid, but the existing pin-format guard rejects it. Run `python3 development/1.24.25/test-promote-permissions.py` before starting publication.
- Preserve the previous published changelog when dev's root metadata is older than main. Publication-only metadata can change after validation; program/packaging inputs must match the validated commit exactly.
- The owner requested direct release, no separate test build. Full validation and the packaged Mac desktop gate still ran.

## 1.24.26 publication record (2026-10-28)
Published in 40781780030 using exact-source validation 40772509288 / a74ae17, with packaged Mac desktop gate passed. Public commit d514655; signed feeds and downloaded Windows signed tree verified. Canonicalize generated Firefox metadata BEFORE signing; signatures cover bytes. Promotion permits only exact LF/CRLF checkout variants for the directly read protection loader source template, while verifying signed output bytes and pinned key/channel. Encrypted decoder maps and checksum index are retained in the private release record after real decryption checks outside the repo. Both credentials denied automatic source Private restoration (403); owner action is pending.

**1.24.30 owner rule (2026-11-01): no source ZIP distribution.** Packaging/promotion create no source archive and CI excludes source ZIP uploads. Hash-only `source-proof.json` reports bind prepared source to Windows/Mac validation; promotion reconstructs from the exact checkout and checks both. Keep `PLAZCODE_PUBLISH_SOURCE=0`. Preserve old releases and licence notices; retained GPL corresponding-source obligations remain unresolved before a public release.

**Latest licensing decision (2026-11-01, supersedes earlier GPL-gap status):** owner confirmed ownership of all first-party code and rejected future GPL terms. First-party 1.24.30 is now proprietary (LICENSE / LicenseRef-PlazCode-Proprietary); current headers/Rust metadata/root/browser notices updated, normal user content/use retained. Old GPL releases and third-party licences remain. Root package notices now come from current source; dependency notices ship in runtime. No source ZIP distribution; no Luraph. See license-and-branding-review.md. Full replacement validation/test ZIPs pending.

## 1.24.34 publication record (2026-11-18)
Owner said "just release the update" as 1.24.34. Copied `development/1.24.33` to `development/1.24.34` with a global version replace; lines that compared two versions (1.24.33 vs 1.24.34) collapsed and had to be moved up to 1.24.34 vs 1.24.35 (`agent/src/release_variant.rs`, `test-release-variant.mjs`). `validate-1.24.33.yml` no longer runs on the dev branch. The Linux job failed all day on download.blender.org answering 403 to GitHub runners; the workflow now tries Blender's official mirrors with the same sha256. Validation 44403715588 on `3ea08a4` all green; publish 44412679897 (wait-native, Mac desktop lifetime test, publish) green; public commit `f7dbbeb`. Feeds `latest.json`, `latest-macos.json`, `latest-linux.json` read 1.24.34 and the Windows zip's sha256 (53,460,853 bytes) matches the feed. Dev merged `origin/main` with `-s ours` afterwards (`e2e5dc9`).

## 1.24.35 publication record (2026-11-21)
Owner said "release the update". Copied `development/1.24.34` to `development/1.24.35`: replaced 1.24.35 with 1.24.36 first and then 1.24.34 with 1.24.35, so lines comparing two versions stayed apart (`release_variant.rs`, `test-release-variant.mjs`); regex spots `1\.24\.34` (test-update-handoff.py, test-plazlib.js) fixed by hand. While validating, the owner reported three DeepSeek problems, fixed before publishing (NOW items 34-36). Release notes shown to the owner first (1,994 characters). Validation 44919915936 on `c7b9ca15`: the Linux job timed out once in test-linux-desktop.cjs ("Blockbench card ready after a real answer", passed on the same code before) and passed on `gh run rerun --failed` (attempt 2); promote accepted the re-run. Publish 44928385233 (wait-native, Mac desktop, publish) green; public commit `c9ddb6a`. Feeds `latest.json`, `latest-macos.json`, `latest-linux.json` read 1.24.35; sha256 of the Windows (53,778,138 bytes), Mac (56,252,102) and Linux (50,983,508) downloads match the feeds. Dev merged `origin/main` with `-s ours` afterwards.

## 1.24.36 publication record (2026-11-21)
Owner: "just publish upd again, no need to test" (no separate test build). Same copy method as 1.24.35 (1.24.36 -> 1.24.37 first, then 1.24.35 -> 1.24.36, plus the escaped `1\.24\.35` regex spots). Contents: Windows taskbar fix (NOW 37) and Roblox Studio through TuxBlox on Linux (NOW 38). Release notes 1,408 characters, shown to the owner first. Validation 44936501888 on `137838e6` green first try; publish 44941406099 green; public commit `e1ec6a0`. Feeds read 1.24.36; sha256 of the Windows (53,813,680 bytes), Mac (56,299,634) and Linux (51,019,630) downloads match. Dev merged `origin/main` with `-s ours`.

## 1.25.0 publication record (2026-11-28)
Owner: "do the necessary tests and release the update" with notes covering everything since 1.24.36 (5,302 characters, the one-time exception: `github.long_release_notes`, see release-format.md; the limit is back to 1,999 for later releases). Contents: TypeScript rewrite, Direct Chat, Studio Dock, new AI sites, Skills/Workshop, accounts, Hyper look, experimental DeepSeek Anti-Ban Shield, 64 bug fixes. First validation on `f802e6a7` (run 46178075032) failed one ChatGPT browser test (flaky); the notes commit `1bb3a2d3` passed fully (run 46182438240: Windows, Mac, Linux, browsers, release-check). Publish 46186696787 from `release/1.25.0-publish` (pin commit `7e476c5d`; the promote test now allows long notes only with the flag) green; public commit `3934511`. Feeds read 1.25.0; sha256 of the Windows (45,927,674 bytes), Mac (49,604,220) and Linux (44,086,682) downloads match. Release page not opened from the session (no GitHub API access); check it by eye.

## 1.25.1 publication record (2026-11-28)
Owner update ("js the update", no release notes; minimal entry). Account worker deployed first (version `b4d47d7a` from `8ed03d2a`). First validation `46207733588` failed on Windows `test-licenses.py`: `.gitattributes` had no line-ending rules for `development/1.25.1` (added, checklist updated). Validation `46208231419` on `e277b217` fully green. Publish run `46211775667` stopped before anything public: private main had the 1.25.0 release record that dev lacked (my earlier ours-merge used a stale origin/main). Fixed by merging main into the publish branch with `-s ours` (no source change) and correcting the stale hard-coded record title. Publish run `46212600968`: public commit `720e460`, feeds 1.25.1, Windows/Mac/Linux sha256 match. Its last step (record on private main) failed: `record-release.py` needed `docs/version-notes/1.25.1/NEXT-UPDATE-PLAN.md`, which does not exist; now optional. So private main has no 1.25.1 record; dev holds it. The automatic restore-to-Private step was skipped as a result.

## 1.25.2 publication record (2026-11-29)
Owner update (minimal notes). Contents: old profiles move to the new account service on sign-in (worker `/v1/migrate-legacy` deployed first, version `63c404a5`), Studio Dock grows with its content + Minimize button, quitting time-limited. Bump note: copied 1.25.1 with a blanket `1.25.1` -> `1.25.2` replace (no `1.25.2` strings existed in the old tree, so nothing collapsed); also the escaped `1\.25\.1` regex spots (test-plazlib.js, test-update-handoff.py). First validation `46220175251` failed only because the new Chromium dock test did not skip on native jobs (fixed in `120718ff`; the ChatGPT "full decoration pass" browser test flaked once, passed on the rerun). Validation `46221788212` on `120718ff`, publish `46225773632` from `release/1.25.2-publish` (`merge -s ours origin/main` first), public commit `72fa32a`.
