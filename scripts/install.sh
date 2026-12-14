#!/usr/bin/env sh
set -eu

REPO="mrhjayeed/agy-purge"
BIN_NAME="agy-purge"
INSTALL_DIR="${AGY_PURGE_INSTALL_DIR:-$HOME/.local/bin}"

OS="$(uname -s)"
if [ "$OS" != "Linux" ]; then
  echo "error: agy-purge currently supports Linux only (detected: $OS)" >&2
  exit 1
fi

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64)
    TARGET="x86_64-unknown-linux-gnu"
    ;;
  aarch64|arm64)
    TARGET="aarch64-unknown-linux-gnu"
    ;;
  *)
    echo "error: unsupported Linux architecture: $ARCH" >&2
    exit 1
    ;;
esac

if ! command -v curl >/dev/null 2>&1; then
  echo "error: curl is required to download agy-purge" >&2
  exit 1
fi

VERSION="${AGY_PURGE_VERSION:-}"
if [ -z "$VERSION" ]; then
  # Resolve latest tag via GitHub web redirect (avoids api.github.com 60 req/hr IP rate limits).
  LATEST_URL="$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)"
  case "$LATEST_URL" in
    */releases/tag/*)
      VERSION="${LATEST_URL##*/}"
      ;;
  esac
fi

if [ -z "$VERSION" ]; then
  # Fallback to GitHub REST API if the web redirect could not be resolved.
  VERSION="$(curl -fsSL -H "Accept: application/vnd.github+json" \
    "https://api.github.com/repos/${REPO}/releases/latest" 2>/dev/null \
    | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    | head -n 1 || true)"
fi

if [ -z "$VERSION" ]; then
  echo "error: could not determine latest release tag from GitHub. You can build from source with:" >&2
  echo "  cargo install --git https://github.com/${REPO}" >&2
  exit 1
fi

ARCHIVE="${BIN_NAME}-${VERSION}-${TARGET}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

echo "Downloading ${BIN_NAME} ${VERSION} (${TARGET})..."
curl -fsSL "${BASE_URL}/${ARCHIVE}" -o "${TMP_DIR}/${ARCHIVE}"

curl -fsSL "${BASE_URL}/SHA256SUMS" -o "${TMP_DIR}/SHA256SUMS"
if command -v sha256sum >/dev/null 2>&1; then
  SUM_LINE="$(grep -F " ${ARCHIVE}" "${TMP_DIR}/SHA256SUMS" || true)"
  if [ -z "$SUM_LINE" ]; then
    echo "error: checksum entry for ${ARCHIVE} not found in SHA256SUMS" >&2
    exit 1
  fi
  printf '%s\n' "$SUM_LINE" | (cd "$TMP_DIR" && sha256sum -c - >/dev/null)
  echo "Checksum verified."
fi

tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "$TMP_DIR"
mkdir -p "$INSTALL_DIR"
install -m 755 "${TMP_DIR}/${BIN_NAME}" "${INSTALL_DIR}/${BIN_NAME}"

echo "Installed ${BIN_NAME} to ${INSTALL_DIR}/${BIN_NAME}"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo "Note: add ${INSTALL_DIR} to your PATH:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac
