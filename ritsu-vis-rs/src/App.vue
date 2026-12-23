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

import { ref, computed } from "vue";
import { useScrollSync } from "./composables/useScrollSync";
import { useApp } from "./composables/useApp";
import { useConfig } from "./composables/useConfig";
import { useSimulation } from "./composables/useSimulation";
import { useStatsPanel } from "./composables/useStatsPanel";

import TopControl from "./components/TopControl.vue";
import ClientList from "./components/ClientList.vue";
import MetricsLabels from "./components/MetricsLabels.vue";
import ZoomControl from "./components/ZoomControl.vue";
import GlobalError from "./components/GlobalError.vue";
import ServerSettingsPopup from "./components/ServerSettingsPopup.vue";
import ClientEditPopup from "./components/ClientEditPopup.vue";
import StatsPanel from "./components/stats/StatsPanel.vue";

// Mode-specific components
import TimelineViewCreate from "./components/TimelineViewCreate.vue";
import MetricsChartCreate from "./components/MetricsChartCreate.vue";
import TimelineViewAnalyze from "./components/TimelineViewAnalyze.vue";
import MetricsChartAnalyze from "./components/MetricsChartAnalyze.vue";

// -----------------------------------------------------------------------------
// Global State & Composables

const { mode } = useApp();
const { isOpenServerSettings, selectedClientWrap } = useConfig();
const { simulationError } = useSimulation();
const { isOpen: isStatsOpen } = useStatsPanel();

// -----------------------------------------------------------------------------
// Props & Emits

// (none)

// -----------------------------------------------------------------------------
// Types & Interfaces

// (none)

// -----------------------------------------------------------------------------
// Constants & Layout

// (none)

// -----------------------------------------------------------------------------
// Local State & Computed

// --- Theme Management ---

// Theme management based on system preference
const isDark = ref(window.matchMedia('(prefers-color-scheme: dark)').matches);
const themeClass = computed(() => isDark.value ? 'dark' : 'light');

// --- Error Display State ---

// Derived state for common components
const currentErrorMessage = computed(() => {
  if (mode.value === 'Create') return simulationError.value;
  return null;
});

// --- Component Refs & Scroll Sync State ---

// Component Refs to extract actual elements
const clientListRef = ref<InstanceType<typeof ClientList> | null>(null);
const timelineViewRef = ref<any>(null);
const metricsChartRef = ref<any>(null);

// Computed Refs for Scroll Sync (extracting the exposed HTML elements)
const clientListScroll = computed(() => clientListRef.value?.scrollEl || null);
const timelineHeaderScroll = computed(() => timelineViewRef.value?.headerScrollEl || null);
const timelineScroll = computed(() => timelineViewRef.value?.contentScrollEl || null);
const metricsHeaderScroll = computed(() => metricsChartRef.value?.headerScrollEl || null);
const metricsChartScroll = computed(() => metricsChartRef.value?.contentScrollEl || null);

// Initialize Scroll Sync
useScrollSync(
  clientListScroll,
  timelineHeaderScroll,
  timelineScroll,
  metricsHeaderScroll,
  metricsChartScroll
);

// -----------------------------------------------------------------------------
// Methods & Logic

// (none)

// -----------------------------------------------------------------------------
// Event Handlers

/**
 * Scrolls the Analyze timeline viewport to the given timestamp and optional client row.
 */
const onJumpToTime = (timeUs: number, cid?: number) => {
  if (mode.value === 'Analyze' && timelineViewRef.value?.scrollToTime) {
    timelineViewRef.value.scrollToTime(timeUs, cid);
  }
};

// -----------------------------------------------------------------------------
// Watchers & Reactive Triggers

// (none)

// -----------------------------------------------------------------------------
// Lifecycle Hooks & Observers

// Listen for system theme changes
window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', (e) => {
  isDark.value = e.matches;
});

// -----------------------------------------------------------------------------
// Expose & Exports

// (none)
</script>

