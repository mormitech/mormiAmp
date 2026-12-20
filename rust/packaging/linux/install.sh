#!/bin/sh
# Per-user install: binary in ~/.local/bin, menu entry and icon so "Open with" lists mormiAmp for audio files.
set -e
cd "$(dirname "$0")"
mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/512x512/apps"
install -m 755 mormiamp "$HOME/.local/bin/mormiamp"
install -m 644 mormiamp.png "$HOME/.local/share/icons/hicolor/512x512/apps/mormiamp.png"
sed "s|^Exec=.*|Exec=$HOME/.local/bin/mormiamp %F|" mormiamp.desktop > "$HOME/.local/share/applications/mormiamp.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
echo "Installed to $HOME/.local/bin/mormiamp (make sure that folder is in your PATH)."
