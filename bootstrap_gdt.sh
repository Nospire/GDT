#!/usr/bin/env bash
# Installs or updates Geekcom Deck Tools: curl -fsSL https://gdt.geekcom.org/gdt | bash
set -euo pipefail

DIR="$HOME/.scripts/geekcom-deck-tools"
URL="${GDT_URL:-https://github.com/Nospire/GDT/releases/latest/download}"
FILE="gdt-linux-x86_64.tar.gz"

say() { printf '%s\n' "$1" "  $2"; }
fail() { say "Ошибка: $1" "Error: $2" >&2; exit 1; }

grep -q '^ID=steamos' /etc/os-release || fail "это только для SteamOS" "this is for SteamOS only"

mkdir -p "$DIR"
# Next to the target, so that the final move is a rename and never leaves half a file.
TMP="$(mktemp -d "$DIR/.new.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

say "Скачиваем Geekcom Deck Tools" "Downloading Geekcom Deck Tools"
curl -fL --retry 3 --progress-bar -o "$TMP/$FILE" "$URL/$FILE" \
    && curl -fsSL --retry 3 -o "$TMP/$FILE.sha256" "$URL/$FILE.sha256" \
    || fail "не скачалось, проверьте интернет" "download failed, check your internet"
(cd "$TMP" && sha256sum -c --quiet "$FILE.sha256") \
    || fail "файл скачался с ошибкой, запустите ещё раз" "the file is damaged, run this again"

mkdir "$TMP/files"
tar -xzf "$TMP/$FILE" -C "$TMP/files"
for f in gdt sing-box gdt.png; do mv -f "$TMP/files/$f" "$DIR/$f"; done
# Left over from 1.x.
rm -rf "$DIR/modules" "$DIR/.version"

APPS="$HOME/.local/share/applications"
mkdir -p "$APPS"
cat > "$APPS/gdt.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Geekcom Deck Tools
Comment=Обновление SteamOS и приложений
Exec=$DIR/gdt
Icon=$DIR/gdt.png
Terminal=false
Categories=System;
DESKTOP
DESKTOP_DIR="$(xdg-user-dir DESKTOP 2>/dev/null || echo "$HOME/Desktop")"
if [[ -d "$DESKTOP_DIR" ]]; then
    install -m 755 "$APPS/gdt.desktop" "$DESKTOP_DIR/gdt.desktop"
fi

if [[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]]; then
    say "Готово, запускаем" "Done, starting"
    nohup "$DIR/gdt" >/dev/null 2>&1 &
else
    say "Готово. Откройте ярлык на рабочем столе" "Done. Open the icon on the desktop"
fi
