// Story 5.2 (plan decision 1): our own tidy tree. A node sits centred over the rows of its
// children; more than WRAP children wrap into rows of WRAP (EXPERIENCE.md,
// Org chart: "rows of 5"). Sizes are unitless numbers of CSS pixels, and
// they are the only place the chart's geometry is decided: the views read the
// placements, and `chart.css` draws nothing that moves a box.
export const WRAP = 5;
/** The widest a row of siblings may run: five collapsed team boxes fit. */
export const MAX_ROW_WIDTH = 1560;
/** Space between two siblings in a row. */
export const GAP_X = 16;
/** Space between a node and the first row of its children. */
export const GAP_Y = 40;
/** Space between two rows of one node's children. */
export const GAP_ROW = 16;

export const ZOOM_MIN = 0.25;
export const ZOOM_MAX = 2;
const ZOOM_STEP = 1.25;
/** Room kept around the chart when Fit shows it whole. */
const FIT_MARGIN = 32;

export interface LayoutInput {
  id: string;
  width: number;
  height: number;
  children: LayoutInput[];
}

export interface Placement {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  parentId: string | null;
}

export interface Layout {
  placements: Placement[];
  width: number;
  height: number;
}

interface Measured {
  input: LayoutInput;
  width: number;
  height: number;
  rows: Measured[][];
  rowWidths: number[];
  rowHeights: number[];
}

/**
 * Rows of at most WRAP, and a row also breaks before a sibling that would
 * push it past MAX_ROW_WIDTH: three expanded teams stack instead of running
 * off to the right, which is what lets Fit show thirty seats at a readable zoom.
 */
function rowsOf(items: Measured[]): Measured[][] {
  const rows: Measured[][] = [];
  let width = 0;
  for (const item of items) {
    const row = rows[rows.length - 1];
    const next = width + GAP_X + item.width;
    if (row === undefined || row.length >= WRAP || next > MAX_ROW_WIDTH) {
      rows.push([item]);
      width = item.width;
    } else {
      row.push(item);
      width = next;
    }
  }
  return rows;
}

function sum(values: number[], gap: number): number {
  return values.reduce((a, b) => a + b, 0) + gap * Math.max(0, values.length - 1);
}

function measure(input: LayoutInput): Measured {
  const rows = rowsOf(input.children.map(measure));
  const rowWidths = rows.map((row) => sum(row.map((m) => m.width), GAP_X));
  const rowHeights = rows.map((row) => Math.max(...row.map((m) => m.height)));
  const below = rows.length === 0 ? 0 : GAP_Y + sum(rowHeights, GAP_ROW);
  return {
    input,
    width: Math.max(input.width, ...rowWidths),
    height: input.height + below,
    rows,
    rowWidths,
    rowHeights,
  };
}

function place(m: Measured, left: number, top: number, parentId: string | null, out: Placement[]): void {
  const { input } = m;
  out.push({
    id: input.id,
    x: left + (m.width - input.width) / 2,
    y: top,
    width: input.width,
    height: input.height,
    parentId,
  });
  let y = top + input.height + GAP_Y;
  m.rows.forEach((row, r) => {
    let x = left + (m.width - m.rowWidths[r]!) / 2;
    for (const kid of row) {
      place(kid, x, y, input.id, out);
      x += kid.width + GAP_X;
    }
    y += m.rowHeights[r]! + GAP_ROW;
  });
}

/** Lays out several roots side by side (no wrapping among the roots). */
export function layoutForest(roots: LayoutInput[]): Layout {
  if (roots.length === 0) return { placements: [], width: 0, height: 0 };
  const measured = roots.map(measure);
  const placements: Placement[] = [];
  let x = 0;
  for (const m of measured) {
    place(m, x, 0, null, placements);
    x += m.width + GAP_X;
  }
  return {
    placements,
    width: sum(measured.map((m) => m.width), GAP_X),
    height: Math.max(...measured.map((m) => m.height)),
  };
}

export interface Size {
  width: number;
  height: number;
}

/** The zoom that shows the whole chart in the view: at most 100%, at least ZOOM_MIN. */
export function fitZoom(content: Size, view: Size): number {
  if (content.width <= 0 || content.height <= 0) return 1;
  const fit = Math.min(
    (view.width - 2 * FIT_MARGIN) / content.width,
    (view.height - 2 * FIT_MARGIN) / content.height,
    1,
  );
  return Math.max(ZOOM_MIN, Math.min(1, fit));
}

/** One zoom step in (1) or out (-1), within the limits. */
export function zoomBy(zoom: number, direction: 1 | -1): number {
  const next = direction === 1 ? zoom * ZOOM_STEP : zoom / ZOOM_STEP;
  return Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, Number(next.toFixed(4))));
}
