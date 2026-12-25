#!/usr/bin/env python3
"""Prepare and publish the signed update information of a draft release. See SIGNING.md.

  update-manifest.py prepare vX.Y.Z   check the draft's files and write ftpcraft-update.json
  update-manifest.py upload  vX.Y.Z   check the signature and attach both files to the draft

Never touches a secret key: signing is done by the owner, in an account of its own.
"""
import datetime, hashlib, json, pathlib, re, shutil, subprocess, sys, tempfile

REPO = "KW1-greysky/FTPCraft"
ROOT = pathlib.Path(__file__).resolve().parent.parent
SHARED = pathlib.Path("/Users/Shared" if sys.platform == "darwin" else "C:/Users/Public")
MANIFEST = SHARED / "ftpcraft-update.json"
SIGNATURE = SHARED / "ftpcraft-update.json.minisig"
# Limits of the app (crates/update).
MAX_NOTES, MAX_MANIFEST = 32 * 1024, 64 * 1024


def fail(text):
    sys.exit(f"error: {text}")


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout


def assets(version):
    """File per platform; the macOS one is the archive the app can install, not the disk image."""
    return {
        "macos-universal": f"ftpcraft-{version}-macos-universal.tar.gz",
        "windows-x86_64": "ftpcraft-windows-x86_64.zip",
        "linux-x86_64": f"ftpcraft-{version}-linux-x86_64.tar.gz",
    }


def draft(tag):
    release = json.loads(run("gh", "release", "view", tag, "-R", REPO, "--json", "isDraft,isPrerelease,body,assets"))
    if not release["isDraft"] or release["isPrerelease"]:
        fail(f"{tag} must be a draft and not a pre-release")
    return release


def prepare(tag):
    version = tag.removeprefix("v")
    release = draft(tag)
    notes = release["body"].replace("\r\n", "\n").strip()
    if not notes:
        fail("write the release text (English) into the draft first")
    if len(notes.encode()) > MAX_NOTES:
        fail("the release text is too long for the app")
    commit = run("git", "-C", str(ROOT), "rev-parse", f"{tag}^{{commit}}").strip()
    listed = {a["name"]: a for a in release["assets"]}
    files = {}
    with tempfile.TemporaryDirectory() as tmp:
        for platform, name in assets(version).items():
            if name not in listed:
                fail(f"the draft has no {name}")
            run("gh", "release", "download", tag, "-R", REPO, "-p", name, "-D", tmp)
            path = pathlib.Path(tmp) / name
            # Built by our release workflow from exactly this tag and commit?
            run("gh", "attestation", "verify", str(path), "--repo", REPO,
                "--signer-workflow", f"{REPO}/.github/workflows/release.yml",
                "--source-ref", f"refs/tags/{tag}", "--source-digest", commit,
                "--deny-self-hosted-runners")
            data = path.read_bytes()
            digest = hashlib.sha256(data).hexdigest()
            if listed[name].get("digest") != f"sha256:{digest}":
                fail(f"{name} differs from what GitHub lists")
            files[platform] = {"name": name, "size": len(data), "sha256": digest}
    manifest = {
        "format": 1,
        "app": "ftpcraft",
        "version": version,
        "date": datetime.date.today().isoformat(),
        "notes": notes,
        "files": files,
    }
    text = json.dumps(manifest, indent=2, ensure_ascii=False) + "\n"
    if len(text.encode()) > MAX_MANIFEST:
        fail("update.json is too large for the app")
    MANIFEST.write_bytes(text.encode())
    print(f"written: {MANIFEST}\nversion {version}, commit {commit}")
    for f in files.values():
        print(f"  {f['sha256']}  {f['name']}")


def upload(tag):
    draft(tag)
    manifest = json.loads(MANIFEST.read_bytes())
    if manifest.get("version") != tag.removeprefix("v"):
        fail(f"{MANIFEST} is for version {manifest.get('version')}")
    with tempfile.TemporaryDirectory() as tmp:
        data, signature = pathlib.Path(tmp) / "update.json", pathlib.Path(tmp) / "update.json.minisig"
        shutil.copyfile(MANIFEST, data)
        shutil.copyfile(SIGNATURE, signature)
        # The same check the app makes, with the keys built into it.
        print(run("cargo", "run", "-q", "--locked", "--manifest-path", str(ROOT / "Cargo.toml"),
                  "-p", "ftpcraft-update", "--example", "check", "--", str(data), str(signature)), end="")
        run("gh", "release", "upload", tag, str(data), str(signature), "-R", REPO, "--clobber")
    print("attached; now check the draft and publish it")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("prepare", "upload") or not re.fullmatch(r"v\d+\.\d+\.\d+", sys.argv[2]):
        sys.exit(__doc__)
    try:
        {"prepare": prepare, "upload": upload}[sys.argv[1]](sys.argv[2])
    except subprocess.CalledProcessError as e:
        fail(f"{' '.join(e.cmd[:3])} failed: {e.stderr.strip()}")
