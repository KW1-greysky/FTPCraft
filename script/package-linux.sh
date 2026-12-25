#!/usr/bin/env bash
# Build release binaries and pack dist/ftpcraft-<version>-linux-<arch>.tar.gz
# (binaries, icon, .desktop file, licences, README).
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
arch=$(uname -m)
cargo build --release --locked -p ftpcraft -p ftpcraft-cli
name="ftpcraft-${version}-linux-${arch}"
out="dist/${name}"
rm -rf "$out" && mkdir -p "$out"
cp target/release/ftpcraft target/release/ftpcraft-cli "$out/"
target/release/ftpcraft --write-icon "$out/ftpcraft.png"
cp packaging/linux/ftpcraft.desktop LICENSE-MIT LICENSE-APACHE README.md README.de.md CHANGELOG.md "$out/"
cat > "$out/install.sh" <<'INSTALL'
#!/usr/bin/env bash
# Install for the current user (no root needed).
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/512x512/apps
install -m755 ftpcraft ftpcraft-cli ~/.local/bin/
install -m644 ftpcraft.png ~/.local/share/icons/hicolor/512x512/apps/ftpcraft.png
install -m644 ftpcraft.desktop ~/.local/share/applications/ftpcraft.desktop
echo "FTPCraft installed to ~/.local/bin (make sure it is in your PATH)."
INSTALL
chmod +x "$out/install.sh"
tar -C dist -czf "dist/${name}.tar.gz" "$name"
echo "dist/${name}.tar.gz"
