#!/usr/bin/env bash
# ---------------------------------------------------------------------------
# Essencia — macOS .app bundle packager (packaging/macos).
#
# Assembles Essencia.app from a prebuilt binary, renders essencia.icns from
# assets/branding/essencia.svg on macOS, applies an ad-hoc codesign signature
# on macOS, and archives the bundle + license files into:
#   <out-dir>/essencia-<version>-macos-arm64.tar.gz
#
# Usage:
#   packaging/macos/build-macos-bundle.sh --version <ver> --binary <path> [--out-dir <dir>]
#
# Options:
#   --version <ver>   Release version (default: package.version in Cargo.toml)
#   --binary <path>   Path to compiled `essencia` executable
#                     (default: <repo>/target/release/essencia)
#   --out-dir <dir>   Output directory (default: dist)
# ---------------------------------------------------------------------------
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
TEMPLATE="$SCRIPT_DIR/Info.plist.template"
SVG="$ROOT/assets/branding/essencia.svg"

usage() {
  printf 'Usage: %s [--version <ver>] [--binary <path>] [--out-dir <dir>]\n' "${BASH_SOURCE[0]}"
}

VERSION=""
BINARY=""
OUT_DIR="dist"

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      VERSION="${2:-}"
      [ -n "$VERSION" ] || { printf '%s\n' '--version requires a value' >&2; usage >&2; exit 2; }
      shift
      ;;
    --binary)
      BINARY="${2:-}"
      [ -n "$BINARY" ] || { printf '%s\n' '--binary requires a path' >&2; usage >&2; exit 2; }
      shift
      ;;
    --out-dir)
      OUT_DIR="${2:-}"
      [ -n "$OUT_DIR" ] || { printf '%s\n' '--out-dir requires a directory' >&2; usage >&2; exit 2; }
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'Unknown option: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

if [ -z "$VERSION" ]; then
  VERSION="$(awk -F'"' '/^version =/ { print $2; exit }' "$ROOT/Cargo.toml")"
  [ -n "$VERSION" ] || { printf '%s\n' 'Could not derive version from Cargo.toml' >&2; exit 1; }
fi

# Guard against XML/sed metacharacters in the substituted version string.
case "$VERSION" in
  *[!A-Za-z0-9._+-]*)
    printf 'Invalid version string: %s\n' "$VERSION" >&2
    exit 2
    ;;
esac

if [ -z "$BINARY" ]; then
  BINARY="$ROOT/target/release/essencia"
fi

[ -f "$BINARY" ] || { printf 'Binary not found: %s\n' "$BINARY" >&2; exit 1; }
[ -x "$BINARY" ] || { printf 'Binary is not executable: %s\n' "$BINARY" >&2; exit 1; }
[ -f "$TEMPLATE" ] || { printf 'Template not found: %s\n' "$TEMPLATE" >&2; exit 1; }
[ -f "$ROOT/LICENSE" ] || { printf 'LICENSE not found: %s\n' "$ROOT/LICENSE" >&2; exit 1; }
[ -f "$ROOT/THIRD_PARTY_NOTICES.md" ] || { printf 'THIRD_PARTY_NOTICES.md not found: %s\n' "$ROOT/THIRD_PARTY_NOTICES.md" >&2; exit 1; }

UNAME_S="$(uname -s)"
IS_MACOS=0
if [ "$UNAME_S" = "Darwin" ]; then
  IS_MACOS=1
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

mkdir -p "$OUT_DIR"
OUT_DIR_ABS="$(cd "$OUT_DIR" && pwd)"

STAGE_ROOT="$TMP_DIR/stage"
APP="$STAGE_ROOT/Essencia.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BINARY" "$APP/Contents/MacOS/essencia"
chmod 755 "$APP/Contents/MacOS/essencia"

# Substitute ${VERSION} cleanly into Info.plist.
sed "s|\${VERSION}|${VERSION}|g" "$TEMPLATE" > "$APP/Contents/Info.plist"
if grep -qF '${VERSION}' "$APP/Contents/Info.plist"; then
  printf '%s\n' 'Failed to substitute ${VERSION} in Info.plist' >&2
  exit 1
fi

