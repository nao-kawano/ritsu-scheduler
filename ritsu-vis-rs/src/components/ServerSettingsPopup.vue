// Copyright 2026 Naoyuki Kawano
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
// =============================================================================

<!-- ========================================================================== -->
<!-- Script Section                                                             -->
<!-- ========================================================================== -->
<script setup lang="ts">
// -----------------------------------------------------------------------------
// Imports

import { ref, computed, watch, onMounted } from 'vue';
import { useConfig } from '../composables/useConfig';
import {
  DEFAULT_TRANSPORT_ADDR,
  DEFAULT_TRANSPORT_PORT,
  DEFAULT_TRANSPORT_UDS_PATH,
  LOG_LEVELS,
  TRANSPORT_TYPES,
  UDS_PATH_MAX_LEN,
  getLogLevelPriority,
} from '../types/config';
import type { ServerConfig, TransportConfig, TransportType } from '../types/config';

// -----------------------------------------------------------------------------
// Global State & Composables

const { activeConfig, updateServerConfig, closeServerSettings } = useConfig();

// -----------------------------------------------------------------------------
// Props & Emits

// (none)

// -----------------------------------------------------------------------------
// Types & Interfaces

/**
 * Flat local draft preserving both IPv4 and UDS transport inputs across type switches.
 */
interface TransportDraft {
  type: TransportType;
  addr: string;
  port: number;
  path: string;
}

/**
 * Local working draft of ServerConfig with a flat transport form state.
 */
type ServerConfigDraft = Omit<ServerConfig, 'transport'> & {
  transport: TransportDraft;
};

// -----------------------------------------------------------------------------
// Constants & Layout

/**
 * Strictly matches IPv4 dotted-decimal octets (0-255 without leading zeros).
 * NOTE: Mirrors Rust std::net::Ipv4Addr::from_str validation rules in ritsu-config-rs.
 */
const IPV4_REGEX =
  /^((25[0-5]|2[0-4]\d|1\d\d|[1-9]\d|\d)\.){3}(25[0-5]|2[0-4]\d|1\d\d|[1-9]\d|\d)$/;

const PORT_MIN = 1;
const PORT_MAX = 65535;
const PRIVILEGED_PORT_MAX = 1023;
const TIMEOUT_MS_MIN = 0;
const TIMEOUT_MS_MAX = 4294967295; // u32::MAX

const UTF8_ENCODER = new TextEncoder();

// -----------------------------------------------------------------------------
// Local State & Computed

// --- Dialog Management ---

const dialogRef = ref<HTMLDialogElement | null>(null);

// --- Edit State ---

/**
 * Working draft of the server configuration to protect SSOT until Apply is pressed.
 */
const initialTransport = activeConfig.value.server_config.transport;

const draft = ref<ServerConfigDraft>({
  ...activeConfig.value.server_config,
  transport: {
    type: initialTransport.type,
    addr: initialTransport.type === 'uds' ? DEFAULT_TRANSPORT_ADDR : initialTransport.addr,
    port: initialTransport.type === 'uds' ? DEFAULT_TRANSPORT_PORT : initialTransport.port,
    path: initialTransport.type === 'uds' ? initialTransport.path : DEFAULT_TRANSPORT_UDS_PATH,
  },
});

const isUds = computed(() => draft.value.transport.type === 'uds');

/**
 * Whether file logging is enabled based on directory input.
 */
const isFileLogEnabled = computed(() => draft.value.log_file_dir.trim() !== '');

// --- Validation ---

const isAddrValid = computed(() => isValidIpv4(draft.value.transport.addr.trim()));

const isPortValid = computed(() => isValidPort(draft.value.transport.port));

const isUdsPathValid = computed(() => isValidUdsPath(draft.value.transport.path.trim()));

const isTransportValid = computed(() =>
  isUds.value ? isUdsPathValid.value : isAddrValid.value && isPortValid.value
);

const isStartupTimeoutValid = computed(() => isValidTimeoutMs(draft.value.startup_timeout_ms));

const isShutdownTimeoutValid = computed(() => isValidTimeoutMs(draft.value.shutdown_timeout_ms));

const isFormValid = computed(
  () =>
    isTransportValid.value &&
    isStartupTimeoutValid.value &&
    isShutdownTimeoutValid.value
);

// --- Hints with Fixed Height Reservation (Layout Immobility) ---

const hintTransportType = computed(() => {
  if (isUds.value) {
    return '* Unix/Linux STREAM socket only';
  }
  return '';
});

