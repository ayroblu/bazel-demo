#!/usr/bin/env bash
set -euo pipefail

zip="$PWD/moves-app/moves-app.zip"
app="$HOME/Applications/Moves.app"
binary="$app/Contents/MacOS/Moves"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT

unzip -q "$zip" -d "$staging"

identity=$(security find-identity -v -p codesigning | grep -o '"Apple Development: [^"]*"' | head -1 | tr -d '"' || true)
codesign --force --sign "${identity:--}" "$staging/Moves.app"

pkill -f "^$binary" || true
while pgrep -f "^$binary" >/dev/null; do sleep 0.1; done
mkdir -p "$(dirname "$app")"
rm -rf "$app"
mv "$staging/Moves.app" "$app"
open "$app"
echo "Installed and opened $app"
if pgrep -f "^/Applications/Moves.app/" >/dev/null; then
  echo "The original /Applications/Moves.app is also running. Quit it so only one app moves the windows."
fi
