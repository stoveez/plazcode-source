# Signing transition for PlazCode 1.26

Local review only. The wire, Cargo, extension, manifest, tag and archive version must all be 1.26.0 for the bridge. The display name is 1.26. The next release's architecture and number are independent. This worktree reuses the 1.25.3 preparation directory. The existing publication jobs and feeds still describe the old distribution.

## Owner ceremony

On a trusted computer with an owner-controlled, encrypted, offline backup volume, run the following in a local terminal. Replace the volume path first. Save the encryption passphrase independently. The unique directory prevents overwriting an earlier backup.

```sh
set -eu
umask 077
backup_volume=/path/to/already-mounted-owner-backup
test -d "$backup_volume"
keydir=$(mktemp -d "$backup_volume/plazcode-successor.XXXXXXXX")
openssl genpkey -algorithm ED25519 -aes-256-cbc -out "$keydir/successor.pem"
openssl pkey -in "$keydir/successor.pem" -pubout -outform DER -out "$keydir/public.der"
python3 - "$keydir/public.der" <<'PY'
from pathlib import Path
import sys
der = Path(sys.argv[1]).read_bytes()
assert len(der) == 44 and der[:-32].hex() == '302a300506032b6570032100'
print(der[-32:].hex())
PY
```

Independently restore the encrypted backup, derive the public key again, and sign/verify a disposable challenge. Copy only the 64 lowercase public hex characters into `development/1.25.3/overlay/successor-public-key.hex`. The production build must reject a blank, malformed, weak or duplicate public pin. Keep the existing release-public-key.hex and Actions secret unchanged. Do not use the project's provision-key command for this step.

## Distribution gates

1. Have a second reviewer check the public fingerprint against the restored backup, the legacy pin, both verification paths, and the fixed feed names. Release-channel builds take their installed key from the source pin. Validation-channel binaries cannot accept production update feeds.
2. Prepare a separately reviewed 1.26 packaging/publication workflow using the old Actions signer for the bridge native and extension manifests and each platform's signed update record. Verify a disposable challenge from that workflow against the legacy public pin before relying on it. If the old signer is unavailable, a stock legacy install cannot authenticate this bridge. Provide an independently authenticated manual distribution instead.
3. Seed each official `after-1.26-{windows,macos,linux}.json` with its old-signed 1.26.0 record. Only then point the corresponding existing `latest*.json` at the same old-signed bridge. Permanently keep those legacy feeds, tagged bridge assets, raw URLs and digests available. The Linux bootstrap installer may still take the legacy route. A returning offline installation first reaches the bridge; its next in-app check uses the new fixed platform feed.
4. Stage each later target with a canonical three-component version strictly greater than 1.26.0. Use the owner-held successor in a separately reviewed signing environment. Sign the matching feed and all incoming package manifests, include the platform-specific asset hash, and bind the candidate application's own installed-file and extension checks to its own production pin. Seed only the successor feeds with these records. The bridge has no old-key fallback for those versions.
5. Before publishing, run stock 1.25.3 → old-signed 1.26 → successor-signed candidate on Windows, Intel/Apple Silicon macOS and Linux, with an offline interval and disposable populated profiles. Exercise the standalone Windows helper and desktop Check for updates, Chromium including the legacy verification fallback, and Firefox. Check rejected signatures, mismatched archive hashes, rollback behavior, restart, data retention and retry. Validate the final release binaries and assets from the exact approved commit. A rollback after cutover needs a higher-numbered successor-signed corrective release.

The packager and signing workflow are independent controls. A passing fixture or validation-channel package cannot establish possession of the production signer. Existing protected-file policy, extension checks, and release-size limits continue to apply.
