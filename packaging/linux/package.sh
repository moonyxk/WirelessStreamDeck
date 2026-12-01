#!/usr/bin/env bash
set -euo pipefail

format="${1:-}"
target="${2:-}"
output_directory="${3:-dist}"

if [[ -z "$format" || -z "$target" ]]; then
    echo "usage: package.sh <deb|rpm|appimage|flatpak|tar-gz> <rust-target> [output-directory]" >&2
    exit 2
fi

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

mkdir -p "$output_directory"

case "$target" in
    x86_64-unknown-linux-gnu)
        package_arch="x86_64"
        deb_arch="amd64"
        appimage_arch="x86_64"
        ;;
    aarch64-unknown-linux-gnu)
        package_arch="arm64"
        deb_arch="arm64"
        appimage_arch="aarch64"
        ;;
    armv7-unknown-linux-gnueabihf)
        package_arch="armhf"
        deb_arch="armhf"
        appimage_arch="armhf"
        ;;
    *)
        echo "unsupported Linux target: $target" >&2
        exit 2
        ;;
esac

case "$format" in
    deb)
        output="$output_directory/wireless-stream-deck_${version}_${deb_arch}.deb"
        variant=()
        strip=()
        if [[ "$target" == "armv7-unknown-linux-gnueabihf" ]]; then
            variant=(--variant pi-armv7)
            strip=(--no-strip)
        elif [[ "$target" == "aarch64-unknown-linux-gnu" ]]; then
            variant=(--variant pi)
        fi
        cargo deb \
            --package wsd-app \
            --target "$target" \
            --no-build \
            --output "$output" \
            "${variant[@]}" \
            "${strip[@]}"
        ;;
    rpm)
        output="$output_directory/wireless-stream-deck-${version}-1.${package_arch}.rpm"
        cargo generate-rpm --package crates/wsd-app --target "$target" --output "$output"
        ;;
    appimage)
        if [[ "$package_arch" != "x86_64" ]]; then
            echo "AppImage packaging is currently only configured for x86_64" >&2
            exit 2
        fi
        app_dir="$(mktemp -d "$output_directory/AppDir.XXXXXX")"
        mkdir -p "$app_dir/usr/bin" "$app_dir/usr/share/applications" "$app_dir/usr/share/icons/hicolor/scalable/apps" "$app_dir/usr/share/mime/packages"
        cp "$binary" "$app_dir/usr/bin/wireless-stream-deck"
        cp "$repository_root/packaging/linux/wireless-stream-deck.desktop" "$app_dir/usr/share/applications/"
        cp "$repository_root/packaging/linux/io.github.moonyxk.WirelessStreamDeck.mime.xml" "$app_dir/usr/share/mime/packages/"
        cp "$repository_root/assets/icon.svg" "$app_dir/usr/share/icons/hicolor/scalable/apps/io.github.moonyxk.WirelessStreamDeck.svg"
        cp -R "$repository_root/licenses" "$app_dir/usr/share/licenses"
        cp "$repository_root/assets/icon.svg" "$app_dir/io.github.moonyxk.WirelessStreamDeck.svg"
        cp "$app_dir/usr/share/applications/wireless-stream-deck.desktop" "$app_dir/"
        ln -s usr/share/icons/hicolor/scalable/apps/io.github.moonyxk.WirelessStreamDeck.svg "$app_dir/.DirIcon"
        cat > "$app_dir/AppRun" <<'APP_RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/wireless-stream-deck" "$@"
APP_RUN
        chmod 755 "$app_dir/AppRun"
        output="$output_directory/wireless-stream-deck-${version}-${appimage_arch}.AppImage"
        appimagetool_command="${APPIMAGETOOL:-appimagetool}"
        ARCH="$appimage_arch" APPIMAGE_EXTRACT_AND_RUN=1 "$appimagetool_command" "$app_dir" "$output"
        rm -rf "$app_dir"
        ;;
    flatpak)
        if [[ "$package_arch" != "x86_64" ]]; then
            echo "Flatpak packaging is currently only configured for x86_64" >&2
            exit 2
        fi
        source_directory="$repository_root/packaging/linux/flatpak-source"
        build_directory="$output_directory/flatpak-build"
        repository="$output_directory/flatpak-repo"
        mkdir -p "$source_directory"
        cp "$binary" "$source_directory/wireless-stream-deck"
        flatpak-builder \
            --user \
            --force-clean \
            --install-deps-from=flathub \
            --repo="$repository" \
            "$build_directory" \
            "$repository_root/packaging/linux/io.github.moonyxk.WirelessStreamDeck.yml"
        output="$output_directory/wireless-stream-deck-${version}-linux-${package_arch}.flatpak"
        flatpak build-bundle "$repository" "$output" io.github.moonyxk.WirelessStreamDeck
        rm -rf "$build_directory" "$repository" "$source_directory"
        ;;
    tar-gz)
        package_directory="wireless-stream-deck-v${version}-${target}"
        staging_directory="$(mktemp -d "$output_directory/tar.XXXXXX")"
        package_directory_path="$staging_directory/$package_directory"
        mkdir -p "$package_directory_path"
        cp "$binary" "$package_directory_path/wireless-stream-deck"
        printf '%s\n' "wireless-stream-deck-portable-v1" > "$package_directory_path/wireless-stream-deck-portable.txt"
        cp "$repository_root/README.md" "$repository_root/LICENSE-MIT" "$repository_root/LICENSE-APACHE" "$package_directory_path/"
        cp -R "$repository_root/licenses" "$package_directory_path/"
        cp "$repository_root/packaging/linux/70-streamdeck.rules" "$package_directory_path/"
        output="$output_directory/wireless-stream-deck-v${version}-${target}.tar.gz"
        tar -C "$staging_directory" -czf "$output" "$package_directory"
        rm -rf "$staging_directory"
        ;;
    *)
        echo "unsupported Linux package format: $format" >&2
        exit 2
        ;;
esac

echo "created $output"
