"""Exercise the actual Cargo build script against disposable files outside the checkout.
Pass the build-script-build executable from the bridge's Cargo target directory.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

build_script = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(prefix="plazcode-key-policy-") as name:
    root = Path(name)
    agent = root / "agent"
    agent.mkdir()
    def public_key(label):
        private = root / label
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", private], check=True)
        spki = subprocess.check_output(["openssl", "pkey", "-in", private, "-pubout", "-outform", "DER"])
        private.unlink()
        assert spki[:-32].hex() == "302a300506032b6570032100"
        return spki[-32:].hex()

    old, successor = public_key("old.pem"), public_key("next.pem")
    (root / "release-public-key.hex").write_text(old)
    env = dict(os.environ, CARGO_MANIFEST_DIR=str(agent), PROFILE="release",
               PLAZCODE_PROTECTION_CHANNEL="release", PLAZCODE_RELEASE_PUBLIC_KEY="ab"*32)
    for pin in ["", old, "xyz", successor.upper(), "00"*32, "01"+"00"*31, "ff"*32, successor]:
        (root / "successor-public-key.hex").write_text(pin)
        r = subprocess.run([build_script], env=env, capture_output=True, text=True)
        assert (r.returncode == 0) == (pin == successor), pin
        if r.returncode == 0:
            assert f"cargo:rustc-env=PLAZCODE_RELEASE_PUBLIC_KEY={old}" in r.stdout
            assert f"cargo:rustc-env=PLAZCODE_BRIDGE_SUCCESSOR={successor}" in r.stdout
print("PASS release pin isolation, proper curve point, empty/weak/malformed/same-key rejection")