<!-- ========================================================================== -->
<!-- Template Section                                                           -->
<!-- ========================================================================== -->
<template>
  <div class="app-container" :class="[mode.toLowerCase(), themeClass]">
    <!-- Top Pane -->
    <TopControl />

    <div class="workspace-body" :class="{ 'is-stats-open': isStatsOpen }">
      <div class="workspace-main">
        <div class="timeline-section">
          <!-- Global Floating Error Display -->
          <GlobalError :message="currentErrorMessage" class="floating-error" />

          <!-- Left Pane -->
          <ClientList :key="mode" ref="clientListRef" />

          <!-- Right Pane -->
          <component :is="mode === 'Create' ? TimelineViewCreate : TimelineViewAnalyze" ref="timelineViewRef" />

          <!-- Floating Zoom Control -->
          <ZoomControl class="floating-zoom" />
        </div>

        <!-- Bottom Pane -->
        <footer class="metrics-section">
          <MetricsLabels />
          <component :is="mode === 'Create' ? MetricsChartCreate : MetricsChartAnalyze" ref="metricsChartRef" />
        </footer>
      </div>

      <!-- Right Statistics Inspector Pane -->
      <StatsPanel v-if="isStatsOpen" @jump="onJumpToTime" />
    </div>

    <!-- Edit Popups (Conditional) -->
    <ServerSettingsPopup v-if="isOpenServerSettings" />
    <ClientEditPopup v-if="selectedClientWrap" />
  </div>
</template>

<!-- ========================================================================== -->
<!-- Global Style Section                                                       -->
<!-- ========================================================================== -->
<style>
@import "./assets/styles/light.css";
@import "./assets/styles/dark.css";

/* =========================================
   Global Styles & CSS Variables
   ========================================= */
:root {
  /* Layout Dimensions */
  --top-height: 84px;
  /* Synchronized with MetricsChartCreate/Analyze (header 36 + row 66 * 2 + sb 16 + border 1) */
  --bottom-height: 185px;
  --left-width: 280px;
  --right-width: 360px;
  /* Synchronized with TimelineViewCreate/Analyze (ROW_HEIGHT) and MetricsChartCreate/Analyze (METRICS_HEIGHT / ROW_HEIGHT) */
  --row-height: 66px;
  --header-row-height: 36px;
  --sb-size: 16px;

  /* Design System Tokens (General) */
  --rt-radius-s: 4px;
  --rt-radius-m: 8px;
  --rt-radius-l: 12px;

  --rt-spacing-xs: 4px;
  --rt-spacing-s: 8px;
  --rt-spacing-m: 16px;

  /* Typography Scale (Pixel Grid) */
  --rt-font-xs: 11px;
  --rt-font-s: 12px;
  --rt-font-sm: 13px;
  --rt-font-m: 14px;
  --rt-font-l: 18px;
  --rt-font-brand: 21px;
  --rt-font-mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
}

