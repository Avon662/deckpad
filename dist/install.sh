#!/bin/bash
# Run on the Steam Deck in Desktop Mode: double-click it, or ./install.sh
# Remove again with uninstall.sh the same way. Either asks for your password.
#
# Puts the deckpad binary in /home/.deckpad, owned by root, and lets your
# user run exactly `deckpad serve` (the part that rewires the USB port) as
# root without a password. The window itself runs as you and starts and
# stops that part. Then adds Deckpad to your Steam library with its icon
# and art (add-to-steam.py, run as you; Steam closes and reopens).
#
# Why /home/.deckpad: /home survives SteamOS updates, and /home itself is
# root's, so nothing running as your user can swap the binary for another
# and get root through the sudo rule.
set -euo pipefail

# Double-clicked in the file manager there's no terminal to ask for the
# password in (or to show what happened), so open one and run there.
SELF="$(readlink -f "$0")"
if [ "$(id -u)" -ne 0 ] && [ ! -t 0 ]; then
    for term in konsole xterm; do
        if command -v "$term" >/dev/null; then
            exec "$term" -e bash -c '"$0" "$@"; echo; read -rp "Press Enter to close. "' "$SELF" "$@"
        fi
    done
fi
if [ "$(id -u)" -ne 0 ]; then
    echo "Deckpad needs your password (sudo) once, to:"
    echo "  - put deckpad in /home/.deckpad, owned by root, so nothing can swap it"
    echo "  - let it switch the USB port to controller mode without asking again"
    echo "Steam and the app menu are set up as you, not root."
    echo "(No password yet? Close this, run passwd in Konsole, then try again.)"
    echo
    exec sudo "$SELF" "$@"
fi

HERE="$(cd "$(dirname "$0")" && pwd)"
USER_NAME="${SUDO_USER:-deck}"
USER_HOME="$(getent passwd "$USER_NAME" | cut -d: -f6)"
DEST=/home/.deckpad
BIN="$DEST/deckpad"
# sudo reads /etc/sudoers.d alphabetically and the last matching rule wins,
# so this must sort after SteamOS's "wheel" file, whose password-for-all rule
# would otherwise override ours.
SUDOERS=/etc/sudoers.d/zzz-deckpad
OLD_SUDOERS=/etc/sudoers.d/deckpad
DESKTOP="$USER_HOME/.local/share/applications/deckpad.desktop"
ICONS="$USER_HOME/.local/share/icons/hicolor"

# Earlier versions ran as a systemd service.
for unit in deckpad.service deckpad@edge.service deckpad@plain.service; do
    systemctl stop "$unit" 2>/dev/null || true
done
if [ -e /etc/systemd/system/deckpad.service ] || [ -e /etc/systemd/system/deckpad@.service ]; then
    rm -f /etc/systemd/system/deckpad.service /etc/systemd/system/deckpad@.service
    systemctl daemon-reload
fi

# add-to-steam.py as the user, never root: it edits their Steam files.
steam_shortcut() {
    if ! sudo -u "$USER_NAME" -H python3 "$HERE/add-to-steam.py" "$@"; then
        echo "Couldn't update Steam; run ./add-to-steam.py $* (without sudo) to retry." >&2
    fi
}

if [ "${1:-}" = "--uninstall" ]; then
    steam_shortcut --remove
    rm -f "$SUDOERS" "$OLD_SUDOERS" "$DESKTOP" "$ICONS/scalable/apps/deckpad.svg" "$ICONS/256x256/apps/deckpad.png"
    rm -rf "$DEST"
    echo "deckpad removed."
    exit 0
fi

install -d -o root -g root -m 0755 "$DEST"
install -o root -g root -m 0755 "$HERE/deckpad" "$BIN"

# Exactly the two commands the window runs, nothing else. !use_pty keeps
# sudo from putting a terminal between the window and deckpad's pipes.
TMP="$(mktemp)"
cat > "$TMP" <<EOF
Defaults!$BIN !use_pty
$USER_NAME ALL=(root) NOPASSWD: $BIN serve --mode edge --stdin, $BIN serve --mode plain --stdin
EOF
if ! visudo -cf "$TMP" >/dev/null; then
    rm -f "$TMP"
    echo "The sudo rule didn't check out; nothing changed in /etc/sudoers.d." >&2
    exit 1
fi
install -o root -g root -m 0440 "$TMP" "$SUDOERS"
rm -f "$TMP" "$OLD_SUDOERS"

# The icon (SVG for the desktop, PNG for Steam) and a menu entry.
GROUP="$(id -gn "$USER_NAME")"
# As the user, so any parent folders this creates are theirs too.
sudo -u "$USER_NAME" mkdir -p "$(dirname "$DESKTOP")" "$ICONS/scalable/apps" "$ICONS/256x256/apps"
install -o "$USER_NAME" -g "$GROUP" -m 0644 "$HERE/deckpad.svg" "$ICONS/scalable/apps/deckpad.svg"
install -o "$USER_NAME" -g "$GROUP" -m 0644 "$HERE/deckpad.png" "$ICONS/256x256/apps/deckpad.png"
cat > "$DESKTOP" <<EOF
[Desktop Entry]
Type=Application
Name=Deckpad
Comment=Use the Deck as a wired DualSense Edge
Exec=$BIN
Icon=deckpad
StartupWMClass=deckpad
Terminal=false
Categories=Game;Utility;
EOF
chown "$USER_NAME:" "$DESKTOP"

echo "Installed $BIN"
steam_shortcut

echo
echo "Done. Launch Deckpad from your library in Gaming Mode and plug the"
echo "Deck into your PC."
