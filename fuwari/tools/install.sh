#!/usr/bin/env bash
set -euo pipefail

zip="$PWD/fuwari/fuwari.zip"
app="$HOME/Applications/Fuwari.app"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT

unzip -q "$zip" -d "$staging"

identity=$(security find-identity -v -p codesigning | grep -o '"Apple Development: [^"]*"' | head -1 | tr -d '"' || true)
codesign --force --sign "${identity:--}" "$staging/Fuwari.app"

pkill -x Fuwari || true
while pgrep -x Fuwari >/dev/null; do sleep 0.1; done
mkdir -p "$(dirname "$app")"
rm -rf "$app"
mv "$staging/Fuwari.app" "$app"
open "$app"
echo "Installed and opened $app"
