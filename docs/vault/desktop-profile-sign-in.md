# Local profiles

Updated 2026-11-30. Implemented in the development copy of 1.25.2 for a future release.

PlazCode opens a local profile automatically. On the first launch after updating, it opens the original saved profile if one is known, or the available local profile. Use Home → Profile to switch, create a profile, or change its picture. Later launches reopen the last selected profile. Startup update checks run in the background so a connection failure does not cover the workspace.

The migration reads names and appearance migration flags from the old encrypted registry once. Saved files and browser storage keep their existing profile IDs, including Guest. If the old registry or key is unavailable, PlazCode can recover existing folders by ID. Data from versions before profiles is copied to the original workspace without overwriting existing edits. The original files and encrypted registry remain on disk for rollback.

Settings, private skills, profile pictures, memory and history already on the device remain on that device. Data held only on the old cloud service is outside the local migration. Local skill import and export and public Workshop browsing remain available. The Workshop owner token still authorizes publishing and moderation.

Linux was verified with the real app and Chromium, using upgrade data in the previous registry format. The app opened the saved workspace, loaded its settings, skills, memory and picture, refused an old bridge session after switching, and reopened a new local profile after restart. Windows and macOS packaged upgrades remain to be verified. This requires a new desktop app and matching extension for release.

## Browser profile recovery

The extension stages a copy of the outgoing data before switching, and finishes an interrupted switch before it takes another copy. The first Guest visit keeps earlier unpartitioned browser settings available for the original profile. Current profile data and pairing information retain their existing storage keys.

## Historical sign-in notes

