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
# Builds the ritsu-vis Linux x64 AppImage inside an isolated Ubuntu 24.04 Docker
# container and packages it into both an extracted directory and a .tar.gz archive.

set -euo pipefail

# --- Path & Constant Definitions ---

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"
IMAGE_NAME="ritsu-linux-vis-builder:ubuntu24.04"
DOCKERFILE_PATH="${SCRIPT_DIR}/Dockerfile.linux-vis"

# --- Helper Functions ---

usage() {
    cat <<'EOF'
Usage: release-vis.sh [OPTIONS] [VERSION]

Build and package ritsu-vis (Visualizer) AppImage for Linux x64 using Docker (Ubuntu 24.04).

Options:
  -v, --version <VER>  Specify package version (defaults to Cargo.toml version)
  --rebuild-image      Force rebuild of the Docker builder image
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

# Extract the top-level "version" field from a JSON config file.
read_json_version() {
    local json_file="$1"
    awk -F'"' '/"version"[[:space:]]*:/ { print $4; exit }' "${json_file}"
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
REBUILD_IMAGE=false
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
        --rebuild-image)
            REBUILD_IMAGE=true
            shift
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

require_command docker
require_command tar

if ! docker info >/dev/null 2>&1; then
    cat >&2 <<'EOF'
Error: Cannot connect to the Docker daemon.
Please ensure the Docker service is running and your user has permission to access it
(e.g., sudo systemctl start docker, or add your user to the 'docker' group).
EOF
    exit 1
fi

CARGO_VERSION="$(read_cargo_version "${ROOT_DIR}/ritsu-vis-rs/src-tauri/Cargo.toml")"
TAURI_VERSION="$(read_json_version "${ROOT_DIR}/ritsu-vis-rs/src-tauri/tauri.conf.json")"
NPM_VERSION="$(read_json_version "${ROOT_DIR}/ritsu-vis-rs/package.json")"

if [[ -z "${CARGO_VERSION}" ]]; then
    echo "Error: Failed to determine version from ritsu-vis-rs/src-tauri/Cargo.toml." >&2
    exit 1
fi

if [[ -z "${VERSION}" ]]; then
    echo "--------------------------------------------------"
    echo " Ritsu Visualizer Release Builder (linux-x64)"
    echo "--------------------------------------------------"
    read -r -p "Enter ritsu-vis version [Default: ${CARGO_VERSION}]: " INPUT_VER
    if [[ -z "${INPUT_VER}" ]]; then
        VERSION="${CARGO_VERSION}"
    else
        VERSION="${INPUT_VER}"
    fi
fi

if [[ "${VERSION}" != "${CARGO_VERSION}" || "${VERSION}" != "${TAURI_VERSION}" || "${VERSION}" != "${NPM_VERSION}" ]]; then
    cat >&2 <<EOF
Warning: Version mismatch detected.
  Target package version:                ${VERSION}
  ritsu-vis-rs/src-tauri/Cargo.toml:        ${CARGO_VERSION}
  ritsu-vis-rs/src-tauri/tauri.conf.json:   ${TAURI_VERSION}
  ritsu-vis-rs/package.json:                ${NPM_VERSION}
EOF
    if [[ "${AUTO_YES}" != true ]]; then
        read -r -p "Continue anyway? [y/N]: " CONFIRM
        if [[ ! "${CONFIRM}" =~ ^[Yy]$ ]]; then
            echo "Aborted by user." >&2
            exit 1
        fi
    fi
fi

# --- Docker Image Preparation ---

PKG_NAME="ritsu-vis-${VERSION}-linux-x64"
RELEASE_DIR="${ROOT_DIR}/utils/release-pkg"
OUTPUT_DIR="${RELEASE_DIR}/${PKG_NAME}"
ARCHIVE_PATH="${RELEASE_DIR}/${PKG_NAME}.tar.gz"

echo ""
echo "[1/5] Checking Docker builder image (${IMAGE_NAME})..."
if [[ "${REBUILD_IMAGE}" == true ]] || ! docker image inspect "${IMAGE_NAME}" >/dev/null 2>&1; then
    echo "Building Docker image from ${DOCKERFILE_PATH}..."
    docker build -f "${DOCKERFILE_PATH}" -t "${IMAGE_NAME}" "${SCRIPT_DIR}"
else
    echo "Using existing Docker image (${IMAGE_NAME}). Use --rebuild-image to refresh."
fi

# --- Isolated Container Build ---

echo "[2/5] Cleaning up output directory and archive..."
rm -rf "${OUTPUT_DIR}" "${ARCHIVE_PATH}"
mkdir -p "${OUTPUT_DIR}"

echo "[3/5] Building ritsu-vis AppImage inside Ubuntu 24.04 container..."
HOST_UID="$(id -u)"
HOST_GID="$(id -g)"

# Copy only source files from the read-only mount so host target/ and node_modules/ remain untouched.
docker run --rm \
    -v "${ROOT_DIR}:/src:ro" \
    -v "${OUTPUT_DIR}:/out" \
    -v "ritsu-release-cargo-registry:/usr/local/cargo/registry" \
    -v "ritsu-release-cargo-git:/usr/local/cargo/git" \
    -v "ritsu-release-target:/cache/target" \
    -v "ritsu-release-npm-cache:/cache/npm" \
    -v "ritsu-release-tauri-cache:/root/.cache/tauri" \
    -e "HOST_UID=${HOST_UID}" \
    -e "HOST_GID=${HOST_GID}" \
    "${IMAGE_NAME}" \
    bash -ceu '
        rm -rf /work && mkdir -p /work
        tar -C /src \
            --exclude="./target" \
            --exclude="./ritsu-vis-rs/node_modules" \
            --exclude="./ritsu-vis-rs/dist" \
            --exclude="./ritsu-vis-rs/src-tauri/target" \
            --exclude="./.git" \
            --exclude="./.agent-memory" \
            --exclude="./_tmp" \
            --exclude="./utils/release-pkg" \
            --exclude="./demo" \
            -cf - . | tar -C /work -xf -

        cd /work/ritsu-vis-rs
        npm ci
        npm run tauri build -- --bundles appimage

        mapfile -t appimages < <(find "${CARGO_TARGET_DIR}/release/bundle/appimage" -maxdepth 1 -type f -name "*.AppImage")
        if [[ "${#appimages[@]}" -ne 1 ]]; then
            echo "Error: Expected exactly 1 AppImage artifact, found ${#appimages[@]}." >&2
            exit 1
        fi

        cp "${appimages[0]}" /out/ritsu-vis.AppImage
        chmod 755 /out/ritsu-vis.AppImage
        chown "${HOST_UID}:${HOST_GID}" /out/ritsu-vis.AppImage
    '

if [[ ! -f "${OUTPUT_DIR}/ritsu-vis.AppImage" ]]; then
    echo "Error: Expected AppImage was not created at '${OUTPUT_DIR}/ritsu-vis.AppImage'." >&2
    exit 1
fi

# --- Package Assembly & Compression ---

echo "[4/5] Collecting build artifacts..."
cp "${ROOT_DIR}/LICENSE" "${OUTPUT_DIR}/LICENSE.txt"
cp "${ROOT_DIR}/ritsu-vis-rs/readme-release.txt" "${OUTPUT_DIR}/README.txt"
mkdir -p "${OUTPUT_DIR}/samples"
cp "${ROOT_DIR}/ritsu-vis-rs/src-tauri/fixtures/logs/server_normal.log" "${OUTPUT_DIR}/samples/"
cp "${ROOT_DIR}/ritsu-vis-rs/src-tauri/fixtures/logs/server_failsafe_consecutive_faults.log" "${OUTPUT_DIR}/samples/"

echo "[5/5] Creating .tar.gz archive..."
tar -czf "${ARCHIVE_PATH}" -C "${RELEASE_DIR}" "${PKG_NAME}"

echo ""
echo "ritsu-vis packaging completed successfully."
echo "Directory: ${OUTPUT_DIR}"
echo "Archive:   ${ARCHIVE_PATH}"
