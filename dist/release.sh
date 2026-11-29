#!/bin/bash
# Builds Deckpad for the Steam Deck and packs deckpad-steamdeck.tar.gz, the
# download for a GitHub release: a deckpad/ folder with the binary, the
# installer, the uninstaller, the Steam art and the licenses.
#
# Builds inside Debian bookworm (docker or podman) so the binary links
# against an older glibc than any SteamOS 3 ships.
set -euo pipefail
cd "$(dirname "$0")/.."

RUNNER="$(command -v docker || command -v podman || true)"
if [ -z "$RUNNER" ]; then
    echo "Needs docker or podman." >&2
    exit 1
fi
mkdir -p "$HOME/.cargo/registry"
"$RUNNER" run --rm --user "$(id -u):$(id -g)" -e CARGO_HOME=/cargo -e HOME=/tmp \
    -v "$HOME/.cargo/registry:/cargo/registry" -v "$PWD:/src" -w /src \
    rust:1.94-bookworm cargo build --release --target-dir target/deck
cp target/deck/release/deckpad dist/deckpad

OUT="$PWD/deckpad-steamdeck.tar.gz"
STAGE="$(mktemp -d)"
mkdir "$STAGE/deckpad"
cp -r dist/deckpad dist/install.sh dist/uninstall.sh dist/add-to-steam.py \
    dist/deckpad.svg dist/deckpad.png dist/steam "$STAGE/deckpad/"
cp README.md LICENSE-MIT LICENSE-APACHE "$STAGE/deckpad/"
# The binary embeds the Inter font, shader code ported from Slug and the
# crates it depends on, whose licenses ask for their notices to travel with it.
mkdir "$STAGE/deckpad/licenses"
cp assets/fonts/OFL-Inter.txt src/bin/deckpad/shaders/LICENSE-SLUG.txt "$STAGE/deckpad/licenses/"
python3 dist/third-party-licenses.py > "$STAGE/deckpad/licenses/THIRD-PARTY-LICENSES.txt"
tar -C "$STAGE" -czf "$OUT" deckpad
rm -rf "$STAGE"
echo "Wrote $OUT"
