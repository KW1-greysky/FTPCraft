#!/usr/bin/env bash
# macOS: build an app that updates from this computer, to try the whole way by hand.
#   A (current version) updates to B; C is a newer one that fails right after the update.
# Writes everything to target/update-test/<time>. Uses a throwaway key and its own config
# folder (~/ftpcraft-test/config), so your servers and passwords are not touched.
#   script/update-test.sh <minisign program>
set -euo pipefail
cd "$(dirname "$0")/.."
minisign=${1:?usage: script/update-test.sh <minisign program>}
git diff --quiet -- Cargo.toml Cargo.lock || { echo "Commit Cargo.toml and Cargo.lock first." >&2; exit 1; }

root=$PWD
out="$root/target/update-test/$(date +%H%M%S)"
serve="$out/serve"
mkdir -p "$serve" "$out/key" "$HOME/ftpcraft-test/config"
trap 'git -C "$root" checkout -q -- Cargo.toml Cargo.lock' EXIT

"$minisign" -G -E -W -p "$out/key/test.pub" -s "$out/key/test.key" >/dev/null
export FTPCRAFT_TEST_URL="http://127.0.0.1:8766"
FTPCRAFT_TEST_KEY=$(sed -n 2p "$out/key/test.pub")
export FTPCRAFT_TEST_KEY
export FTPCRAFT_FEATURES="ftpcraft/update-test"
current=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
major_minor=${current%.*}
patch=${current##*.}
arch=$(uname -m)

build() { # name version
  git checkout -q -- Cargo.toml Cargo.lock
  sed -i '' "s/^version = \"$current\"/version = \"$2\"/" Cargo.toml
  cargo update -q --workspace --offline
  script/package-macos.sh --native >"$out/build-$1.log" 2>&1 || { tail -20 "$out/build-$1.log"; exit 1; }
  local app="dist/ftpcraft-$2-macos-$arch/FTPCraft.app"
  plutil -insert LSEnvironment -json "{\"FTPCRAFT_CONFIG_DIR\":\"$HOME/ftpcraft-test/config\"}" "$app/Contents/Info.plist"
  codesign --force --sign - "$app"
  mkdir -p "$out/$1"
  cp -R "$app" "$out/$1/FTPCraft.app"
  COPYFILE_DISABLE=1 tar -C "$out/$1" -czf "$serve/test-$1.tar.gz" FTPCraft.app
  # Out of dist/: these must never be taken for a release.
  mkdir -p "$out/dist-$1"
  mv "dist/ftpcraft-$2-macos-$arch" "dist/ftpcraft-$2-macos-$arch".{dmg,tar.gz} "$out/dist-$1/"
}

manifest() { # name version file
  python3 -I - "$2" "$serve/test-$1.tar.gz" "$serve/$3" <<'PY'
import hashlib, json, os, sys
version, archive, target = sys.argv[1:]
data = open(archive, "rb").read()
json.dump({"format": 1, "app": "ftpcraft", "version": version, "date": "2026-01-31",
           "notes": f"Test release {version}. Nothing here is published.",
           "files": {"macos-universal": {"name": os.path.basename(archive), "size": len(data),
                                          "sha256": hashlib.sha256(data).hexdigest()}}},
          open(target, "w"))
PY
  "$minisign" -S -W -s "$out/key/test.key" -m "$serve/$3" -x "$serve/$3.minisig" -t "test" </dev/null
}

build a "$current"
# A goes through the browser like a real download.
mkdir -p "$out/dmg"
cp -R "$out/a/FTPCraft.app" "$out/dmg/FTPCraft Test.app"
ln -s /Applications "$out/dmg/Applications"
hdiutil create -quiet -volname "FTPCraft Test" -srcfolder "$out/dmg" -format UDZO "$serve/FTPCraft-Test.dmg"

b="$major_minor.$((patch + 1))"
c="$major_minor.$((patch + 2))"
build b "$b"
FTPCRAFT_TEST_CRASH=1 build c "$c"
manifest b "$b" update.json
manifest c "$c" update-broken.json
echo "$serve"
