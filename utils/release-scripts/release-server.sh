#!/usr/bin/env bash
# Copyright 2026 Naoyuki Kawano
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.
# ==============================================================================
#
# Builds a statically linked Linux x64 ritsu-server binary (musl) and packages it
# into both an extracted directory and a .tar.gz archive under utils/release-pkg.

set -euo pipefail

# --- Path Resolution ---

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"
TARGET_TRIPLE="x86_64-unknown-linux-musl"

# --- Helper Functions ---

usage() {
    cat <<'EOF'
Usage: release-server.sh [OPTIONS] [VERSION]

Build and package ritsu-server for Linux x64 (musl static binary).

Options:
  -v, --version <VER>  Specify package version (defaults to Cargo.toml version)
  -y, --yes            Proceed without interactive confirmation on mismatch
  -h, --help           Show this help message
EOF
}

# Extract the version field from the [package] section of a Cargo.toml file.
read_cargo_version() {
    local cargo_toml="$1"
    awk '
        /^\[package\]/ { in_pkg = 1; next }
        /^\[/ { in_pkg = 0 }
        in_pkg && /^[[:space:]]*version[[:space:]]*=/ {
            line = $0
            sub(/^[^"]*"/, "", line)
            sub(/".*$/, "", line)
            print line
            exit
        }
    ' "${cargo_toml}"
}

require_command() {
    local cmd="$1"
    if ! command -v "${cmd}" >/dev/null 2>&1; then
        echo "Error: Required command '${cmd}' was not found in PATH." >&2
        exit 1
    fi
}

# --- Argument Parsing ---

VERSION=""
AUTO_YES=false

while [[ $# -gt 0 ]]; do
    case "$1" in
        -v|--version)
            if [[ $# -lt 2 || -z "${2}" ]]; then
                echo "Error: --version requires a value." >&2
                usage >&2
                exit 1
            fi
            VERSION="$2"
            shift 2
            ;;
        -y|--yes)
            AUTO_YES=true
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        -*)
            echo "Error: Unknown option '$1'." >&2
            usage >&2
            exit 1
            ;;
        *)
            if [[ -n "${VERSION}" ]]; then
                echo "Error: Unexpected positional argument '$1'." >&2
                usage >&2
                exit 1
            fi
            VERSION="$1"
            shift
            ;;
    esac
done

# --- Environment & Version Validation ---

cd "${ROOT_DIR}"

require_command cargo
require_command rustup
require_command tar

if ! rustup target list --installed | grep -qx "${TARGET_TRIPLE}"; then
    cat >&2 <<EOF
Error: Rust target '${TARGET_TRIPLE}' is not installed.
Please install it once by running:
  rustup target add ${TARGET_TRIPLE}
EOF
    exit 1
fi

CARGO_VERSION="$(read_cargo_version "${ROOT_DIR}/ritsu-server-rs/Cargo.toml")"
if [[ -z "${CARGO_VERSION}" ]]; then
    echo "Error: Failed to determine version from ritsu-server-rs/Cargo.toml." >&2
    exit 1
fi

if [[ -z "${VERSION}" ]]; then
    echo "--------------------------------------------------"
    echo " Ritsu Server Release Builder (linux-x64)"
    echo "--------------------------------------------------"
    read -r -p "Enter ritsu-server version [Default: ${CARGO_VERSION}]: " INPUT_VER
    if [[ -z "${INPUT_VER}" ]]; then
        VERSION="${CARGO_VERSION}"
    else
        VERSION="${INPUT_VER}"
    fi
fi

if [[ "${VERSION}" != "${CARGO_VERSION}" ]]; then
    echo "Warning: Specified version (${VERSION}) differs from ritsu-server-rs/Cargo.toml (${CARGO_VERSION})." >&2
    if [[ "${AUTO_YES}" != true ]]; then
        read -r -p "Continue anyway? [y/N]: " CONFIRM
        if [[ ! "${CONFIRM}" =~ ^[Yy]$ ]]; then
            echo "Aborted by user." >&2
            exit 1
        fi
    fi
fi

# --- Package Build & Assembly ---

PKG_NAME="ritsu-server-${VERSION}-linux-x64"
RELEASE_DIR="${ROOT_DIR}/utils/release-pkg"
OUTPUT_DIR="${RELEASE_DIR}/${PKG_NAME}"
ARCHIVE_PATH="${RELEASE_DIR}/${PKG_NAME}.tar.gz"

echo ""
echo "[1/4] Cleaning up output directory and archive..."
rm -rf "${OUTPUT_DIR}" "${ARCHIVE_PATH}"
mkdir -p "${OUTPUT_DIR}"

echo "[2/4] Building ritsu-server static binary (${TARGET_TRIPLE})..."
cargo build --release --target "${TARGET_TRIPLE}" -p ritsu-server

BINARY_SRC="${ROOT_DIR}/target/${TARGET_TRIPLE}/release/ritsu-server"
if [[ ! -f "${BINARY_SRC}" ]]; then
    echo "Error: Expected binary not found at '${BINARY_SRC}'." >&2
    exit 1
fi

echo "[3/4] Collecting build artifacts..."
cp "${BINARY_SRC}" "${OUTPUT_DIR}/ritsu-server"
chmod 755 "${OUTPUT_DIR}/ritsu-server"
cp "${ROOT_DIR}/ritsu-server-rs/config.toml" "${OUTPUT_DIR}/config.toml"
cp "${ROOT_DIR}/LICENSE" "${OUTPUT_DIR}/LICENSE.txt"
cp "${ROOT_DIR}/ritsu-server-rs/readme-release.txt" "${OUTPUT_DIR}/README.txt"

echo "[4/4] Creating .tar.gz archive..."
tar -czf "${ARCHIVE_PATH}" -C "${RELEASE_DIR}" "${PKG_NAME}"

echo ""
echo "ritsu-server packaging completed successfully."
echo "Directory: ${OUTPUT_DIR}"
echo "Archive:   ${ARCHIVE_PATH}"