const hintAddr = computed(() => {
  if (!isAddrValid.value) {
    return 'Enter a valid IPv4 address (e.g. 127.0.0.1)';
  }
  return '';
});

const hintPort = computed(() => {
  if (!isPortValid.value) {
    return 'Enter an integer between 1 and 65535';
  }
  if (draft.value.transport.port <= PRIVILEGED_PORT_MAX) {
    return '* Ports 1–1023 may require elevated privileges';
  }
  return '';
});

const hintUdsPath = computed(() => {
  return formatUdsPathHint(draft.value.transport.path.trim(), isUdsPathValid.value);
});

const hintStartupTimeout = computed(() => {
  return formatTimeoutHint(draft.value.startup_timeout_ms, isStartupTimeoutValid.value);
});

const hintShutdownTimeout = computed(() => {
  return formatTimeoutHint(draft.value.shutdown_timeout_ms, isShutdownTimeoutValid.value);
});

const hintStats = computed(() => {
  const stats = draft.value.stats_interval_cycle;
  if (typeof stats !== 'number' || isNaN(stats) || stats <= 0) {
    return '(= Disabled: Statistics log output is disabled)';
  }
  const cycleTimeMs = activeConfig.value.server_config.cycle_time_ms;
  return `(= ${formatDuration(stats * cycleTimeMs)})`;
});

const hintConsoleLevel = computed(() => {
  if (isFileLogEnabled.value && draft.value.log_file_level !== 'trace') {
    return `* Limited to file log level (${draft.value.log_file_level}) or lower`;
  }
  return '';
});

const hintLogDir = computed(() => {
  if (!isFileLogEnabled.value) {
    return '(= Disabled: No directory specified)';
  }
  return '';
});

const hintFileLevel = computed(() => {
  if (!isFileLogEnabled.value) {
    return 'Disabled because log directory is not specified';
  }
  return '';
});

// -----------------------------------------------------------------------------
// Methods & Logic

// --- Validation ---

/**
 * Validates whether the given string is a canonical IPv4 dotted-decimal address.
 */
const isValidIpv4 = (addr: string): boolean => {
  return IPV4_REGEX.test(addr);
};

/**
 * Validates whether the given value is an integer port within [PORT_MIN, PORT_MAX].
 */
const isValidPort = (port: unknown): port is number => {
  return typeof port === 'number' && Number.isInteger(port) && port >= PORT_MIN && port <= PORT_MAX;
};

/**
 * Validates whether the given trimmed string satisfies UDS socket path rules.
 * NOTE: Mirrors `TransportConfig::validate` UDS rules in `ritsu-config-rs/src/config.rs`.
 */
const isValidUdsPath = (trimmedPath: string): boolean => {
  return (
    trimmedPath !== '' &&
    !trimmedPath.includes('\0') &&
    getUtf8ByteLength(trimmedPath) <= UDS_PATH_MAX_LEN
  );
};

/**
 * Validates whether the given value is an integer timeout in milliseconds within [TIMEOUT_MS_MIN, TIMEOUT_MS_MAX].
 */
const isValidTimeoutMs = (timeoutMs: unknown): timeoutMs is number => {
  return (
    typeof timeoutMs === 'number' &&
    Number.isInteger(timeoutMs) &&
    timeoutMs >= TIMEOUT_MS_MIN &&
    timeoutMs <= TIMEOUT_MS_MAX
  );
};

// --- Formatting ---

/**
 * Formats a duration in milliseconds to a human-readable string.
 */
const formatDuration = (totalMs: number): string => {
  if (totalMs < 1000) {
    return `${totalMs} ms`;
  } else if (totalMs < 60000) {
    const sec = (totalMs / 1000).toFixed(1);
    return `${sec} sec`;
  } else {
    const min = (totalMs / 60000).toFixed(1);
    return `${min} min`;
  }
};

/**
 * Formats the hint text for the UDS socket path field.
 */
const formatUdsPathHint = (trimmedPath: string, isValid: boolean): string => {
  if (isValid) {
    return '* Relative paths resolve from config.toml dir';
  }
  if (trimmedPath === '') {
    return 'Enter a Unix domain socket path';
  }
  if (trimmedPath.includes('\0')) {
    return 'Socket path must not contain NUL bytes';
  }
  const byteLen = getUtf8ByteLength(trimmedPath);
  return `Must be <= ${UDS_PATH_MAX_LEN} UTF-8 bytes (got ${byteLen} bytes)`;
};

/**
 * Formats the hint text for a lifecycle timeout field.
 */
