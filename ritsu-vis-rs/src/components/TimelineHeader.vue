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

import { ref, computed, watch, onMounted, onUnmounted, nextTick } from 'vue';
import { useCanvasRender } from '../composables/useCanvasRender';
import type { ActualCycle } from '../types/analyze';
import type { ThemeStyles } from '../types/canvas';

// -----------------------------------------------------------------------------
// Global State & Composables

const { getThemeStyles, prepareCanvas, renderTimelineHeader } = useCanvasRender();

// -----------------------------------------------------------------------------
// Props & Emits

interface TimelineHeaderProps {
  totalWidth: number;
  totalCycles: number;
  cycleTimeUs: number;
  majorPx: number;
  scrollSourceEl?: HTMLElement | null;
  actualCycles?: ActualCycle[];
  pxPerUs?: number;
}

const props = defineProps<TimelineHeaderProps>();

// -----------------------------------------------------------------------------
// Types & Interfaces

// (none)

// -----------------------------------------------------------------------------
// Constants & Layout

// (none)

// -----------------------------------------------------------------------------
// Local State & Computed

// --- DOM & Canvas Element Refs ---

const headerScrollEl = ref<HTMLElement | null>(null);
const headerCanvasEl = ref<HTMLCanvasElement | null>(null);

// --- Rendering Caches ---

const cachedThemeStyles = ref<ThemeStyles | null>(null);
let boundScrollEl: HTMLElement | null = null;
let renderRafId: number | null = null;

// --- Reactive Render Dependencies ---

const renderDependencies = computed(() => ({
  totalWidth: props.totalWidth,
  totalCycles: props.totalCycles,
  cycleTimeUs: props.cycleTimeUs,
  majorPx: props.majorPx,
  actualCycles: props.actualCycles,
  pxPerUs: props.pxPerUs
}));

// -----------------------------------------------------------------------------
// Methods & Logic

/**
 * Extract and cache theme styles to avoid costly getComputedStyle calls on every scroll event.
 */
const updateThemeStyles = () => {
  if (headerScrollEl.value) {
    cachedThemeStyles.value = getThemeStyles(headerScrollEl.value);
  }
};

/**
 * Render the sticky timeline header canvas synchronized with the master scroll container.
 */
const render = () => {
  if (renderRafId !== null) {
    window.cancelAnimationFrame(renderRafId);
    renderRafId = null;
  }

  if (!headerCanvasEl.value || !headerScrollEl.value) return;

  if (!cachedThemeStyles.value) {
    updateThemeStyles();
  }
  const styles = cachedThemeStyles.value;
  if (!styles) return;

  const { width, height, ctx } = prepareCanvas(headerCanvasEl.value, headerScrollEl.value);
  if (!ctx) return;

  // Use the master scroll container's scrollLeft to avoid one-frame relay lag across panes
  const scrollLeft = props.scrollSourceEl ? props.scrollSourceEl.scrollLeft : headerScrollEl.value.scrollLeft;

  // Pin canvas overlay dynamically to current scroll viewport to avoid clipping or blank bleeding
  headerCanvasEl.value.style.transform = `translate(${scrollLeft}px, 0px)`;

  renderTimelineHeader(ctx, {
    scrollLeft,
    width,
    height,
    totalCycles: props.totalCycles,
    cycleTimeUs: props.cycleTimeUs,
    majorPx: props.majorPx,
    styles,
    actualCycles: props.actualCycles,
    pxPerUs: props.pxPerUs
  });
};

/**
 * Schedule a rAF-throttled canvas redraw for high-frequency scroll and resize events.
 */
const scheduleRender = () => {
  if (renderRafId === null) {
    renderRafId = window.requestAnimationFrame(() => {
      renderRafId = null;
      render();
    });
  }
};

// -----------------------------------------------------------------------------
// Event Handlers

/**
 * Handle viewport resize or theme attribute changes by refreshing cached theme styles and redrawing.
 */
const onLayoutOrThemeChange = () => {
  updateThemeStyles();
  render();
};

