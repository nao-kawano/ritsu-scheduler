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

import type {
  ThemeStyles,
  RenderHeaderOptions,
  RenderGridOptions,
  RenderActualCycleLinesOptions,
  RenderAbortLinesOptions
} from '../types/canvas';
import { formatUsAsMsInt } from '../utils/format';
import { isAbnormalAbortReason } from '../utils/stats';

// =============================================================================
// Types & Constants
// =============================================================================

// Layout constants for unified timeline header canvas rendering
const HEADER_PADDING_LEFT = (8 + 1);
const HEADER_LINE_PITCH_PX = 14;
const HEADER_CAP_HEIGHT_FALLBACK_RATIO = 0.72;
const HEADER_TEXT_DIM_ALPHA = 0.8;

// Layout and style constants for session-termination (ABORT) vertical dashed lines
const ABORT_LINE_WIDTH_PX = 1.5;
const ABORT_LINE_DASH: readonly number[] = [4, 3];
const ABORT_LINE_ALPHA_ABNORMAL = 0.85;
const ABORT_LINE_ALPHA_NORMAL = 0.55;

// =============================================================================
// Module State (Singleton)
// =============================================================================

// (none)

// =============================================================================
// Internal Helpers
// =============================================================================

/**
 * Measure the cap height of the active canvas font using actual glyph bounds,
 * falling back to a font-size ratio when unavailable.
 */
function measureCapHeight(ctx: CanvasRenderingContext2D, fontSizePx: string): number {
  const metrics = ctx.measureText('H');
  if (Number.isFinite(metrics.actualBoundingBoxAscent) && metrics.actualBoundingBoxAscent > 0) {
    return metrics.actualBoundingBoxAscent;
  }
  const parsedSize = Number.parseFloat(fontSizePx);
  const safeSize = Number.isFinite(parsedSize) && parsedSize > 0 ? parsedSize : 11;
  return safeSize * HEADER_CAP_HEIGHT_FALLBACK_RATIO;
}

/**
 * Compute symmetric alphabetic baseline Y coordinates for the two header labels
 * so vertical centering remains consistent across WebView engines and OS fonts.
 */
function computeHeaderLabelBaselines(
  ctx: CanvasRenderingContext2D,
  height: number,
  cycleFont: string,
  timeFont: string,
  fontSizePx: string
): { cycleBaselineY: number; timeBaselineY: number } {
  let cycleCapHeight = 0;
  let timeCapHeight = 0;

  ctx.save();
  {
    ctx.textBaseline = 'alphabetic';
    ctx.font = cycleFont;
    cycleCapHeight = measureCapHeight(ctx, fontSizePx);
    ctx.font = timeFont;
    timeCapHeight = measureCapHeight(ctx, fontSizePx);
  }
  ctx.restore();

  const centerY = height / 2;
  const cycleBaselineY = Math.round(centerY - HEADER_LINE_PITCH_PX / 2 + cycleCapHeight / 2);
  const timeBaselineY = Math.round(centerY + HEADER_LINE_PITCH_PX / 2 + timeCapHeight / 2);

  return { cycleBaselineY, timeBaselineY };
}

// =============================================================================
// Composable Implementation
// =============================================================================

/**
 * Shared Canvas Rendering Utilities Composable.
 * Provides CSS theme token extraction, high-DPI canvas buffer resizing,
 * and unified sticky timeline header rendering.
 */
