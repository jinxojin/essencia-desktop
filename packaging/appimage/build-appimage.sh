#!/usr/bin/env bash
# ---------------------------------------------------------------------------
# Essencia — AppImage builder (Phase 8, packaging/appimage).
#
# Assembles a classic AppDir and packs it with `appimagetool` into a
# single-file AppImage at:
#   dist/essencia-<version>-linux-<arch>.AppImage
#
# Usage
#   packaging/appimage/build-appimage.sh [--stage-only] [--binary PATH]
#
#   --stage-only   Assemble the AppDir (dist/essencia.AppDir) and stop —
#                  no appimagetool needed (CI smoke check, local inspect).
#   --binary PATH  Use an existing binary instead of building. Defaults to
#                  target/release/essencia when present, otherwise runs
#                  `cargo build --release` (same AWS_LC_SYS_USE_SYSTEM=0
#                  convention as CI and README.md).
#
# Environment overrides
#   VERSION        Release version (default: package.version in Cargo.toml).
#   DIST_DIR       Output directory (default: <repo>/dist).
#   APPIMAGETOOL   Path to appimagetool (default: `appimagetool` on PATH;
#                  get it from https://github.com/AppImage/appimagetool).
#                  When absent, use --stage-only to inspect the AppDir only.
#
# The AppDir mirrors the release tarball staging (release.yml): binary +
# desktop entry + icon, plus the license files. The desktop entry keeps
# `Exec=essencia`; the classic AppImage runtime starts AppRun, which execs
# usr/bin/essencia (second launches focus the running instance over the
# single-instance IPC socket, ADR-0007). No AppStream metainfo is bundled:
# io.essencia.Essencia ids live in packaging/flatpak/ and describe the
# Flatpak build, not this AppImage.
# ---------------------------------------------------------------------------
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

usage() {
  printf 'Usage: %s [--stage-only] [--binary PATH]\n' "${BASH_SOURCE[0]}"
}

STAGE_ONLY=0
BINARY=""
VERSION="${VERSION:-}"
DIST_DIR="${DIST_DIR:-$ROOT/dist}"
APPIMAGETOOL_BIN="${APPIMAGETOOL:-appimagetool}"

while [ $# -gt 0 ]; do
  case "$1" in
    --stage-only) STAGE_ONLY=1 ;;
    --binary)
      BINARY="${2:-}"
      [ -n "$BINARY" ] || { printf '%s\n' '--binary requires a path' >&2; usage >&2; exit 2; }
      shift
      ;;
    -h|--help) usage; exit 0 ;;
    *) printf 'Unknown option: %s\n' "$1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

if [ -z "$VERSION" ]; then
  VERSION="$(awk -F'"' '/^version =/ { print $2; exit }' "$ROOT/Cargo.toml")"
  [ -n "$VERSION" ] || { printf 'Could not derive version from Cargo.toml\n' >&2; exit 1; }
fi

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64 | aarch64) ;;
  *) printf 'Unsupported architecture: %s\n' "$ARCH" >&2; exit 1 ;;
esac

# Resolve (or build) the release binary.
if [ -z "$BINARY" ]; then
  BINARY="$ROOT/target/release/essencia"
  if [ ! -x "$BINARY" ]; then
    printf 'No release binary found — building with cargo build --release...\n'
    (cd "$ROOT" && AWS_LC_SYS_USE_SYSTEM="${AWS_LC_SYS_USE_SYSTEM:-0}" cargo build --release)
  fi
fi
[ -x "$BINARY" ] || { printf 'Binary not found or not executable: %s\n' "$BINARY" >&2; exit 1; }

# Assemble the AppDir.
APPDIR="$DIST_DIR/essencia.AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin"

cp "$BINARY" "$APPDIR/usr/bin/essencia"
chmod 755 "$APPDIR/usr/bin/essencia"
cp "$ROOT/packaging/linux/essencia.desktop" "$APPDIR/essencia.desktop"
cp "$ROOT/assets/branding/essencia.svg" "$APPDIR/essencia.svg"
ln -s essencia.svg "$APPDIR/.DirIcon"
cp "$ROOT/LICENSE" "$APPDIR/LICENSE"
cp "$ROOT/THIRD_PARTY_NOTICES.md" "$APPDIR/THIRD_PARTY_NOTICES.md"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
# Essencia AppRun — exec the bundled binary. The classic AppImage runtime
# exports APPDIR; readlink keeps this correct for direct invocation too.
here="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")"
exec "${APPDIR:-$here}/usr/bin/essencia" "$@"
EOF
chmod 755 "$APPDIR/AppRun"

# Fail loudly rather than ship a half-assembled AppDir.
for entry in AppRun usr/bin/essencia essencia.desktop essencia.svg .DirIcon LICENSE THIRD_PARTY_NOTICES.md; do
  [ -e "$APPDIR/$entry" ] || { printf 'AppDir missing %s\n' "$entry" >&2; exit 1; }
done

printf 'AppDir assembled: %s\n' "$APPDIR"

if [ "$STAGE_ONLY" -eq 1 ]; then
  printf 'Contents:\n'
  (cd "$APPDIR" && find . -maxdepth 2 -print | sort)
  printf '(--stage-only: appimagetool not invoked)\n'
  exit 0
fi

if ! [ -x "$APPIMAGETOOL_BIN" ] && ! command -v "$APPIMAGETOOL_BIN" >/dev/null 2>&1; then
  printf '%s\n' "appimagetool not found (install it or set APPIMAGETOOL=/path/to/appimagetool)." >&2
  printf '%s\n' 'Tip: run with --stage-only to assemble/inspect the AppDir without packing.' >&2
  exit 1
fi

OUT="$DIST_DIR/essencia-${VERSION}-linux-${ARCH}.AppImage"
rm -f "$OUT"
# ARCH pins the target arch (a cross-packaged x86_64 AppImage stays x86_64 on
# any host), and APPIMAGE_EXTRACT_AND_RUN=1 unpacks the tool's runtime instead
# of mounting it — GitHub's Linux runners have no FUSE, so a plain mount would
# fail there. Same env contract CI (release.yml) relies on.
ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL_BIN" "$APPDIR" "$OUT"
chmod 755 "$OUT"
printf 'Wrote %s (%s)\n' "$OUT" "$(du -h "$OUT" | cut -f1)"
