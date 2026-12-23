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
# Interactive orchestrator for building Linux x64 release packages of
# ritsu-server and ritsu-vis.

set -euo pipefail

# --- Path Resolution ---

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"

# --- Helper Functions ---

usage() {
    cat <<'EOF'
Usage: release-all.sh [OPTIONS]

Interactively build and package Linux x64 releases for ritsu-server and ritsu-vis.

Options:
  --rebuild-image  Force rebuild of the ritsu-vis Docker builder image
  -y, --yes        Pass --yes to individual release scripts
  -h, --help       Show this help message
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

prompt_yes_no_default_yes() {
    local prompt_msg="$1"
    local reply
    read -r -p "${prompt_msg}" reply
    if [[ -z "${reply}" || "${reply}" =~ ^[Yy]$ ]]; then
        return 0
    fi
    return 1
}

# --- Argument Parsing ---

EXTRA_SERVER_ARGS=()
EXTRA_VIS_ARGS=()

while [[ $# -gt 0 ]]; do
    case "$1" in
        --rebuild-image)
            EXTRA_VIS_ARGS+=("--rebuild-image")
            shift
            ;;
        -y|--yes)
            EXTRA_SERVER_ARGS+=("--yes")
            EXTRA_VIS_ARGS+=("--yes")
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Error: Unknown option '$1'." >&2
            usage >&2
            exit 1
            ;;
    esac
done

# --- Interactive Configuration ---

cd "${ROOT_DIR}"

SERVER_DEFAULT_VER="$(read_cargo_version "${ROOT_DIR}/ritsu-server-rs/Cargo.toml")"
VIS_DEFAULT_VER="$(read_cargo_version "${ROOT_DIR}/ritsu-vis-rs/src-tauri/Cargo.toml")"

echo "=================================================="
echo " Ritsu Scheduler Release System (Linux x64)"
echo "=================================================="

echo ""
echo ">> Configure [ritsu-server] Release:"
RELEASE_SERVER=false
SERVER_VERSION=""
if prompt_yes_no_default_yes "Do you want to release ritsu-server? (Y/n) [Default: Y]: "; then
    RELEASE_SERVER=true
    read -r -p "Enter ritsu-server version [Default: ${SERVER_DEFAULT_VER}]: " INPUT_SERVER_VER
    SERVER_VERSION="${INPUT_SERVER_VER:-${SERVER_DEFAULT_VER}}"
fi

echo ""
echo ">> Configure [ritsu-vis] Release:"
RELEASE_VIS=false
VIS_VERSION=""
if prompt_yes_no_default_yes "Do you want to release ritsu-vis (Visualizer)? (Y/n) [Default: Y]: "; then
    RELEASE_VIS=true
    read -r -p "Enter ritsu-vis version [Default: ${VIS_DEFAULT_VER}]: " INPUT_VIS_VER
    VIS_VERSION="${INPUT_VIS_VER:-${VIS_DEFAULT_VER}}"
fi

# --- Package Execution ---

echo ""
echo "--------------------------------------------------"
if [[ "${RELEASE_SERVER}" == true ]]; then
    echo "[1/2] Processing [ritsu-server] release (Version: ${SERVER_VERSION})..."
    "${SCRIPT_DIR}/release-server.sh" --version "${SERVER_VERSION}" ${EXTRA_SERVER_ARGS[@]+"${EXTRA_SERVER_ARGS[@]}"}
else
    echo "[1/2] Skipped [ritsu-server] release."
fi

echo "--------------------------------------------------"
if [[ "${RELEASE_VIS}" == true ]]; then
    echo "[2/2] Processing [ritsu-vis] release (Version: ${VIS_VERSION})..."
    "${SCRIPT_DIR}/release-vis.sh" --version "${VIS_VERSION}" ${EXTRA_VIS_ARGS[@]+"${EXTRA_VIS_ARGS[@]}"}
else
    echo "[2/2] Skipped [ritsu-vis] release."
fi

echo ""
echo "=================================================="
echo " All requested packaging processes completed!"
echo " Output directory: ${ROOT_DIR}/utils/release-pkg"
echo "=================================================="