export function useCanvasRender() {
  // ---------------------------------------------------------------------------
  // Dependencies & Inject

  // (none)

  // ---------------------------------------------------------------------------
  // Local State & Computed

  // (none)

  // ---------------------------------------------------------------------------
  // Methods & Actions

  /**
   * Safely extract computed CSS design tokens and fonts from a DOM element.
   * Fallback values adhere to design system theme defaults.
   */
  const getThemeStyles = (el: HTMLElement): ThemeStyles => {
    const style = getComputedStyle(el);
    const getVar = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;

    return {
      textColor: getVar('--rt-color-text', 'rgba(0, 0, 0, 0.87)'),
      textDimColor: getVar('--rt-color-text-dim', 'rgba(0, 0, 0, 0.6)'),
      borderColor: getVar('--rt-color-border', 'rgba(0, 0, 0, 0.12)'),
      surfaceHeaderColor: getVar('--rt-color-surface-header', '#f5f5f5'),
      surfaceColor: getVar('--rt-color-surface', '#ffffff'),
      gridMajorColor: getVar('--rt-grid-major', 'rgba(0, 0, 0, 0.3)'),
      gridMinorColor: getVar('--rt-grid-minor', 'rgba(0, 0, 0, 0.1)'),
      primaryColor: getVar('--rt-color-primary', '#415F91'),
      accentColor: getVar('--rt-color-accent', '#6f5575'),
      errorColor: getVar('--rt-color-error', '#ba1a1a'),
      warningColor: getVar('--rt-color-warning', '#e6a23c'),
      fontSizePx: getVar('--rt-font-xs', '11px'),
      fontFamily: style.fontFamily?.trim() || getVar('--rt-font-family', 'Inter, system-ui, sans-serif'),
      statusNormalColor: getVar('--rt-color-status-normal', '#705575'),
      statusOverrunColor: getVar('--rt-color-status-overrun', '#ba1a1a'),
      statusSkipColor: getVar('--rt-color-status-skip', '#f5e389'),
      statusIncompleteColor: getVar('--rt-color-status-incomplete', '#74777f'),
      eventReadyColor: getVar('--rt-color-event-ready', '#415F91'),
      eventExitColor: getVar('--rt-color-event-exit', '#74777f'),
      eventOverrunColor: getVar('--rt-color-event-overrun', '#ba1a1a'),
      eventErrorColor: getVar('--rt-color-event-error', '#ba1a1a'),
      eventSkipColor: getVar('--rt-color-event-skip', '#f5e389'),
      eventLateColor: getVar('--rt-color-event-late', '#f5e389'),
      eventRetransmitColor: getVar('--rt-color-event-retransmit', '#705575')
    };
  };

  /**
   * Adjust canvas physical buffer resolution and CSS display size according to devicePixelRatio.
   * Returns scaled 2D rendering context or null if unrenderable.
   */
  const prepareCanvas = (
    canvas: HTMLCanvasElement,
    container: HTMLElement
  ): { width: number; height: number; dpr: number; ctx: CanvasRenderingContext2D | null } => {
    const dpr = window.devicePixelRatio || 1;
    // Use clientWidth / clientHeight to get exact inner viewport bounds (excluding scrollbar gutters)
    const width = container.clientWidth || container.getBoundingClientRect().width;
    const height = container.clientHeight || container.getBoundingClientRect().height;

    if (width === 0 || height === 0) {
      return { width: 0, height: 0, dpr, ctx: null };
    }

    // Synchronize CSS display bounds with viewport container only when changed
    const cssWidth = `${width}px`;
    const cssHeight = `${height}px`;
    if (canvas.style.width !== cssWidth) {
      canvas.style.width = cssWidth;
    }
    if (canvas.style.height !== cssHeight) {
      canvas.style.height = cssHeight;
    }

    // Reallocate physical resolution buffer only when dimensions change to avoid per-frame reallocation
    const physicalWidth = Math.floor(width * dpr);
    const physicalHeight = Math.floor(height * dpr);
    if (canvas.width !== physicalWidth || canvas.height !== physicalHeight) {
      canvas.width = physicalWidth;
      canvas.height = physicalHeight;
    }

    const ctx = canvas.getContext('2d');
    if (ctx) {
      // Reset the transform matrix each frame instead of accumulating scales on a reused buffer
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, width, height);
    }

    return { width, height, dpr, ctx };
  };

  /**
   * Render sticky timeline header into Canvas context.
   * Renders cycle boundary lines and time labels at actual start_us locations.
   */
  const renderTimelineHeader = (ctx: CanvasRenderingContext2D, options: RenderHeaderOptions) => {
    const { scrollLeft, width, height, totalCycles, cycleTimeUs, majorPx, styles, actualCycles, pxPerUs } = options;

    const safeMajorPx = Math.max(1, majorPx || 0);
    const safeCycleTimeUs = Math.max(0, cycleTimeUs || 0);
    const safePxPerUs = pxPerUs && pxPerUs > 0 ? pxPerUs : safeMajorPx / (safeCycleTimeUs || 1);

    // Background fill
    ctx.save();
    {
      ctx.fillStyle = styles.surfaceHeaderColor;
      ctx.fillRect(0, 0, width, height);
    }
    ctx.restore();

    const cycleFont = `bold ${styles.fontSizePx} ${styles.fontFamily}`;
    const timeFont = `${styles.fontSizePx} ${styles.fontFamily}`;
    const { cycleBaselineY, timeBaselineY } = computeHeaderLabelBaselines(
      ctx,
      height,
      cycleFont,
      timeFont,
      styles.fontSizePx
    );

    // Render actual cycle boundary lines & labels if actualCycles dataset is present
    if (actualCycles && actualCycles.length > 0) {
      const marginUs = safeCycleTimeUs * 2;
      const startUs = Math.max(0, scrollLeft / safePxPerUs - marginUs);
      const endUs = (scrollLeft + width) / safePxPerUs + marginUs;

      actualCycles.forEach(ac => {
        if (ac.start_us < startUs || ac.start_us > endUs) return;

        const x = Math.floor(ac.start_us * safePxPerUs - scrollLeft) - 0.5;

        ctx.save();
        {
          // Draw actual cycle boundary line
          ctx.strokeStyle = styles.borderColor;
          ctx.lineWidth = 1;
          ctx.beginPath();
          ctx.moveTo(x, 0);
          ctx.lineTo(x, height);
          ctx.stroke();

          // Draw text markers with exact DOM padding
          const textX = Math.floor(x) + HEADER_PADDING_LEFT;

          // Cycle Label (Bold font)
          ctx.fillStyle = styles.textColor;
          ctx.font = cycleFont;
          ctx.textBaseline = 'alphabetic';
          ctx.fillText(`Cycle ${ac.cycle}`, textX, cycleBaselineY);

          // Actual Time Label
          const formattedTime = formatUsAsMsInt(ac.start_us);
          ctx.save();
          {
            ctx.globalAlpha = HEADER_TEXT_DIM_ALPHA;
            ctx.fillStyle = styles.textDimColor;
            ctx.font = timeFont;
            ctx.textBaseline = 'alphabetic';
            ctx.fillText(formattedTime, textX, timeBaselineY);
          }
          ctx.restore();
        }
        ctx.restore();
      });
      return;
    }

    // Fallback: render planned cycle headers when actual log is not yet loaded
    const startCycle = Math.max(0, Math.floor(scrollLeft / safeMajorPx));
    const endCycle = Math.min(totalCycles - 1, Math.floor((scrollLeft + width) / safeMajorPx));

    for (let c = startCycle; c <= endCycle; c++) {
      const x = Math.floor(c * safeMajorPx - scrollLeft) - 0.5;

      ctx.save();
      {
        // Draw actual cycle boundary line
        ctx.strokeStyle = styles.borderColor;
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(x, 0);
        ctx.lineTo(x, height);
        ctx.stroke();

        // Draw text markers with exact DOM padding
        const textX = Math.floor(x) + HEADER_PADDING_LEFT;

        // Cycle Label (Bold font)
        ctx.fillStyle = styles.textColor;
        ctx.font = cycleFont;
        ctx.textBaseline = 'alphabetic';
        ctx.fillText(`Cycle ${c}`, textX, cycleBaselineY);

        // Actual Time Label
        const plannedUs = c * safeCycleTimeUs;
        ctx.save();
        {
          ctx.globalAlpha = HEADER_TEXT_DIM_ALPHA;
          ctx.fillStyle = styles.textDimColor;
          ctx.font = timeFont;
          ctx.textBaseline = 'alphabetic';
          ctx.fillText(formatUsAsMsInt(plannedUs), textX, timeBaselineY);
        }
        ctx.restore();
      }
      ctx.restore();
    }
  };

  /**
   * Render background grid surface and vertical time grid lines (Minor and Major) into Canvas context.
   * Culls grid lines outside the current scroll viewport for optimal rendering performance.
   */
  const renderBackgroundGrid = (ctx: CanvasRenderingContext2D, options: RenderGridOptions) => {
    const { scrollLeft, width, height, majorPx, minorPx, styles } = options;

    const safeMajorPx = Math.max(1, majorPx || 0);
    const safeMinorPx = Math.max(0.1, minorPx || 0);
    const divisions = Math.max(1, Math.round(safeMajorPx / safeMinorPx));

    // Background fill
    ctx.save();
    {
      ctx.fillStyle = styles.surfaceColor;
      ctx.fillRect(0, 0, width, height);
    }
    ctx.restore();

    // Minor Grids
    const startMinor = Math.max(0, Math.floor(scrollLeft / safeMinorPx));
    const endMinor = Math.floor((scrollLeft + width) / safeMinorPx);

    ctx.save();
    {
      ctx.strokeStyle = styles.gridMinorColor;
      ctx.lineWidth = 1;
      ctx.beginPath();
      for (let i = startMinor; i <= endMinor; i++) {
        if (i % divisions === 0) continue; // Skip major grid lines
        const x = Math.floor(i * safeMinorPx - scrollLeft) - 0.5;
        ctx.moveTo(x, 0);
        ctx.lineTo(x, height);
      }
      ctx.stroke();
    }
    ctx.restore();

    // Major Grids (matching exact tick border X alignment)
    const startMajor = Math.max(0, Math.floor(scrollLeft / safeMajorPx));
    const endMajor = Math.floor((scrollLeft + width) / safeMajorPx);

    ctx.save();
    {
      ctx.strokeStyle = styles.gridMajorColor;
      ctx.lineWidth = 1;
      ctx.beginPath();
      for (let i = startMajor; i <= endMajor; i++) {
        const x = Math.floor(i * safeMajorPx - scrollLeft) - 0.5;
        ctx.moveTo(x, 0);
        ctx.lineTo(x, height);
      }
      ctx.stroke();
    }
    ctx.restore();
  };

  /**
   * Render actual cycle start lines (thin accent lines overlaid on background grid).
   */
  const renderActualCycleLines = (ctx: CanvasRenderingContext2D, options: RenderActualCycleLinesOptions) => {
    const { scrollLeft, width, height, actualCycles, pxPerUs, styles } = options;
    if (!actualCycles || actualCycles.length === 0 || pxPerUs <= 0) return;

    ctx.save();
    {
      ctx.strokeStyle = styles.primaryColor;
      ctx.globalAlpha = 0.35;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      actualCycles.forEach(ac => {
        const x = Math.floor(ac.start_us * pxPerUs - scrollLeft) - 0.5;
        if (x >= -2 && x <= width + 2) {
          ctx.moveTo(x, 0);
          ctx.lineTo(x, height);
        }
      });
      ctx.stroke();
    }
    ctx.restore();
  };

  /**
   * Render session-termination (ABORT) vertical dashed lines along the physical time axis.
   */
  const renderAbortLines = (ctx: CanvasRenderingContext2D, options: RenderAbortLinesOptions) => {
    const { scrollLeft, width, height, abortEvents, pxPerUs, styles } = options;
    if (!abortEvents || abortEvents.length === 0 || pxPerUs <= 0) return;

    const visibleLines: Array<{ x: number; isAbnormal: boolean }> = [];
    for (const evt of abortEvents) {
      if (evt.time_us === null) continue;
      const x = Math.floor(evt.time_us * pxPerUs - scrollLeft) - 0.5;
      if (x >= -2 && x <= width + 2) {
        visibleLines.push({
          x,
          isAbnormal: isAbnormalAbortReason(evt.reason)
        });
      }
    }

    if (visibleLines.length === 0) return;

    ctx.save();
    {
      ctx.lineWidth = ABORT_LINE_WIDTH_PX;
      ctx.setLineDash([...ABORT_LINE_DASH]);
      for (const line of visibleLines) {
        ctx.strokeStyle = line.isAbnormal ? styles.errorColor : styles.eventExitColor;
        ctx.globalAlpha = line.isAbnormal ? ABORT_LINE_ALPHA_ABNORMAL : ABORT_LINE_ALPHA_NORMAL;
        ctx.beginPath();
        ctx.moveTo(line.x, 0);
        ctx.lineTo(line.x, height);
        ctx.stroke();
      }
    }
    ctx.restore();
  };

  // ---------------------------------------------------------------------------
  // Watchers & Reactive Triggers

  // (none)

  // ---------------------------------------------------------------------------
  // Lifecycle Hooks & Observers

  // (none)

  // ---------------------------------------------------------------------------
  // Public API (Return)

  return {
    getThemeStyles,
    prepareCanvas,
    renderTimelineHeader,
    renderBackgroundGrid,
    renderActualCycleLines,
    renderAbortLines
  };
}
