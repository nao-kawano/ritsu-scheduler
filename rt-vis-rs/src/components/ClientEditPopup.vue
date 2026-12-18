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

import { ref, computed, onMounted } from "vue";
import { useConfig } from "../composables/useConfig";
import type { ClientConfig } from "../types/config";

// -----------------------------------------------------------------------------
// Global State & Composables

const { selectedClientWrap, updateClient, deleteClient, closeClientEdit } = useConfig();

// -----------------------------------------------------------------------------
// Props & Emits

// (none)

// -----------------------------------------------------------------------------
// Types & Interfaces

// (none)

// -----------------------------------------------------------------------------
// Constants & Layout

const MAX_CONSECUTIVE_FAULTS_MIN = 0;
const MAX_CONSECUTIVE_FAULTS_MAX = 255; // u8::MAX
const UDP_SAFE_FAULTS_MIN = 4;

// -----------------------------------------------------------------------------
// Local State & Computed

// --- Dialog Management ---

const dialogRef = ref<HTMLDialogElement | null>(null);

// --- Edit State ---

// isConfirmingDelete: Toggle for the 2-step deletion confirmation
const isConfirmingDelete = ref(false);

/**
 * draft: Working copy of the configuration to avoid mutating the "Source of Truth"
 * prematurely. All edits happen on this local buffer.
 */
const draft = ref<ClientConfig | null>(null);

/**
 * dependsStr: Human-readable comma-separated string for dependency IDs.
 * Separated from the numeric array for easier user editing.
 */
const dependsStr = ref("");

// Initialize local buffer from the global selection on mount
if (selectedClientWrap.value) {
  draft.value = JSON.parse(JSON.stringify(selectedClientWrap.value.data));
  dependsStr.value = draft.value?.depends.join(", ") || "";
}

// --- Validation ---

const isMaxFaultsValid = computed(
  () => draft.value !== null && isValidMaxFaults(draft.value.max_consecutive_faults)
);

const isFormValid = computed(() => isMaxFaultsValid.value);

// --- Hints with Fixed Height Reservation (Layout Immobility) ---

const hintMaxFaults = computed(() => {
  if (!draft.value) {
    return "";
  }
  if (!isMaxFaultsValid.value) {
    return `Enter an integer between ${MAX_CONSECUTIVE_FAULTS_MIN} and ${MAX_CONSECUTIVE_FAULTS_MAX}`;
  }
  const val = draft.value.max_consecutive_faults;
  if (val === 0) {
    return "(= Disabled)";
  }
  if (val < UDP_SAFE_FAULTS_MIN) {
    return "* Under 4 may trigger on a single UDP packet loss";
  }
  return "";
});

// -----------------------------------------------------------------------------
// Methods & Logic

/**
 * Validates whether the given value is an integer fault threshold within [MAX_CONSECUTIVE_FAULTS_MIN, MAX_CONSECUTIVE_FAULTS_MAX].
 */
const isValidMaxFaults = (val: unknown): val is number => {
  return (
    typeof val === "number" &&
    Number.isInteger(val) &&
    val >= MAX_CONSECUTIVE_FAULTS_MIN &&
    val <= MAX_CONSECUTIVE_FAULTS_MAX
  );
};

// -----------------------------------------------------------------------------
// Event Handlers

// --- Action Handlers ---

/**
 * Close the dialog without saving any changes.
 * This simply resets the global selection state.
 */
const onCancel = () => {
  closeClientEdit();
};

/**
 * Validate and commit changes to the global state.
 * Includes parsing the dependency string back to a numeric array.
 */
const onApply = () => {
  if (!draft.value || !selectedClientWrap.value || !isFormValid.value) return;

  // Convert "10, 20" string format back to [10, 20] array.
  // We ignore non-numeric entries to maintain data integrity.
  const parsedDepends = dependsStr.value
    .split(",")
    .map((s) => parseInt(s.trim()))
    .filter((n) => !isNaN(n));

  const updatedData: ClientConfig = {
    ...draft.value,
    depends: parsedDepends,
  };

  /**
   * Attempt to update the SSOT (Global State).
   * If the domain-level validation fails (e.g., CID conflict), it returns false
   * and we keep the dialog open so the user can correct the error.
   */
  const success = updateClient(selectedClientWrap.value.configId, updatedData);
  if (success) {
    closeClientEdit();
  }
};