## 2026-11-02 — guest/signup full test builds VERIFIED and DELIVERED
Full CI [41492949796](https://github.com/stoveez/plazcode-source/actions/runs/41492949796), product source **52b9d19**, attempt 2: Windows, universal Mac, Linux, browsers and final cross-platform release gate ALL SUCCESS. Bootstrap intentionally skipped. Targeted Mac retry acquired ARM host after infrastructure capacity failure; app code unchanged. Intel host fallback is saved for future CI but not used by this successful run.

Exact INNER production-key Windows/Mac ZIPs verified: wrapper SHA/bytes, CRC/paths, signatures, all 241 reviewed JS sources, native formats, Guest UI AND native guard inside Windows executable and BOTH Mac CPU slices, all SHA256SUMS, legal notices, ZERO file-list differences against actual published 1.24.30. Drive names/MIME/exact sizes read back before immediate delivery. [Windows](https://drive.google.com/file/d/1r6WeDH-l-HpF1PZl9IdBwieFmJz6dmCp/view?usp=drivesdk): 51,130,687 bytes, SHA256 3595ca05f3cfd57f8804c0eace079699710fe3caf5e19d5b3bd5c0c0ca0e3031. [Mac](https://drive.google.com/file/d/173LbQ3vWPSxnNnYznUXi8GyNqauvPiep/view?usp=drivesdk): 52,881,981 bytes, SHA256 bd1960c526e7c59aca99ed311c44c567cece3b3a636e1ab0663a5c216087817b. Quit old app; replace all included files in existing PlazCode folder; reload extension/AI tabs. [Full verification](profile-creation-guest-2026-11-02-verification.json).

Persistent themed guest mode and reproduced signup/login recovery bugs fixed; valid remembered profiles retain local access on busy/offline service errors. Guest data stays local/separate and does not consume first-online legacy data. Actual running-app Drive previews were delivered immediately before full builds. Live public fresh synthetic signup/login/session passed, test sessions revoked. Owner confirms affected users ran PUBLISHED 1.24.30; cannot get their Logs, so the original host trigger remains unconfirmed. Need real-user confirmation, not more unrequested features. Earlier logs/version inference was corrected.

Source PUBLIC at delivery; owner reminded immediately to restore Private (settings → Danger Zone → Change visibility → Private). Never change visibility yourself; recheck before ending. Public account API stays Public separately. NO stable publication/main/release/feed changes by this task. Existing stable is 1.24.30, published earlier by existing workflow; future stable needs NEW version and exact revised release notes shown first. Existing 1.24.30 draft includes guest/recovery but must not overwrite the published version. Repo vault/handoff updated; no connected PC vault folder, no PC sync claim. Previous 69a4f8c ZIPs lack guest; these are the replacement links.

## 2026-11-02 — published version corrected; final remembered-login preservation
Owner confirmed affected users run the RELEASED 1.24.30, during signup/login. Verified GitHub v1.24.30 published 15:27 UTC by existing workflow 41469911201 on release/1.24.30-publish / 69434ca; downloaded official Windows ZIP (51,145,646 bytes, SHA256 e76879ba98b1ff37575be73b024e2b9bfaa66c336572b3baa99476d24ec40d08). Its executable SHA256 919a2651f58ecbc00d3e56c9322a588a1c2ff5339aa6020697e545a2870de477 matches earlier 69a4f8c test executable exactly. Published accounts overlay has the same unsafe reuse-of-proof retry. Earlier assumption of an older app based only on screenshot wording was too strong and corrected with owner.

Live Public API fresh synthetic signup 201, fresh login/session 200, both test sessions revoked 200; no real user data touched. Historical host trigger remains unproven; asked for account.service Log lines from affected 1.24.30. New remembered-login review preserves valid cached local access for busy/rate/transport failures, without clearing token; new real-HTTP test added. This last Rust-only refinement needs final native rerun and supersedes CI 41488995618, which must be cancelled/replaced. All earlier local tests/actual guest preview passed; no more feature scope added. Current test ZIP version stays 1.24.30 for direct replacement; any FUTURE stable publication must use a NEW version, never overwrite released 1.24.30. No assistant publish/main/release/feed/visibility changes.

## 2026-11-02 — local guest/signup verification complete; final CI running
Program source **014b79d**, full CI [41488995618](https://github.com/stoveez/plazcode-source/actions/runs/41488995618). No duplicate push runs. All final local native tests pass (5 library + 287 agent, 2 ignored); full JS 0 failures, plus final CSS/UI/storage/extension checks. Exact screenshot wording maps to 1.24.29's non-JSON parser failure; old app did not log the host status. Current public API health/challenges/logins work. Historical reason for the host's unreadable reply remains unproven; affected version/time asked. Fresh-proof/recovery/rate-limit handling fixed without bypassing authentication. Guest works offline and persists separate data, preserving first-online original data. Actual app screenshot already delivered via Drive immediately. Require hosted CI green, then verify and deliver NEW inner Windows/Mac ZIPs through Drive; earlier 69a4f8c ZIPs lack guest. No stable publishing/API deployment/visibility changes. [Verification](profile-creation-guest-2026-11-02-verification.json).

## 2026-11-02 — guest/signup follow-up implemented, final tests/build next
Guest settings/skills/memory persist locally, separate from online accounts; themed exact-text fallback works with account service unavailable and makes no cloud calls. Safe signup recovery uses fresh proofs and password-verified login after ambiguous replies. All native tests (5 library + 286 agent, 2 ignored), actual native+Worker account/guest restart/isolation and account service tests passed. Actual native UI preview already delivered through Drive immediately. Full JS running; focused final UI hidden-control CSS check pending; next fresh full platform CI and verified Windows/Mac Drive ZIPs. Historical tester outage not conclusively identified: current public API checks pass; asked for version/time. Details: [profile follow-up](profile-creation-guest-2026-11-02.md). No stable publish or API deployment.

# Desktop profiles and sign-in

**Latest, 2026-10-30:** replacement full 1.24.27 test ZIPs delivered through Google Drive. CI [41085855952](https://github.com/stoveez/plazcode-source/actions/runs/41085855952), source `38fd7d2`, passed Windows, universal Mac, Linux and browsers. Includes profile pictures, bold Up to date, plus/approval icons, splash fade, parallel protected-file checks and ahead-of-stable update fix. Production signatures, all 235 reviewed JS sources and release layouts verified; actual downloaded Linux startup passed. Source remains Public at delivery; owner reminded to restore Private. Account API stays Public independently. Stable remains 1.24.26. [Verification](/docs/vault/test-build-1.24.27-followups-verification.json).

Older dated entries below are historical; docs/NOW.md is the live handoff.
Updated: 2026-10-30. Implemented, owner-approved design; full verified test packages delivered. Latest stable remains 1.24.26.

The existing loading screen fades into the profile picker. Each new app process starts signed out. Users choose a saved profile, see its theme-colored selection and then green Log in/red Remove controls. First sign-in creates or uses an online username/password account; later launches use the remembered session without retyping. Valid remembered sessions also open local data offline. The Account page provides sync and sign-out/profile switching. Removing a saved profile asks for confirmation, revokes that device session when reachable, and keeps the online account and local data.

## Appearance and actual previews
The owner rejected the initial brown row/list preview. The replacement uses a charcoal glass welcome panel, larger heading, compact horizontal profile rows (matching the first reference) with individual theme colors and selected check badges, redesigned green/red actions and a framed creation tile. Keyboard focus, reduced motion, small windows/scrolling and glow-off remain supported. Show actual running-app screenshots immediately when the feature is ready, before the rest of packaging finishes.

Actual compiled native screenshots with two real local Worker/SQL test accounts:
- [Gold](previews/desktop-profiles-gold.png)
- [Cyan](previews/desktop-profiles-cyan.png)

The screenshots use actual PlazCode HTML served by the compiled native bridge, with real signup/session actions. No image generation or mockup UI. Both were shown to the owner; no JS errors recorded. The separate original PC vault folder remains unavailable to this workspace.

## Isolation and existing data
Native preferences, memory, skills, vault, checkpoints, history, creations, templates, toolkit, Engram databases, MCP configuration and learning state use separate profile stores. Browser appearance, notifications, custom look and wallpaper caches are namespaced by account ID. Existing files are copied only to the first profile; originals and already-created profile edits are kept. The original IndexedDB wallpaper is copied too. Migration acknowledgement prevents deleted wallpaper reappearing on later page reloads.

Profile changes cancel tasks, reset runtime state and reject stale API epochs. Studio dispatches use session-specific wire IDs; late results cannot reach a new profile even with reused caller IDs. Browser extension storage is partitioned; old content-script contexts are invalidated on a profile change and AI tabs must refresh. Normal chat changes do not reset approval choices.

## Account service
Fixed HTTPS endpoint: https://plazcode-accounts-stoveez.mistysong24.chatgpt.site
Sites project: appgprj_6ae3b330d8b481919934a74c73dc7874. Dedicated service source 0176721; review mirror in account-service/. Owner explicitly approved Public audience on 2026-10-30; it is now Public. Real public signup/session/private-sync/revoke checks pass without a Sites bypass. This is independent of GitHub's public-for-builds/private-after-delivery rule. Release apps contain no private Sites bypass; debug-only test access stays in session memory.

Passwords use salted scrypt; server sessions store token hashes. Native saved sign-ins use an authenticated encrypted device registry, private filesystem permissions and atomic recovery backups. Passwords are never persisted. Proof challenges, bounded requests and quotas protect the public credential routes. No account-list endpoint or required email/paid key.

Portable settings and private skills use revision checks and a three-way merge. Changes made while a request is in flight are preserved. Device access grants, paths, credentials, memory and files stay local. Offline changes remain local and retry sync. Optional recovery email/reset, username attribution on future sharing flows and owner administration from the broader account plan remain separate work; do not claim them implemented.

## Verification
- Hosted private API: actual signup/KDF, session validation, isolated sync, unauthorized rejection and revocation passed.
- Native + real Worker/SQLite across two separate installations: signup, first-owner migration, encrypted remembered login, profile isolation, stale epoch and late Studio result rejection, remove preserving data, offline login and settings/skills sync without device grants passed.
- Final full CI: Linux 229, Mac 227, Windows 223 native tests plus 4 library tests each passed (2 ignored). Seven focused account tests also passed locally.
- Actual browser localStorage/IndexedDB tests: first-owner copy, original retention, no overwrite of edits and second-profile isolation pass.
- Actual screen interactions and desktop regression pass; actual shared-i18n desktop language checks pass all 15 languages. Failed saves remain visible through polling and clear after successful retry (explicit browser assertions).
- Extension partition/locked-access checks pass. Old v1.18 fixture now models the account status prerequisite and browser AbortSignal API.
- Full Windows/Mac/Linux/browser CI 40989215099 / 9c175eb passed; fresh production-integrity-signed inner archives delivered. Signatures/source/layouts verified; actual downloaded signed Linux launch passed. Older 962899c archives do not include profiles. Latest stable remains 1.24.26; no stable release authorized.

## Latest polish
Owner requested stronger glow: panel/selected-card halos, avatar/brand highlights, luminous green/red actions and edge lighting now follow the desktop glow treatment. Updated actual gold/cyan images above. Failed-login focus is restored synchronously after unlocking, preventing Escape reaching the page during a frame gap; five consecutive Chromium 141 interaction runs pass with a focus assertion. Optional local appearance caching cannot block a successful account login. Final signed packaging remains pending.

## Arrow and shine refinements
Login uses a vector arrow centered on the right edge. The desktop lift/inset-light treatment, glossy green primary action, panel/card reflections and restrained shine now apply to sign-in; reduced motion disables animation. Actual compiled screenshots above updated; [actual UI recording](previews/desktop-profiles-shine.mp4) shows the effect and theme switching. UI/desktop regressions pass, no native-preview JS errors.

## Latest owner direction: profile rows and background
Use compact wide rectangles, not square profile tiles. Avatar/name/detail/check now align horizontally. Full-screen background also has polished ambient lighting and slow reflections; not only the welcome card. Actual screenshots and recording above are refreshed from the compiled app. Reduced motion disables background/shine animation. The design guard allowlist names the three owner-requested effects explicitly rather than allowing arbitrary repeating motion. UI, theme/design and desktop regressions pass; full fresh CI pending.

## Approved design and CI harness correction
Owner approved the actual rectangular-profile/background screenshot. Keep this design. CI 40987906606 passed browsers, 229 native plus 4 library tests on Linux and real account/native integration. Storage test source extraction used an obsolete exact State declaration; corrected the delimiter and added boundary assertions. Real browser storage and Linux bootstrap/profile-gate/reopen/Quit tests pass locally. Runtime unchanged from 58773d9; final full CI/archive delivery remains pending.

## Final test delivery
2026-10-30: online profiles/sign-in, per-profile data and settings/private-skills sync are included in the full verified 1.24.27 test builds. Owner approved the actual rectangular-profile/background design. CI 40989215099 / source 9c175eb passed Windows, universal Mac, Linux and browsers. Production signatures, reviewed source and official archive layouts verified; inner ZIPs delivered. Account API remains Public by explicit approval. Source repo is now PRIVATE, verified after owner restored visibility. Earlier integration visibility attempts were denied HTTP 403. Latest stable remains 1.24.26.

[Archive verification](test-build-1.24.27-profiles-verification.json) records hashes, sizes, CI/source and checks. Quit the old same-version app and replace the complete folder; reload extensions/AI tabs. Windows is unsigned and Mac is not notarized. The exact approved screenshots/recording remain the implemented design. Earlier pending entries above are historical and superseded by this final result. The separate PC vault folder was not accessible.

## Startup/icon follow-up
2026-10-30 follow-up (not in the delivered ZIPs): replaced the font plus beside Create a new profile with a centered SVG badge and the approval-mode font arrow with the same geometric chevron as Effort. Loading and profile picker now overlap in one fade; the local picker no longer waits on update-network requests (native automatic updates remain independent). Actual screen/crossfade, approval browser, desktop regression and theme checks pass. Owner clarified the long delay is before any window; investigating native protected-file verification separately. Source stays Private. Replacement packages pending.

## Native startup WIP
WIP native startup follow-up: preserved every signature/path/size/hash check and replaced the serial full-tree scan with four bounded verification workers; startup still waits for all workers, without a cache or mtime bypass. Added tamper/missing/symlink regressions and protection/bridge/WebView phase timings. Rust compile/security tests and before/after package timing are pending; do not deliver old ZIPs as containing this change.

## Startup local validation
Native startup checks now compile and pass all 230 native + 4 library tests (2 ignored), including parallel tamper/missing/symlink rejection. Corrected startup timing log placement; existing-instance discovery now explicitly avoids proxies for its loopback-only request. Full verification still completes before bridge/window startup. Optimized before/after timings, actual refreshed preview and replacement platform packages remain pending; delivered Drive ZIPs still contain 9c175eb.

## Current follow-up
Plus/approval chevrons and splash crossfade implemented; native startup verification optimized without skipping checks. Ahead-of-stable update error fixed locally with 21 updater tests passing; Windows/Mac integration added to CI. Profile-picture JPEG/PNG/GIF request is next. No replacement ZIPs yet; delivered Drive archives are still 9c175eb. Immediate actual preview and test ZIP delivery via Google Drive are now binding owner rules. See docs/NOW.md and startup-performance.md.

## Final local profile-picture/startup verification (2026-10-30)
Profile-picture/startup follow-ups now pass local verification: 234 native + 4 library tests, real account/picture two-install sync, actual PNG/JPEG/two-frame GIF upload/removal/rejection, actual i18n all 15 languages, UI/design/storage/approval and Linux startup. Bold sync status is in refreshed real Drive preview. Matching public account service deployed at source 1326d5e; live private picture sync and older-client retention passed. Full replacement Windows/Mac/Linux/browser build remains pending Public source; existing Drive test ZIPs are old 9c175eb and contain no follow-ups.
