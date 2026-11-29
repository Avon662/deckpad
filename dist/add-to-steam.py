#!/usr/bin/env python3
"""Adds Deckpad to Steam as a non-Steam game, with its own art.

install.sh runs this for you. By hand, as your user (not sudo):
    ./add-to-steam.py

Steam keeps non-Steam games in userdata/<user>/config/shortcuts.vdf and
their art in config/grid/, named after each shortcut's app id. Steam picks
a random id for shortcuts added through its menu, so the art couldn't be
put in place ahead of time; this script writes the shortcut itself with an
id of our own choosing, the same one every time:

    crc32('"/home/.deckpad/deckpad"' + "Deckpad") | 0x80000000

and puts the art under that id. Steam rewrites shortcuts.vdf when it exits,
so it has to be closed while this runs: the script closes it and opens it
again. Run it again any time; it replaces its own entry and art.

Options:  --remove      take Deckpad out of Steam again
          --no-restart  leave Steam closed afterwards
"""
import json
import os
import shutil
import struct
import subprocess
import sys
import time
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
HOME = os.path.expanduser("~")
BIN = "/home/.deckpad/deckpad"
NAME = "Deckpad"
EXE = f'"{BIN}"'
ICON = f"{HOME}/.local/share/icons/hicolor/256x256/apps/deckpad.png"
APPID = zlib.crc32((EXE + NAME).encode()) | 0x80000000

# Art in ./steam, and where each goes in config/grid.
ART = {
    "poster.png": f"{APPID}p.png",
    "hero.png": f"{APPID}_hero.png",
    "logo.png": f"{APPID}_logo.png",
    "capsule.png": f"{APPID}.png",
}
# Where Steam lays the logo over the hero, in its own format.
LOGO_POSITION = {"nVersion": 1, "logoPosition": {"pinnedPosition": "CenterCenter", "nWidthPct": 60, "nHeightPct": 60}}

# --- Steam's binary VDF: typed key/value maps, kept in order. --------------
MAP, STRING, INT32, FLOAT32, UINT64, END = 0, 1, 2, 3, 7, 8


class VdfError(ValueError):
    """A shortcuts.vdf we don't understand; it's left exactly as it is."""


def vdf_load(data):
    """Parses binary VDF into nested lists of (type, key, value)."""
    try:
        return _vdf_load(data)
    except (IndexError, ValueError, RecursionError) as e:
        raise VdfError(f"not a shortcuts.vdf we can read ({e})") from e


def shortcuts_of(root):
    """The list of shortcut entries, after checking the file is laid out the
    way Steam writes it: a "shortcuts" map whose entries are maps."""
    found = [v for kind, key, v in root if key.lower() == "shortcuts" and kind == MAP]
    if len(found) != 1:
        raise VdfError("no shortcuts list in shortcuts.vdf")
    shortcuts = found[0]
    if any(kind != MAP for kind, _, _ in shortcuts):
        raise VdfError("a shortcut in shortcuts.vdf isn't laid out as Steam writes them")
    return shortcuts


def _vdf_load(data):
    pos = 0

    def cstring():
        nonlocal pos
        end = data.index(b"\0", pos)
        s = data[pos:end].decode("utf-8", "surrogateescape")
        pos = end + 1
        return s

    def read_map():
        nonlocal pos
        items = []
        while True:
            kind = data[pos]
            pos += 1
            if kind == END:
                return items
            key = cstring()
            if kind == MAP:
                items.append((kind, key, read_map()))
            elif kind == STRING:
                items.append((kind, key, cstring()))
            elif kind in (INT32, FLOAT32):
                items.append((kind, key, data[pos:pos + 4]))
                pos += 4
            elif kind == UINT64:
                items.append((kind, key, data[pos:pos + 8]))
                pos += 8
            else:
                raise ValueError(f"unknown VDF type {kind} at byte {pos - 1}")

    root = read_map()
    return root


def vdf_dump(items):
    out = bytearray()
    for kind, key, value in items:
        out.append(kind)
        out += key.encode("utf-8", "surrogateescape") + b"\0"
        if kind == MAP:
            out += vdf_dump(value)
        elif kind == STRING:
            out += value.encode("utf-8", "surrogateescape") + b"\0"
        else:
            out += value
    out.append(END)
    return bytes(out)


def field(items, name, kind):
    """A shortcut's field by name, case-insensitively (Steam isn't
    consistent), if it has the expected type."""
    for k, key, value in items:
        if key.lower() == name.lower() and k == kind:
            return value
    return None