/**
 * Perform a 2-step deletion for safety.
 * First click enters 'confirming' state, second click executes deletion.
 */
const onDelete = () => {
  if (!selectedClientWrap.value) return;

  if (!isConfirmingDelete.value) {
    isConfirmingDelete.value = true;
    return;
  }

  deleteClient(selectedClientWrap.value.configId);
  closeClientEdit();
};

const resetDeleteConfirm = () => {
  isConfirmingDelete.value = false;
};

// -----------------------------------------------------------------------------
// Watchers & Reactive Triggers

// (none)

// -----------------------------------------------------------------------------
// Lifecycle Hooks & Observers

onMounted(() => {
  /**
   * Use the native showModal() to enable browser-level focus trapping
   * and the ::backdrop overlay for a professional modal experience.
   */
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
  <!-- Standard dialog with @click.self for background clicking and @close for native ESC key support -->
  <dialog ref="dialogRef" class="popup-dialog" @click.self="onCancel" @close="onCancel">
    <div v-if="draft" class="dialog-content">
      <h3>Edit Client: CID {{ String(draft.client_id).padStart(3, '0') }}</h3>
      <form @submit.prevent="onApply">
        <div class="dialog-body">
          <div class="dialog-section-header">General</div>

          <div class="form-group">
            <label class="rt-input-label">Name</label>
            <div class="input-wrapper">
              <input type="text" v-model="draft.display_name" maxlength="20" autofocus
                @input="draft.display_name = draft.display_name.replace(/[^a-zA-Z0-9_-]/g, '')"
                placeholder="e.g. Camera" class="rt-input" />
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">CID</label>
            <div class="input-wrapper">
              <input type="number" v-model="draft.client_id" min="0" required class="rt-input" />
            </div>
          </div>

          <div class="dialog-section-header">Scheduling</div>

          <div class="form-group">
            <label class="rt-input-label">Start Cycle</label>
            <div class="input-wrapper">
              <input type="number" v-model="draft.start_cycle" min="0" required class="rt-input" />
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">Interval</label>
            <div class="input-wrapper">
              <input type="number" v-model="draft.interval" min="1" required class="rt-input" />
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">Offset</label>
            <div class="input-wrapper">
              <input type="number" v-model="draft.offset" min="0" required class="rt-input" />
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">Duration (ms)</label>
            <div class="input-wrapper">
              <input type="number" v-model="draft.expected_duration_ms" min="0" required class="rt-input" />
            </div>
          </div>

          <div class="form-group">
            <label class="rt-input-label">Depends</label>
            <div class="input-wrapper">
              <input type="text" v-model="dependsStr" placeholder="e.g. 10, 20" class="rt-input" />
            </div>
          </div>

          <div class="dialog-section-header">Fail-Safe</div>

          <div class="form-group">
            <label class="rt-input-label">Max faults</label>
            <div class="input-wrapper">
              <input type="number" v-model.number="draft.max_consecutive_faults" min="0" max="255" step="1" required
                class="rt-input" :class="{ 'is-invalid': !isMaxFaultsValid }" />
              <div class="field-hint" :class="{ 'is-error': !isMaxFaultsValid }">{{ hintMaxFaults }}</div>
            </div>
          </div>
        </div>

        <div class="dialog-actions">
          <button type="button" class="rt-btn rt-btn-danger" :class="{ active: isConfirmingDelete }" @click="onDelete"
            @mouseleave="resetDeleteConfirm">
            {{ isConfirmingDelete ? 'Confirm Delete' : 'Delete' }}
          </button>
          <div style="flex: 1"></div>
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
  width: 496px;
}

.dialog-body {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.form-group {
  display: grid;
  grid-template-columns: 112px 1fr;
  align-items: start;
  gap: 16px;
  padding-left: var(--rt-spacing-m);
}

.form-group .rt-input-label {
  padding-top: 8px;
}

.input-wrapper {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.field-hint {
  min-height: 18px;
  overflow: hidden;
  font-size: var(--rt-font-xs);
  line-height: 18px;
  white-space: nowrap;
  text-overflow: ellipsis;
  color: var(--rt-color-text-dim);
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