# Generate essencia.icns on macOS (fail loudly if it cannot be produced).
if [ "$IS_MACOS" -eq 1 ]; then
  [ -f "$SVG" ] || { printf 'Brand icon SVG not found: %s\n' "$SVG" >&2; exit 1; }
  command -v sips >/dev/null 2>&1 || { printf '%s\n' 'sips is required on macOS to build essencia.icns' >&2; exit 1; }
  command -v iconutil >/dev/null 2>&1 || { printf '%s\n' 'iconutil is required on macOS to build essencia.icns' >&2; exit 1; }

  BASE_PNG="$TMP_DIR/essencia-1024.png"
  if command -v rsvg-convert >/dev/null 2>&1; then
    rsvg-convert -w 1024 -h 1024 "$SVG" -o "$BASE_PNG"
  elif command -v qlmanage >/dev/null 2>&1; then
    QL_OUT="$TMP_DIR/ql"
    mkdir -p "$QL_OUT"
    qlmanage -t -s 1024 -o "$QL_OUT" "$SVG" >/dev/null 2>&1 || {
      printf '%s\n' 'qlmanage failed to rasterize essencia.svg' >&2
      exit 1
    }
    QL_PNG="$QL_OUT/$(basename "$SVG").png"
    [ -s "$QL_PNG" ] || { printf 'qlmanage did not produce %s\n' "$QL_PNG" >&2; exit 1; }
    cp "$QL_PNG" "$BASE_PNG"
  else
    printf '%s\n' 'Cannot generate essencia.icns: install librsvg (rsvg-convert) or ensure qlmanage is available.' >&2
    exit 1
  fi

  [ -s "$BASE_PNG" ] || { printf '%s\n' 'Rasterized icon PNG is missing or empty' >&2; exit 1; }

  ICONSET="$TMP_DIR/essencia.iconset"
  mkdir -p "$ICONSET"
  for spec in \
    "16:icon_16x16.png" \
    "32:icon_16x16@2x.png" \
    "32:icon_32x32.png" \
    "64:icon_32x32@2x.png" \
    "128:icon_128x128.png" \
    "256:icon_128x128@2x.png" \
    "256:icon_256x256.png" \
    "512:icon_256x256@2x.png" \
    "512:icon_512x512.png" \
    "1024:icon_512x512@2x.png"; do
    size="${spec%%:*}"
    name="${spec#*:}"
    sips -z "$size" "$size" "$BASE_PNG" --out "$ICONSET/$name" >/dev/null
  done

  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/essencia.icns"
  [ -s "$APP/Contents/Resources/essencia.icns" ] || {
    printf '%s\n' 'iconutil failed to produce a non-empty essencia.icns' >&2
    exit 1
  }

  # Ad-hoc signature so macOS Gatekeeper / TCC permissions treat the bundle consistently.
  codesign --force --deep --sign - "$APP"
else
  printf 'Note: non-macOS host (%s) — skipping essencia.icns generation and ad-hoc codesign (dry-run only).\n' "$UNAME_S"
fi

cp "$ROOT/LICENSE" "$STAGE_ROOT/LICENSE"
cp "$ROOT/THIRD_PARTY_NOTICES.md" "$STAGE_ROOT/THIRD_PARTY_NOTICES.md"

ARCHIVE_NAME="essencia-${VERSION}-macos-arm64.tar.gz"
ARCHIVE_PATH="$OUT_DIR_ABS/$ARCHIVE_NAME"
rm -f "$ARCHIVE_PATH"

# COPYFILE_DISABLE prevents macOS tar from inserting AppleDouble ._* metadata entries.
COPYFILE_DISABLE=1 tar -czf "$ARCHIVE_PATH" -C "$STAGE_ROOT" \
  Essencia.app \
  LICENSE \
  THIRD_PARTY_NOTICES.md

# Verify required entries exist inside the tarball.
LIST="$(tar -tzf "$ARCHIVE_PATH")"
REQUIRED_ENTRIES=(
  "Essencia.app/Contents/Info.plist"
  "Essencia.app/Contents/MacOS/essencia"
  "LICENSE"
  "THIRD_PARTY_NOTICES.md"
)
if [ "$IS_MACOS" -eq 1 ]; then
  REQUIRED_ENTRIES+=("Essencia.app/Contents/Resources/essencia.icns")
fi

for entry in "${REQUIRED_ENTRIES[@]}"; do
  printf '%s\n' "$LIST" | grep -qxF "$entry" || {
    printf "Missing '%s' in %s\n" "$entry" "$ARCHIVE_NAME" >&2
    exit 1
  }
done

printf 'Wrote %s (%s)\n' "$ARCHIVE_PATH" "$(du -h "$ARCHIVE_PATH" | cut -f1)"
