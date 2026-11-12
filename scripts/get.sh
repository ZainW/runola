#!/usr/bin/env bash
# Installs the latest Runola release, for people who don't build it themselves. This is the
# script a website points at:
#   curl -fsSL https://runola.wania.app/install.sh | bash
#
# macOS (Apple silicon, 14.6 or later): Runola.app into ~/Applications (DEST=… to change).
# Linux (x86_64): the app, runola-cli, a desktop entry and an icon into ~/.local (PREFIX=… to
# change).
# Checks the download against the SHA-256 in the release's manifest. Nothing is built here: to
# install from a checkout, run scripts/install.sh in it.
set -euo pipefail

REPO="ZainW/runola"
# RUNOLA_RELEASE=… installs from another place that serves latest.json, such as a mirror.
BASE="${RUNOLA_RELEASE:-https://runola.wania.app/releases}"

# Everything runs from one function, so a download that is cut short runs nothing.
main() {
    local key
    case "$(uname -s)-$(uname -m)" in
        Darwin-arm64) key="macos-aarch64" ;;
        Linux-x86_64) key="linux-x86_64" ;;
        Linux-aarch64 | Linux-arm64) key="linux-aarch64" ;;
        *) echo "No Runola build for $(uname -s) $(uname -m). Build it from source: https://github.com/$REPO" >&2; exit 1 ;;
    esac

    local work
    work="$(mktemp -d)"
    trap "[[ -d '$work/image' ]] && hdiutil detach -quiet '$work/image' 2>/dev/null; rm -rf '$work'" EXIT

    if ! curl -fsSL "$BASE/latest.json" -o "$work/latest.json"; then
        echo "Couldn't fetch the latest Runola release from $BASE." >&2
        echo "If none has been published yet, build it from source: https://github.com/$REPO" >&2
        exit 1
    fi
    # The manifest is flat enough to read without jq: "<key>": { "url": "…", "sha256": "…" }
    local flat entry url sum version
    flat="$(tr -d '\n ' <"$work/latest.json")"
    entry="$(grep -o "\"$key\":{[^}]*}" <<<"$flat" || true)"
    url="$(sed -n 's/.*"url":"\([^"]*\)".*/\1/p' <<<"$entry")"
    sum="$(sed -n 's/.*"sha256":"\([^"]*\)".*/\1/p' <<<"$entry")"
    version="$(sed -n 's/.*"version":"\([^"]*\)".*/\1/p' <<<"$flat")"
    if [[ -z "$url" || -z "$sum" ]]; then
        echo "Runola $version has no $key build. Build it from source: https://github.com/$REPO" >&2
        exit 1
    fi

    echo "Downloading Runola $version ($key)…"
    # A disk image on a Mac, a tarball on Linux.
    local download="$work/${url##*/}"
    curl -fsSL "$url" -o "$download"
    local got
    if command -v sha256sum >/dev/null; then
        got="$(sha256sum "$download" | cut -d' ' -f1)"
    else
        got="$(shasum -a 256 "$download" | cut -d' ' -f1)"
    fi
    [[ "$got" == "$sum" ]] || { echo "Checksum mismatch; not installing." >&2; exit 1; }
    if [[ "$download" == *.dmg ]]; then
        hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/image" "$download"
        ditto "$work/image/Runola.app" "$work/Runola.app"
        hdiutil detach -quiet "$work/image"
    else
        tar -xzf "$download" -C "$work"
    fi

    if [[ "$key" == macos-* ]]; then
        local dest="${DEST:-$HOME/Applications}"
        mkdir -p "$dest"
        pkill -x Runola 2>/dev/null || true
        rm -rf "$dest/Runola.app"
        ditto "$work/Runola.app" "$dest/Runola.app"
        echo "Installed $dest/Runola.app"
        # Recording what the computer plays needs the system audio tap that came with 14.6.
        local os
        os="$(sw_vers -productVersion)"
        if [[ "$(printf '%s\n' 14.6 "$os" | sort -V | head -1)" != "14.6" ]]; then
            echo "This Mac runs macOS $os: Runola needs 14.6 or later to record the other side of a call."
        fi
        open "$dest/Runola.app"
    else
        local prefix="${PREFIX:-$HOME/.local}"
        mkdir -p "$prefix"
        # Removed first: a program that is running can be replaced but not written over.
        rm -f "$prefix/bin/runola" "$prefix/bin/runola-cli"
        cp -R "$work/runola-$key/." "$prefix/"
        command -v update-desktop-database >/dev/null && update-desktop-database "$prefix/share/applications" || true
        echo "Installed $prefix/bin/runola"
        local missing
        missing="$(ldd "$prefix/bin/runola" 2>/dev/null | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p' | tr '\n' ' ')"
        if [[ -n "$missing" ]]; then
            echo "It won't start until these are installed: $missing"
            echo "They come with your distribution's PipeWire and Opus packages."
        fi
        pgrep -x runola >/dev/null && echo "Runola is running: quit it and start it again to use this version."
        case ":$PATH:" in
            *":$prefix/bin:"*) ;;
            *) echo "Add $prefix/bin to your PATH so 'runola --toggle' works from a key binding." ;;
        esac
    fi
}

main "$@"
