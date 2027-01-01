#!/usr/bin/env bash
# Installs rsmpv for the current user (binary, icon and desktop entry).
#
# Usage:
#   ./install.sh                 # installs the rsmpv binary next to this script
#   ./install.sh /path/to/rsmpv  # installs a specific binary
#
# Environment:
#   PREFIX   install prefix (default: ~/.local)
#   REPO     GitHub repo used to fetch desktop assets when missing locally
#            (default: theajmalrazaq/rsmpv)
set -euo pipefail

REPO="${REPO:-theajmalrazaq/rsmpv}"
PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="$PREFIX/bin"
APP_DIR="$PREFIX/share/applications"
ICON_DIR="$PREFIX/share/icons/hicolor/scalable/apps"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_SRC="${1:-}"

if [ -z "$BIN_SRC" ]; then
    if [ -x "$SCRIPT_DIR/rsmpv" ]; then
        BIN_SRC="$SCRIPT_DIR/rsmpv"
    elif [ -x "$SCRIPT_DIR/target/release/rsmpv" ]; then
        BIN_SRC="$SCRIPT_DIR/target/release/rsmpv"
    else
        echo "error: rsmpv binary not found next to this script." >&2
        echo "       run from an extracted release package or pass the binary path." >&2
        exit 1
    fi
fi

if [ ! -f "$BIN_SRC" ]; then
    echo "error: $BIN_SRC does not exist" >&2
    exit 1
fi

echo "Installing rsmpv ($BIN_SRC) to $BIN_DIR ..."
mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -m 0755 "$BIN_SRC" "$BIN_DIR/rsmpv"

# Desktop entry + icon: use bundled copies when present, otherwise fetch from GitHub.
DESKTOP_SRC=""
ICON_SRC=""
if [ -f "$SCRIPT_DIR/packaging/rsmpv.desktop" ]; then
    DESKTOP_SRC="$SCRIPT_DIR/packaging/rsmpv.desktop"
fi
if [ -f "$SCRIPT_DIR/packaging/rsmpv.svg" ]; then
    ICON_SRC="$SCRIPT_DIR/packaging/rsmpv.svg"
fi

fetch() {
    # $1 = repo relative path, $2 = destination
    local url="https://raw.githubusercontent.com/$REPO/main/$1"
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$url" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$2" "$url"
    else
        return 1
    fi
}

if [ -n "$DESKTOP_SRC" ]; then
    sed "s|^Exec=rsmpv|Exec=$BIN_DIR/rsmpv|" "$DESKTOP_SRC" > "$APP_DIR/rsmpv.desktop"
else
    if fetch "packaging/rsmpv.desktop" "$APP_DIR/rsmpv.desktop"; then
        sed -i "s|^Exec=rsmpv|Exec=$BIN_DIR/rsmpv|" "$APP_DIR/rsmpv.desktop"
    else
        echo "warning: could not install desktop entry (no network)" >&2
    fi
fi

if [ -n "$ICON_SRC" ]; then
    install -m 0644 "$ICON_SRC" "$ICON_DIR/rsmpv.svg"
else
    fetch "packaging/rsmpv.svg" "$ICON_DIR/rsmpv.svg" 2>/dev/null || \
        echo "warning: could not install icon (no network)" >&2
fi

# Refresh desktop caches (best effort).
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true

echo "Installed:"
echo "  binary:         $BIN_DIR/rsmpv"
echo "  desktop entry:  $APP_DIR/rsmpv.desktop"
echo "  icon:           $ICON_DIR/rsmpv.svg"
case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *)
        echo
        echo "note: $BIN_DIR is not in your PATH. Add it with:"
        echo "  export PATH=\"$BIN_DIR:\$PATH\""
        ;;
esac
