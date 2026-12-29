#!/bin/bash
# Runs "Check for updates > install" for real: a copy of the given program (mormiAmp.app on macOS, the binary
# elsewhere) downloads the newest GitHub release and installs it over itself. Then checks that the copy has
# become that release and was started again.
# Usage: packaging/update-test.sh PROGRAM
set -euo pipefail
WORK="$(mktemp -d)"
# a path like users have: spaces and accents
DIR="$WORK/mormi Ámp tű & co"
mkdir "$DIR"
cp -R "$1" "$DIR/"
APP="$DIR/$(basename "$1")"
URL=https://github.com/mormitech/mormiAmp/releases/latest/download
sum() { if command -v sha256sum >/dev/null; then sha256sum < "$1"; else shasum -a 256 < "$1"; fi | cut -d' ' -f1; }
mkdir "$WORK/release" && cd "$WORK/release"
case "$(uname -s)" in
  Darwin) EXE="$APP/Contents/MacOS/mormiamp"; curl -fsSLO $URL/mormiAmp-macos-arm64.zip; ditto -x -k ./*.zip .; NEW=mormiAmp.app/Contents/MacOS/mormiamp ;;
  MINGW*|MSYS*) EXE="$APP"; curl -fsSLO $URL/mormiAmp-windows-x64.zip; "$SYSTEMROOT/System32/tar.exe" -xf mormiAmp-windows-x64.zip; NEW=mormiamp.exe ;;
  *) EXE="$APP"; curl -fsSLO $URL/mormiAmp-linux-x64.tar.gz; tar -xzf ./*.tar.gz; NEW=mormiamp ;;
esac
WANT="$(sum "$NEW")"
[ "$(sum "$EXE")" != "$WANT" ] || { echo "this already is the newest release"; exit 1; }
running() {
  case "$(uname -s)" in
    MINGW*|MSYS*) powershell -NoProfile -Command "@(Get-Process mormiamp -ErrorAction SilentlyContinue | Where-Object Path -like '*$(basename "$WORK")*').Id" ;;
    *) pgrep -f "$(basename "$WORK")/mormi" || true ;;
  esac | tr -d '\r'
}
"$EXE" --version > "$WORK/out.txt" && cat "$WORK/out.txt"
# into a file, not a pipe: the restarted player inherits it and would keep a pipe open
"$EXE" --update-test > "$WORK/out.txt" 2>&1 || { cat "$WORK/out.txt"; exit 1; }
cat "$WORK/out.txt"
for _ in $(seq 60); do
  sleep 1
  # the helper removes its folder when it is done
  if ! ls -d "$DIR"/.mormiamp-update-* >/dev/null 2>&1 && [ "$(sum "$EXE" 2>/dev/null || true)" = "$WANT" ]; then
    echo "updated"
    sleep 3
    PIDS="$(running)"
    [ -n "$PIDS" ] || { echo "but not started again"; ls -la "$DIR"; exit 1; }
    echo "started again: $PIDS"
    for p in $PIDS; do if command -v taskkill >/dev/null; then taskkill //F //PID "$p"; else kill "$p"; fi; done
    ls -A "$DIR"
    exit 0
  fi
done
echo "not updated"
ls -la "$DIR"
exit 1