const formatTimeoutHint = (timeoutMs: unknown, isValid: boolean): string => {
  if (!isValid || typeof timeoutMs !== 'number') {
    return `Enter an integer between ${TIMEOUT_MS_MIN} and ${TIMEOUT_MS_MAX}`;
  }
  if (timeoutMs === 0) {
    return '(= Disabled)';
  }
  const cycleTimeMs = activeConfig.value.server_config.cycle_time_ms;
  if (timeoutMs < cycleTimeMs) {
    return `(= ${formatDuration(timeoutMs)}; checked at ${cycleTimeMs} ms cycles)`;
  }
  return `(= ${formatDuration(timeoutMs)})`;
};

// --- Helpers ---

/**
 * Determines whether a console log level option should be disabled.
 */
const isConsoleLevelDisabled = (level: string): boolean => {
  if (!isFileLogEnabled.value) return false;
  const filePriority = getLogLevelPriority(draft.value.log_file_level);
  const targetPriority = getLogLevelPriority(level);
  return filePriority !== -1 && targetPriority > filePriority;
};

/**
 * Returns the UTF-8 byte length of the given string.
 */
const getUtf8ByteLength = (value: string): number => {
  return UTF8_ENCODER.encode(value).length;
};

// -----------------------------------------------------------------------------
// Event Handlers

const onCancel = () => {
  closeServerSettings();
};

const onApply = () => {
  if (!isFormValid.value) return;

  let stats = draft.value.stats_interval_cycle;
  if (typeof stats !== 'number' || isNaN(stats) || stats < 0) {
    stats = 0;
  }

  const transport: TransportConfig =
    draft.value.transport.type === 'uds'
      ? {
        type: 'uds',
        path: draft.value.transport.path.trim(),
      }
      : {
        type: draft.value.transport.type,
        addr: draft.value.transport.addr.trim(),
        port: draft.value.transport.port,
      };

  updateServerConfig({
    startup_timeout_ms: draft.value.startup_timeout_ms,
    shutdown_timeout_ms: draft.value.shutdown_timeout_ms,
    stats_interval_cycle: stats,
    log_level: draft.value.log_level,
    log_file_dir: draft.value.log_file_dir.trim(),
    log_file_level: draft.value.log_file_level,
    transport,
  });
  closeServerSettings();
};

// -----------------------------------------------------------------------------
// Watchers & Reactive Triggers

// Automatically clamp console log level when file log level is reduced
watch(
  () => [draft.value.log_file_dir, draft.value.log_file_level],
  () => {
    if (!isFileLogEnabled.value) return;
    const filePriority = getLogLevelPriority(draft.value.log_file_level);
    const consolePriority = getLogLevelPriority(draft.value.log_level);
    if (filePriority !== -1 && consolePriority > filePriority) {
      draft.value.log_level = draft.value.log_file_level;
    }
  }
);

// -----------------------------------------------------------------------------
// Lifecycle Hooks & Observers

onMounted(() => {
  dialogRef.value?.showModal();
});

// -----------------------------------------------------------------------------
// Expose & Exports

// (none)
</script>

