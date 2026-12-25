#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PKGBUILD_PATH="${SCRIPT_DIR}/PKGBUILD"
SRCINFO_PATH="${SCRIPT_DIR}/.SRCINFO"

usage() {
  cat <<'EOF'
Usage:
  packaging/aur/update-pkgbuild.sh --version <ver> (--sha256 <hex> | --checksums-file <SHA256SUMS>) [--pkgrel <n>]

Options:
  --version <ver>            Release version without leading 'v' (e.g. 0.1.0)
  --sha256 <hex>             64-character lowercase SHA-256 hex digest for the Linux x86_64 tarball
  --checksums-file <path>    Path to GitHub Release SHA256SUMS file
  --pkgrel <n>               AUR package release number (positive integer, default: 1)
  -h, --help                 Show this help text
EOF
}

VERSION=""
SHA256=""
CHECKSUMS_FILE=""
PKGREL="1"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      [[ $# -ge 2 ]] || { echo "Error: --version requires a value" >&2; exit 1; }
      VERSION="${2#v}"
      shift 2
      ;;
    --sha256)
      [[ $# -ge 2 ]] || { echo "Error: --sha256 requires a value" >&2; exit 1; }
      SHA256="$2"
      shift 2
      ;;
    --checksums-file)
      [[ $# -ge 2 ]] || { echo "Error: --checksums-file requires a value" >&2; exit 1; }
      CHECKSUMS_FILE="$2"
      shift 2
      ;;
    --pkgrel)
      [[ $# -ge 2 ]] || { echo "Error: --pkgrel requires a value" >&2; exit 1; }
      PKGREL="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Error: unknown argument: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ -z "${VERSION}" ]]; then
  echo "Error: --version is required" >&2
  usage >&2
  exit 1
fi

if [[ ! "${VERSION}" =~ ^[0-9A-Za-z._+-]+$ ]]; then
  echo "Error: invalid version string: ${VERSION}" >&2
  exit 1
fi

if [[ -n "${SHA256}" && -n "${CHECKSUMS_FILE}" ]]; then
  echo "Error: pass either --sha256 or --checksums-file, not both" >&2
  exit 1
fi

if [[ -z "${SHA256}" && -z "${CHECKSUMS_FILE}" ]]; then
  echo "Error: one of --sha256 or --checksums-file is required" >&2
  usage >&2
  exit 1
fi

if [[ ! "${PKGREL}" =~ ^[1-9][0-9]*$ ]]; then
  echo "Error: --pkgrel must be a positive integer (got: ${PKGREL})" >&2
  exit 1
fi

if [[ -n "${CHECKSUMS_FILE}" ]]; then
  if [[ ! -f "${CHECKSUMS_FILE}" ]]; then
    echo "Error: checksums file not found: ${CHECKSUMS_FILE}" >&2
    exit 1
  fi
  ARCHIVE_NAME="essencia-${VERSION}-linux-x86_64.tar.gz"
  SHA256="$(awk -v target="${ARCHIVE_NAME}" '
    NF >= 2 {
      name = $2
      sub(/^\*/, "", name)
      if (name == target) {
        print $1
        found = 1
        exit 0
      }
    }
    END {
      if (!found) exit 1
    }
  ' "${CHECKSUMS_FILE}")" || {
    echo "Error: could not find entry for ${ARCHIVE_NAME} in ${CHECKSUMS_FILE}" >&2
    exit 1
  }
fi

if [[ ! "${SHA256}" =~ ^[0-9a-f]{64}$ ]]; then
  echo "Error: SHA-256 must be exactly 64 lowercase hex characters (got: ${SHA256})" >&2
  exit 1
fi

if [[ ! -f "${PKGBUILD_PATH}" ]]; then
  echo "Error: PKGBUILD not found at ${PKGBUILD_PATH}" >&2
  exit 1
fi

sed -i \
  -e "s/^pkgver=.*/pkgver=${VERSION}/" \
  -e "s/^pkgrel=.*/pkgrel=${PKGREL}/" \
  -e "s/^sha256sums=('.*')/sha256sums=('${SHA256}')/" \
  "${PKGBUILD_PATH}"

echo "Updated ${PKGBUILD_PATH}: pkgver=${VERSION} pkgrel=${PKGREL} sha256=${SHA256}"

if command -v makepkg >/dev/null 2>&1; then
  (cd "${SCRIPT_DIR}" && makepkg --printsrcinfo > "${SRCINFO_PATH}")
  echo "Regenerated ${SRCINFO_PATH}"
else
  echo "Warning: makepkg not found; skipped regenerating ${SRCINFO_PATH}" >&2
fi
