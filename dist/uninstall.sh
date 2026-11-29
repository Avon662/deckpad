#!/bin/bash
# Run on the Steam Deck: double-click it, or ./uninstall.sh. It asks for
# your password.
# Takes Deckpad out of Steam (its shortcut and art), and removes
# /home/.deckpad, the sudo rule, the menu entry and the icon. The same as
# `sudo ./install.sh --uninstall`.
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
    echo "Removing Deckpad needs your password (sudo), to:"
    echo "  - delete /home/.deckpad, which belongs to root"
    echo "  - remove its rule in /etc/sudoers.d"
    echo "(No password yet? Close this, run passwd in Konsole, then try again.)"
    echo
    exec sudo "$SELF" "$@"
fi
exec "$(dirname "$SELF")/install.sh" --uninstall