/* --- Semantic Color Mapping (Binds M3 to RT) --- */
.app-container {
  /* Backgrounds */
  --rt-color-bg: var(--md-sys-color-surface-container-low);
  --rt-color-surface: var(--md-sys-color-surface-container-lowest);
  --rt-color-surface-header: var(--md-sys-color-surface-container-high);
  --rt-color-surface-input: var(--md-sys-color-surface-container-low);
  --rt-color-surface-elevated: var(--md-sys-color-surface-container-highest);

  /* Text */
  --rt-color-text: var(--md-sys-color-on-surface);
  --rt-color-text-dim: var(--md-sys-color-on-surface-variant);

  /* Primary */
  --rt-color-primary: var(--md-sys-color-primary);
  --rt-color-on-primary: var(--md-sys-color-on-primary);
  --rt-color-primary-container: var(--md-sys-color-primary-container);
  --rt-color-on-primary-container: var(--md-sys-color-on-primary-container);

  /* Secondary */
  --rt-color-secondary: var(--md-sys-color-secondary);
  --rt-color-on-secondary: var(--md-sys-color-on-secondary);

  /* Accent (Tertiary in M3) */
  --rt-color-accent: var(--md-sys-color-tertiary);
  --rt-color-on-accent: var(--md-sys-color-on-tertiary);

  /* Feedback */
  --rt-color-error: var(--md-sys-color-error);
  --rt-color-on-error: var(--md-sys-color-on-error);
  --rt-color-error-container: var(--md-sys-color-error-container);
  --rt-color-on-error-container: var(--md-sys-color-on-error-container);

  --rt-color-warning: var(--md-extended-color-warning-color);
  --rt-color-on-warning: var(--md-extended-color-warning-on-color);
  --rt-color-warning-container: var(--md-extended-color-warning-color-container);
  --rt-color-on-warning-container: var(--md-extended-color-warning-on-color-container);

  /* Borders & Grid */
  --rt-color-border: var(--md-sys-color-outline-variant);
  --rt-color-outline: var(--md-sys-color-outline);

  /* Execution Status (Actual Bar Fills & Status Badges) */
  --rt-color-status-normal: var(--md-sys-color-tertiary);
  --rt-color-on-status-normal: var(--md-sys-color-on-tertiary);
  --rt-color-status-overrun: var(--md-sys-color-error);
  --rt-color-on-status-overrun: var(--md-sys-color-on-error);
  --rt-color-status-skip: var(--md-extended-color-warning-color-container);
  --rt-color-on-status-skip: var(--md-extended-color-warning-on-color-container);
  --rt-color-status-incomplete: var(--md-sys-color-outline);
  --rt-color-on-status-incomplete: var(--md-sys-color-surface-container-lowest);

  /* Instant Events (Timeline Diamond Markers & Event Badges) */
  --rt-color-event-ready: var(--md-sys-color-primary);
  --rt-color-on-event-ready: var(--md-sys-color-on-primary);
  --rt-color-event-exit: var(--md-sys-color-outline);
  --rt-color-on-event-exit: var(--md-sys-color-surface-container-lowest);
  --rt-color-event-overrun: var(--md-sys-color-error);
  --rt-color-on-event-overrun: var(--md-sys-color-on-error);
  --rt-color-event-error: var(--md-sys-color-error);
  --rt-color-on-event-error: var(--md-sys-color-on-error);
  --rt-color-event-skip: var(--md-extended-color-warning-color-container);
  --rt-color-on-event-skip: var(--md-extended-color-warning-on-color-container);
  --rt-color-event-late: var(--md-extended-color-warning-color-container);
  --rt-color-on-event-late: var(--md-extended-color-warning-on-color-container);
  --rt-color-event-retransmit: var(--md-sys-color-tertiary);
  --rt-color-on-event-retransmit: var(--md-sys-color-on-tertiary);

  /* Derived Tokens */
  --rt-border-main: 1px solid var(--rt-color-border);
  --rt-dshadow-pop: 3px 3px 3px var(--md-sys-color-outline);
  --rt-bshadow-pop: 3px 3px 3px 0px var(--md-sys-color-outline-variant);
  --rt-bshadow-pop-error: 3px 3px 3px 0px var(--rt-color-error-container);
  --rt-bshadow-focus: 0 0 3px 2px var(--md-sys-color-primary-fixed-dim);
  --rt-bshadow-invalid: 0 0 3px 2px var(--rt-color-error-container);
  --rt-bshadow-tooltip: 0 4px 16px rgba(0, 0, 0, 0.45);
  --rt-grid-major: color-mix(in srgb, var(--rt-color-text) 30%, transparent);
  --rt-grid-minor: color-mix(in srgb, var(--rt-color-text) 10%, transparent);
}

/* -----------------------------------------------------------------------------
 * Layout & Containers
 * ----------------------------------------------------------------------------- */

* {
  box-sizing: border-box;
}

body,
html {
  height: 100%;
  margin: 0;
  padding: 0;
  overflow: hidden;
  overscroll-behavior: none;
  background-color: var(--rt-color-bg);
  font-family: 'Inter', system-ui, -apple-system, sans-serif;
  font-size: var(--rt-font-m);
  color: var(--rt-color-text);
  cursor: default;
  user-select: none;
  -webkit-user-select: none;
}

input,
textarea {
  user-select: text;
  -webkit-user-select: text;
}

/* App-wide Dragging Styles */
body.is-dragging-move {
  cursor: grabbing !important;
}

body.is-dragging-resize {
  cursor: ew-resize !important;
}

/* Prevent cursor jitter and hover effects on other elements during drag */
body.is-dragging-move *,
body.is-dragging-resize * {
  pointer-events: none !important;
  user-select: none !important;
}

/* -----------------------------------------------------------------------------
 * Components & Elements
 * ----------------------------------------------------------------------------- */

/* --- Buttons --- */
.rt-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  height: 32px;
  padding: 0 16px;
  border: 1px solid transparent;
  border-radius: var(--rt-radius-m);
  font-family: inherit;
  font-size: var(--rt-font-sm);
  font-weight: bold;
  cursor: pointer;
  transition: background-color 0.2s, border-color 0.2s, color 0.2s, box-shadow 0.2s, filter 0.2s;
}

.rt-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.rt-btn-primary {
  background: var(--rt-color-primary);
  color: var(--rt-color-on-primary);
}