<!-- ========================================================================== -->
<!-- Template Section                                                           -->
<!-- ========================================================================== -->
<template>
  <dialog ref="dialogRef" class="popup-dialog" @click.self="onCancel" @close="onCancel">
    <div class="dialog-content">
      <h3>Server Settings</h3>
      <form @submit.prevent="onApply">
        <div class="dialog-body">
          <div class="dialog-section-header">Transport</div>

          <div class="form-group">
            <label class="rt-input-label">Type</label>
            <div class="input-wrapper">
              <select v-model="draft.transport.type" class="rt-input">
                <option v-for="t in TRANSPORT_TYPES" :key="t" :value="t">
                  {{ t.toUpperCase() }}
                </option>
              </select>
              <div class="field-hint">{{ hintTransportType }}</div>
            </div>
          </div>

          <template v-if="!isUds">
            <div class="form-group">
              <label class="rt-input-label">Address</label>
              <div class="input-wrapper">
                <input type="text" v-model="draft.transport.addr" placeholder="e.g. 127.0.0.1" class="rt-input"
                  :class="{ 'is-invalid': !isAddrValid }" />
                <div class="field-hint" :class="{ 'is-error': !isAddrValid }">{{ hintAddr }}</div>
              </div>
            </div>

            <div class="form-group">
              <label class="rt-input-label">Port</label>
              <div class="input-wrapper">
                <input type="number" v-model.number="draft.transport.port" min="1" max="65535" step="1" required
                  class="rt-input" :class="{ 'is-invalid': !isPortValid }" />
                <div class="field-hint" :class="{ 'is-error': !isPortValid }">{{ hintPort }}</div>
              </div>
            </div>
          </template>

          <template v-else>
            <div class="form-group">
              <label class="rt-input-label">Socket Path</label>
              <div class="input-wrapper">
                <input type="text" v-model="draft.transport.path" placeholder="e.g. /tmp/ritsu.sock" class="rt-input"
                  :class="{ 'is-invalid': !isUdsPathValid }" />
                <div class="field-hint" :class="{ 'is-error': !isUdsPathValid }">{{ hintUdsPath }}</div>
              </div>
            </div>
          </template>

          <div class="dialog-section-header">Fail-Safe</div>

          <div class="form-group">
            <label class="rt-input-label">Startup timeout (ms)</label>
            <div class="input-wrapper">
              <input type="number" v-model.number="draft.startup_timeout_ms" min="0" max="4294967295" step="1" required
                class="rt-input" :class="{ 'is-invalid': !isStartupTimeoutValid }" />
              <div class="field-hint" :class="{ 'is-error': !isStartupTimeoutValid }">{{ hintStartupTimeout }}</div>
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">Shutdown timeout (ms)</label>
            <div class="input-wrapper">
              <input type="number" v-model.number="draft.shutdown_timeout_ms" min="0" max="4294967295" step="1" required
                class="rt-input" :class="{ 'is-invalid': !isShutdownTimeoutValid }" />
              <div class="field-hint" :class="{ 'is-error': !isShutdownTimeoutValid }">{{ hintShutdownTimeout }}</div>
            </div>
          </div>

          <div class="dialog-section-header">Logging &amp; Statistics</div>

          <div class="form-group">
            <label class="rt-input-label">Stats cycle</label>
            <div class="input-wrapper">
              <input type="number" v-model.number="draft.stats_interval_cycle" min="0" required class="rt-input" />
              <div class="field-hint">{{ hintStats }}</div>
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">Console level</label>
            <div class="input-wrapper">
              <select v-model="draft.log_level" class="rt-input">
                <option v-for="lvl in LOG_LEVELS" :key="lvl" :value="lvl" :disabled="isConsoleLevelDisabled(lvl)">
                  {{ lvl }}
                </option>
              </select>
              <div class="field-hint">{{ hintConsoleLevel }}</div>
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">Log directory</label>
            <div class="input-wrapper">
              <input type="text" v-model="draft.log_file_dir" placeholder="e.g. ./logs" class="rt-input" />
              <div class="field-hint">{{ hintLogDir }}</div>
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">File level</label>
            <div class="input-wrapper">
              <select v-model="draft.log_file_level" :disabled="!isFileLogEnabled" class="rt-input">
                <option v-for="lvl in LOG_LEVELS" :key="lvl" :value="lvl">
                  {{ lvl }}
                </option>
              </select>
              <div class="field-hint">{{ hintFileLevel }}</div>
            </div>
          </div>
        </div>

        <div class="dialog-actions">
          <button type="button" class="rt-btn rt-btn-secondary" @click="onCancel">Cancel</button>
          <button type="submit" class="rt-btn rt-btn-primary" :disabled="!isFormValid">Apply</button>
        </div>
      </form>
    </div>
  </dialog>
</template>

<!-- ========================================================================== -->
<!-- Style Section                                                              -->
<!-- ========================================================================== -->
<style scoped>
/* -----------------------------------------------------------------------------
 * Layout & Containers
 * ----------------------------------------------------------------------------- */

.dialog-content {
  width: 512px;
}

.dialog-body {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.form-group {
  display: grid;
  grid-template-columns: 156px 1fr;
  align-items: start;
  gap: 12px;
  padding-left: 12px;
}

.form-group .rt-input-label {
  padding-top: 7px;
}

.input-wrapper {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.field-hint {
  min-height: 15px;
  font-size: var(--rt-font-xs);
  line-height: 15px;
  color: var(--rt-color-text-dim);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* -----------------------------------------------------------------------------
 * Components & Elements
 * ----------------------------------------------------------------------------- */

/* (none) */

/* -----------------------------------------------------------------------------
 * Overlays & Tooltips
 * ----------------------------------------------------------------------------- */

/* (none) */

/* -----------------------------------------------------------------------------
 * States & Modifiers
 * ----------------------------------------------------------------------------- */

.field-hint.is-error {
  color: var(--rt-color-error);
}
</style>
