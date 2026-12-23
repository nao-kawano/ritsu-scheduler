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

// =============================================================================
// Imports
// =============================================================================

import { computed, effectScope, readonly, ref, watch, type EffectScope } from 'vue';
import { useApp } from './useApp';
import { useConfig } from './useConfig';
import { useTimeScale } from './useTimeScale';

// =============================================================================
// Types & Constants
// =============================================================================

// (none)

// =============================================================================
// Module State (Singleton)
// =============================================================================

// Shared horizontal crosshair position in content coordinates (px from timeline origin)
const crosshairX = ref<number | null>(null);

let crosshairWatcherScope: EffectScope | null = null;

// =============================================================================
// Internal Helpers
// =============================================================================

/**
 * Clears the shared crosshair position if it is currently visible.
 */
const clearCrosshairState = (): void => {
  if (crosshairX.value !== null) {
    crosshairX.value = null;
  }
};

// =============================================================================
// Composable Implementation
// =============================================================================

/**
 * Provides a shared horizontal crosshair position synchronized across Timeline
 * and Metrics panes in both Analyze and Create modes.
 */
export function useCrosshair() {
  // ---------------------------------------------------------------------------
  // Dependencies & Inject

  const { mode } = useApp();
  const { pxPerCycle } = useTimeScale();
  const { activeConfig } = useConfig();

  // ---------------------------------------------------------------------------
  // Local State & Computed

  const crosshairStyle = computed(() => {
    if (crosshairX.value === null) {
      return { display: 'none' };
    }
    return {
      left: `${crosshairX.value}px`
    };
  });

  // ---------------------------------------------------------------------------
  // Methods & Actions

  /**
   * Hides the synchronized crosshair line across all panes.
   */
  const clearCrosshair = (): void => {
    clearCrosshairState();
  };

  /**
   * Updates the shared crosshair position from a mouse event inside a scroll container.
   * Returns the resolved content X coordinate in pixels, or null when outside valid bounds.
   */
  const setCrosshairFromEvent = (
    event: MouseEvent,
    scrollEl: HTMLElement | null,
    totalWidth: number
  ): number | null => {
    if (!scrollEl || totalWidth <= 0) {
      clearCrosshairState();
      return null;
    }

    const rect = scrollEl.getBoundingClientRect();
    const mouseX = event.clientX - rect.left;
    const mouseY = event.clientY - rect.top;

    // Hide crosshair when hovering over scrollbars or outside the scrollable viewport
    if (
      mouseX < 0 ||
      mouseX > scrollEl.clientWidth ||
      mouseY < 0 ||
      mouseY > scrollEl.clientHeight
    ) {
      clearCrosshairState();
      return null;
    }

    const contentX = mouseX + scrollEl.scrollLeft;

    // Clamp validity strictly to the rendered timeline duration
    if (contentX < 0 || contentX > totalWidth) {
      clearCrosshairState();
      return null;
    }

    crosshairX.value = contentX;
    return contentX;
  };

  // ---------------------------------------------------------------------------
  // Watchers & Reactive Triggers

  // Register singleton reset watchers once in an independent scope so mode switches
  // or component unmounts never tear down shared crosshair cleanup.
  if (!crosshairWatcherScope) {
    crosshairWatcherScope = effectScope(true);
    crosshairWatcherScope.run(() => {
      watch(mode, () => {
        clearCrosshairState();
      });

      watch(pxPerCycle, () => {
        clearCrosshairState();
      });

      watch(
        () => activeConfig.value.sessionId,
        () => {
          clearCrosshairState();
        }
      );
    });
  }

  // ---------------------------------------------------------------------------
  // Lifecycle Hooks & Observers

  // (none)

  // ---------------------------------------------------------------------------
  // Public API (Return)

  return {
    crosshairX: readonly(crosshairX),
    crosshairStyle,
    setCrosshairFromEvent,
    clearCrosshair
  };
}