.rt-btn-primary:not(:disabled):hover {
  box-shadow: 0 2px 8px color-mix(in srgb, var(--rt-color-primary) 40%, transparent);
  filter: brightness(1.1);
}

.rt-btn-secondary {
  border-color: var(--rt-color-border);
  background: var(--rt-color-bg);
  color: var(--rt-color-text);
}

.rt-btn-secondary:not(:disabled):hover {
  border-color: var(--rt-color-primary);
  background: var(--rt-color-surface);
  color: var(--rt-color-primary);
}

.rt-btn-danger {
  border-color: var(--rt-color-error);
  background: transparent;
  color: var(--rt-color-error);
}

.rt-btn-danger:not(:disabled):hover {
  background: var(--rt-color-error-container);
  color: var(--rt-color-on-error-container);
}

.rt-btn-danger.active {
  border-color: var(--rt-color-error);
  background: var(--rt-color-error);
  box-shadow: 0 4px 12px color-mix(in srgb, var(--rt-color-error) 30%, transparent);
  color: var(--rt-color-on-error);
}

.rt-btn-ghost {
  padding: 0 var(--rt-spacing-s);
  border: none;
  background: transparent;
  color: var(--rt-color-text-dim);
}

.rt-btn-ghost:not(:disabled):hover {
  background: var(--rt-color-surface-header);
  color: var(--rt-color-text);
}

.rt-icon-btn {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: 1px solid transparent;
  border-radius: var(--rt-radius-s);
  background: transparent;
  color: var(--rt-color-text-dim);
  cursor: pointer;
  transition: background-color 0.15s, border-color 0.15s, color 0.15s, box-shadow 0.15s;
}

.rt-icon-btn:disabled {
  opacity: 0.35;
  cursor: not-allowed;
}

.rt-icon-btn:not(:disabled):not(.is-active):hover {
  background-color: var(--rt-color-surface-header);
  color: var(--rt-color-text);
}

.rt-icon-btn.is-active {
  background-color: var(--rt-color-primary);
  box-shadow: var(--rt-bshadow-focus);
  color: var(--rt-color-on-primary);
}

/* --- Toggle Switch --- */
.rt-toggle-container {
  display: flex;
  height: 32px;
  padding: 3px;
  border-radius: var(--rt-radius-m);
  background: var(--rt-color-surface-header);
  box-shadow: inset 0 1px 3px rgba(0, 0, 0, 0.1);
}

.rt-toggle-item {
  display: flex;
  align-items: center;
  padding: 0 14px;
  border: none;
  border-radius: calc(var(--rt-radius-m) - 2px);
  background: transparent;
  font-size: var(--rt-font-sm);
  font-weight: 600;
  color: var(--rt-color-text-dim);
  cursor: pointer;
  transition: background-color 0.2s, color 0.2s, box-shadow 0.2s;
}

.rt-toggle-item:hover:not(.active) {
  color: var(--rt-color-text);
}

.rt-toggle-item.active {
  background: var(--rt-color-surface);
  box-shadow: 0 2px 6px rgba(0, 0, 0, 0.15);
  color: var(--rt-color-primary);
}

.rt-toggle-item:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

/* --- Form Inputs --- */
.rt-input {
  height: 32px;
  padding: 0 10px;
  border: 1px solid var(--rt-color-border);
  border-radius: var(--rt-radius-s);
  background: var(--rt-color-surface-input);
  font-family: inherit;
  font-size: var(--rt-font-sm);
  font-weight: 500;
  color: var(--rt-color-text);
  transition: border-color 0.2s, box-shadow 0.2s;
}

/* Explicitly set color-scheme based on our theme class to ensure OS/Browser UI matches */
.app-container.light .rt-input {
  color-scheme: light;
}

/* Explicitly set color-scheme based on our theme class to ensure OS/Browser UI matches */
.app-container.dark .rt-input {
  color-scheme: dark;
}

.rt-input::placeholder {
  color: var(--rt-color-text-dim);
  opacity: 0.6;
}

.rt-input:focus {
  outline: none;
  border-color: var(--rt-color-primary);
  box-shadow: var(--rt-bshadow-focus);
}

.rt-input:invalid,
.rt-input.is-invalid {
  border-color: var(--rt-color-error);
  box-shadow: var(--rt-bshadow-invalid);
}

.rt-input:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.rt-input-group {
  display: flex;
  gap: var(--rt-spacing-s);
  align-items: center;
}

.rt-input-label {
  font-size: var(--rt-font-sm);
  font-weight: 600;
  color: var(--rt-color-text-dim);
}