def our_shortcut(index):
    i32 = lambda v: struct.pack("<i", v)  # noqa: E731
    return (MAP, str(index), [
        (INT32, "appid", struct.pack("<I", APPID)),
        (STRING, "AppName", NAME),
        (STRING, "Exe", EXE),
        (STRING, "StartDir", '"/home/.deckpad/"'),
        (STRING, "icon", ICON),
        (STRING, "ShortcutPath", ""),
        (STRING, "LaunchOptions", ""),
        (INT32, "IsHidden", i32(0)),
        (INT32, "AllowDesktopConfig", i32(1)),
        (INT32, "AllowOverlay", i32(1)),
        (INT32, "OpenVR", i32(0)),
        (INT32, "Devkit", i32(0)),
        (STRING, "DevkitGameID", ""),
        (INT32, "DevkitOverrideAppID", i32(0)),
        (INT32, "LastPlayTime", i32(0)),
        (STRING, "FlatpakAppID", ""),
        (MAP, "tags", []),
    ])


def is_ours(entry):
    exe = (field(entry, "Exe", STRING) or "").strip('"')
    appid = field(entry, "appid", INT32)
    return exe == BIN or (appid is not None and struct.unpack("<I", appid)[0] == APPID)


def update(config, remove):
    path = os.path.join(config, "shortcuts.vdf")
    if os.path.exists(path):
        data = open(path, "rb").read()
        shutil.copy2(path, path + ".before-deckpad")
        root = vdf_load(data)
    else:
        root = [(MAP, "shortcuts", [])]
    shortcuts = shortcuts_of(root)
    # Ours out (and any copy added by hand through Steam's menu), the rest
    # renumbered 0, 1, 2... as Steam expects.
    kept = [entry for _, _, entry in shortcuts if not is_ours(entry)]
    if not remove:
        kept.append(None)
    shortcuts[:] = [our_shortcut(i) if e is None else (MAP, str(i), e) for i, e in enumerate(kept)]
    tmp = path + ".tmp"
    open(tmp, "wb").write(vdf_dump(root))
    os.replace(tmp, path)

    grid = os.path.join(config, "grid")
    os.makedirs(grid, exist_ok=True)
    targets = list(ART.values()) + [f"{APPID}.json"]
    if remove:
        for name in targets:
            try:
                os.remove(os.path.join(grid, name))
            except FileNotFoundError:
                pass
        return
    for src, dst in ART.items():
        shutil.copyfile(os.path.join(HERE, "steam", src), os.path.join(grid, dst))
    with open(os.path.join(grid, f"{APPID}.json"), "w") as f:
        json.dump(LOGO_POSITION, f)


def steam_pid():
    out = subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", "steam"], capture_output=True, text=True)
    pids = out.stdout.split()
    return int(pids[0]) if pids else None


def steam_env(pid):
    """Steam's own environment (display, session bus and so on), so it can
    be closed and reopened in its session even from install.sh's sudo."""
    try:
        raw = open(f"/proc/{pid}/environ", "rb").read()
    except OSError:
        return dict(os.environ)
    env = {}
    for item in raw.split(b"\0"):
        key, sep, value = item.partition(b"=")
        if sep:
            env[key.decode(errors="replace")] = value.decode(errors="replace")
    return env


def game_mode(env):
    """In Gaming Mode the session reopens Steam by itself."""
    return env.get("SteamGamepadUI") == "1" or "gamescope" in env.get("XDG_CURRENT_DESKTOP", "").lower()


def main():
    remove = "--remove" in sys.argv
    if os.geteuid() == 0:
        sys.exit("Run this as your own user, without sudo.")
    if not remove and not os.path.exists(BIN):
        sys.exit(f"{BIN} isn't there yet. Run: sudo ./install.sh")
    steam = None
    for root in (f"{HOME}/.local/share/Steam", f"{HOME}/.steam/steam"):
        if os.path.isdir(os.path.join(root, "userdata")):
            steam = root
            break
    if steam is None:
        sys.exit("Couldn't find Steam's userdata folder.")
    configs = []
    for user in sorted(os.listdir(os.path.join(steam, "userdata"))):
        config = os.path.join(steam, "userdata", user, "config")
        if user.isdigit() and user != "0" and os.path.isdir(config):
            configs.append(config)
    if not configs:
        sys.exit("No Steam account has signed in on this Deck yet.")

    pid = steam_pid()
    env = steam_env(pid) if pid else None
    if pid:
        print("Closing Steam for a moment...")
        subprocess.run(["steam", "-shutdown"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(90):
            if not steam_pid():
                break
            time.sleep(0.5)
        else:
            sys.exit("Steam didn't close. Quit it yourself and run this again.")
        time.sleep(1)

    failed = False
    for config in configs:
        try:
            update(config, remove)
        except VdfError as e:
            # Left exactly as it was; better no Deckpad than a broken library.
            print(f"Skipped {config}: {e}", file=sys.stderr)
            failed = True
            continue
        print(("Removed Deckpad from " if remove else "Added Deckpad to ") + config)
    if not remove:
        print(f"App id {APPID}")

    if pid and "--no-restart" not in sys.argv and not game_mode(env):
        print("Opening Steam again.")
        subprocess.Popen(["steam"], env=env, cwd=HOME, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, start_new_session=True)
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
