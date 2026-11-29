#!/usr/bin/env bash
set -euo pipefail

target="${1:-aarch64-apple-darwin}"
output_directory="${2:-dist}"

script_directory="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repository_root="$(cd "$script_directory/../.." && pwd)"
version="$(tr -d '[:space:]' < "$repository_root/version.txt")"
binary="$repository_root/target/$target/release/wireless-stream-deck"
if [[ "$output_directory" != /* ]]; then
    output_directory="$repository_root/$output_directory"
    host_target="$(rustc -vV | sed -n 's/^host: //p')"

    if [[ ! -x "$binary" && "$target" == "$host_target" ]]; then
        binary="$repository_root/target/release/wireless-stream-deck"
    fi
fi

if [[ ! -x "$binary" ]]; then
    echo "release binary not found: $binary" >&2
    exit 1
fi

staging_directory="$(mktemp -d "$output_directory/dmg.XXXXXX")"
app_directory="$staging_directory/Wireless Stream Deck.app"
mkdir -p "$app_directory/Contents/MacOS" "$app_directory/Contents/Resources" "$app_directory/Contents/Library/LaunchAgents"
cp "$binary" "$app_directory/Contents/MacOS/wireless-stream-deck"
cp "$repository_root/packaging/macos/Info.plist" "$app_directory/Contents/Info.plist"
cp "$repository_root/packaging/macos/io.github.moonyxk.WirelessStreamDeck.autostart.plist" "$app_directory/Contents/Library/LaunchAgents/"
cp -R "$repository_root/licenses" "$app_directory/Contents/Resources/licenses"
chmod 755 "$app_directory/Contents/MacOS/wireless-stream-deck"

output="$output_directory/wireless-stream-deck-v${version}-macos-arm64.dmg"
rm -f "$output"
hdiutil create -volname "Wireless Stream Deck" -srcfolder "$staging_directory" -ov -format UDZO "$output"
rm -rf "$staging_directory"

echo "created $output"