.rt-input-hint {
  margin-left: var(--rt-spacing-xs);
  font-size: var(--rt-font-xs);
  color: var(--rt-color-text-dim);
}

/* --- Execution Elements (Timeline) --- */
.rt-exec-bar {
  pointer-events: auto;
}

/* Interaction states for interactive scheduling */
.rt-exec-bar.is-editable {
  cursor: grab;
}

.rt-exec-bar.is-readonly {
  opacity: 0.8;
  cursor: default;
  pointer-events: none;
}

.rt-exec-bar-rect {
  fill: var(--rt-color-primary);
  stroke: var(--rt-color-border);
  stroke-width: 1;
  transition: filter 0.2s ease-out;
}

.rt-exec-bar-label {
  fill: var(--rt-color-on-primary);
  font-size: var(--rt-font-xs);
  pointer-events: none;
}

/* Drag handles for duration adjustment */
.rt-exec-handle-duration {
  fill: transparent;
  cursor: ew-resize;
  pointer-events: all;
}

.rt-exec-bar.is-editable:hover .rt-exec-handle-duration {
  fill: rgba(255, 255, 255, 0.2);
}

/* Status: Overrun */
.rt-exec-bar.rt-exec-overrun .rt-exec-bar-rect {
  fill: var(--rt-color-error);
}

.rt-exec-bar.rt-exec-overrun .rt-exec-bar-label {
  fill: var(--rt-color-on-error);
}

/* Status: Skip */
.rt-exec-bar.rt-exec-skip .rt-exec-bar-rect {
  stroke: var(--rt-color-text-dim);
  stroke-width: 2;
  stroke-dasharray: 4 4;
  fill: color-mix(in srgb, var(--rt-color-surface) 20%, transparent);
}

.rt-exec-bar.rt-exec-skip .rt-exec-bar-label {
  fill: var(--rt-color-text-dim);
}

/* Dependency Arrows */
.rt-exec-arrow {
  stroke: var(--rt-color-accent);
  stroke-width: 2;
  fill: none;
  opacity: 1.0;
  transition: stroke-width 0.2s, filter 0.2s ease-out;
}

.rt-exec-arrow.rt-exec-highlight {
  stroke-width: 3;
  opacity: 1;
  filter: drop-shadow(var(--rt-dshadow-pop));
}

/* Interaction: Highlight */
.rt-exec-bar.rt-exec-highlight .rt-exec-bar-rect,
.rt-exec-bar:hover .rt-exec-bar-rect {
  stroke: var(--rt-color-surface);
  stroke-width: 2;
  filter: drop-shadow(var(--rt-dshadow-pop));
}

.rt-exec-bar.rt-exec-skip.rt-exec-highlight .rt-exec-bar-rect,
.rt-exec-bar.rt-exec-skip:hover .rt-exec-bar-rect {
  /* Make fill opaque to block shadow bleed, but keep original dashed stroke color */
  fill: var(--rt-color-surface);
  stroke: var(--rt-color-text-dim);
  stroke-width: 2;
  filter: drop-shadow(var(--rt-dshadow-pop));
}

/* Interaction: Dimmed */
.rt-exec-dimmed {
  opacity: 0.25 !important;
}

/* --- Scrollbar Utility Classes --- */

/* Set fixed size for all scrollbars globally within the app */
::-webkit-scrollbar {
  width: var(--sb-size);
  height: var(--sb-size);
}

::-webkit-scrollbar-track {
  background: var(--rt-color-surface-header);
}

::-webkit-scrollbar-thumb {
  border: 5px solid transparent;
  background: var(--rt-color-outline);
  background-clip: content-box;
  opacity: 0.5;
}

::-webkit-scrollbar-thumb:hover {
  background: var(--rt-color-primary);
  background-clip: content-box;
}

::-webkit-scrollbar-corner {
  background: var(--rt-color-surface-header);
}

/* Utilities to hide scrollbars and remove their gutter space */
.sb-hide-all::-webkit-scrollbar {
  display: none;
}

.sb-hide-h::-webkit-scrollbar {
  height: 0;
}

.sb-hide-h::-webkit-scrollbar:horizontal {
  display: none;
}

.sb-hide-v::-webkit-scrollbar {
  width: 0;
}

.sb-hide-v::-webkit-scrollbar:vertical {
  display: none;
}

/* Utility applied to a non-scrolling wrapper to compensate for a missing vertical scrollbar gutter */
.sb-pad-v {
  padding-right: var(--sb-size) !important;
}