// -----------------------------------------------------------------------------
// Watchers & Reactive Triggers

/**
 * Re-render whenever any scale, layout, or cycle dataset dependency changes.
 */
watch(renderDependencies, () => {
  nextTick(() => {
    render();
  });
}, { deep: true });

// -----------------------------------------------------------------------------
// Lifecycle Hooks & Observers

const themeMutationObserver = new MutationObserver(onLayoutOrThemeChange);
const containerResizeObserver = new ResizeObserver(scheduleRender);

// Re-bind passive scroll listener to the master scroll source whenever the ref changes
watch(
  () => props.scrollSourceEl,
  (newEl) => {
    if (boundScrollEl === newEl) return;
    if (boundScrollEl) {
      boundScrollEl.removeEventListener('scroll', scheduleRender);
      boundScrollEl = null;
    }
    if (newEl) {
      newEl.addEventListener('scroll', scheduleRender, { passive: true });
      boundScrollEl = newEl;
      scheduleRender();
    }
  },
  { immediate: true, flush: 'post' }
);

// Re-bind ResizeObserver whenever the header container DOM element is replaced
watch(headerScrollEl, (newEl, oldEl) => {
  if (oldEl) containerResizeObserver.unobserve(oldEl);
  if (newEl) containerResizeObserver.observe(newEl);
}, { immediate: true, flush: 'post' });

onMounted(() => {
  updateThemeStyles();
  nextTick(() => render());

  window.addEventListener('resize', onLayoutOrThemeChange);
  const targetEl = document.querySelector('.app-container') || document.documentElement;
  themeMutationObserver.observe(targetEl, {
    attributes: true,
    attributeFilter: ['class', 'style', 'data-theme']
  });
});

onUnmounted(() => {
  if (renderRafId !== null) {
    window.cancelAnimationFrame(renderRafId);
    renderRafId = null;
  }
  if (boundScrollEl) {
    boundScrollEl.removeEventListener('scroll', scheduleRender);
    boundScrollEl = null;
  }
  window.removeEventListener('resize', onLayoutOrThemeChange);
  containerResizeObserver.disconnect();
  themeMutationObserver.disconnect();
});

// -----------------------------------------------------------------------------
// Expose & Exports

defineExpose({
  scrollEl: headerScrollEl,
  render
});
</script>

<!-- ========================================================================== -->
<!-- Template Section                                                           -->
<!-- ========================================================================== -->
<template>
  <div class="timeline-header sb-pad-v">
    <div class="timeline-header-scroll sb-hide-all" ref="headerScrollEl">
      <div class="header-content" :style="{ width: totalWidth + 'px', height: '100%' }">
        <canvas ref="headerCanvasEl" class="canvas-layer"></canvas>
        <slot />
      </div>
    </div>
  </div>
</template>

<!-- ========================================================================== -->
<!-- Style Section                                                              -->
<!-- ========================================================================== -->
<style scoped>
/* -----------------------------------------------------------------------------
 * Layout & Containers
 * ----------------------------------------------------------------------------- */

.timeline-header {
  flex-shrink: 0;
  height: var(--header-row-height);
  overflow: hidden;
  background: var(--rt-color-surface-header);
  border-bottom: var(--rt-border-main);
}

.timeline-header-scroll {
  position: relative;
  width: 100%;
  height: 100%;
  overflow: hidden;
}

.header-content {
  position: relative;
  min-height: 100%;
}

/* -----------------------------------------------------------------------------
 * Components & Elements
 * ----------------------------------------------------------------------------- */

.canvas-layer {
  position: absolute;
  top: 0;
  left: 0;
  z-index: 1;
  display: block;
  pointer-events: auto;
}

/* -----------------------------------------------------------------------------
 * Overlays & Tooltips
 * ----------------------------------------------------------------------------- */

/* (none) */

/* -----------------------------------------------------------------------------
 * States & Modifiers
 * ----------------------------------------------------------------------------- */

/* (none) */
</style>