/* -----------------------------------------------------------------------------
 * Overlays & Tooltips
 * ----------------------------------------------------------------------------- */

/* --- Modal Dialogs --- */

.popup-dialog {
  max-height: calc(100vh - 48px);
  padding: 0;
  overflow: hidden;
  border: none;
  border-radius: var(--rt-radius-l);
  background: transparent;
  box-shadow: var(--rt-bshadow-pop);
}

.popup-dialog::backdrop {
  background: rgba(0, 0, 0, 0.5);
}

.dialog-content {
  display: flex;
  flex-direction: column;
  max-height: calc(100vh - 48px);
  overflow: hidden;
  border-radius: var(--rt-radius-l);
  background: var(--rt-color-surface);
  color: var(--rt-color-text);
}

.dialog-content h3 {
  flex-shrink: 0;
  margin: 0;
  padding: 20px 24px 12px;
  font-size: 16px;
  color: var(--rt-color-primary);
}

.dialog-content>form {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

.dialog-body {
  flex: 1;
  min-height: 0;
  padding: 6px 24px;
  overflow-x: hidden;
  overflow-y: auto;
  overscroll-behavior: none;
}

.dialog-section-header {
  display: flex;
  grid-column: 1 / -1;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
  padding-bottom: 4px;
  border-bottom: var(--rt-border-main);
  background-color: var(--rt-color-surface);
  font-size: var(--rt-font-s);
  font-weight: 700;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--rt-color-text-dim);
}

.dialog-section-header:first-child {
  margin-top: 0;
}

/* Keep child text containers opaque to avoid blurry font compositing during scrolling in WebKitGTK */
.dialog-body .form-group {
  background-color: var(--rt-color-surface);
}

.dialog-actions {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: flex-end;
  gap: 10px;
  margin-top: 0;
  padding: 16px 24px 20px;
}

/* --- Floating Tooltips --- */

.rt-tooltip {
  width: max-content;
  border: var(--rt-border-main);
  border-radius: var(--rt-radius-m);
  background-color: var(--rt-color-surface-elevated);
  box-shadow: var(--rt-bshadow-tooltip);
  color: var(--rt-color-text);
  pointer-events: none;
  user-select: none;
}

/* --- Vertical Crosshair Line --- */

.rt-crosshair {
  position: absolute;
  top: 0;
  bottom: 0;
  z-index: 20;
  width: 0;
  border-left: 1px dashed var(--rt-color-text, #ffffff);
  opacity: 0.5;
  pointer-events: none;
}

/* -----------------------------------------------------------------------------
 * States & Modifiers
 * ----------------------------------------------------------------------------- */

/* (none) */
</style>

<!-- ========================================================================== -->
<!-- Scoped Style Section                                                       -->
<!-- ========================================================================== -->
<style scoped>
/* -----------------------------------------------------------------------------
 * Layout & Containers
 * ----------------------------------------------------------------------------- */

.app-container {
  display: grid;
  grid-template-rows: var(--top-height) 1fr;
  width: 100vw;
  height: 100vh;
  overflow: hidden;
  background-color: var(--rt-color-bg);
}

.workspace-body {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}

.workspace-main {
  display: grid;
  grid-template-rows: 1fr var(--bottom-height);
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}

.timeline-section {
  position: relative;
  display: grid;
  grid-template-columns: var(--left-width) 1fr;
  min-height: 0;
  overflow: hidden;
}

.metrics-section {
  display: grid;
  grid-template-columns: var(--left-width) 1fr;
  height: var(--bottom-height);
  border-top: var(--rt-border-main);
  background-color: var(--rt-color-surface);
}

/* -----------------------------------------------------------------------------
 * Components & Elements
 * ----------------------------------------------------------------------------- */

/* (none) */

/* -----------------------------------------------------------------------------
 * Overlays & Tooltips
 * ----------------------------------------------------------------------------- */

.floating-error {
  position: absolute;
  z-index: 100;
  top: 20px;
  right: 40px;
}

.floating-zoom {
  position: absolute;
  z-index: 50;
  bottom: 16px;
  right: calc(var(--sb-size) + 16px);
}

/* -----------------------------------------------------------------------------
 * States & Modifiers
 * ----------------------------------------------------------------------------- */

.workspace-body.is-stats-open {
  grid-template-columns: minmax(0, 1fr) var(--right-width);
}
</style>
