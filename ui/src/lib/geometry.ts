// Pure geometry for the canvas: hit-testing, resizing, snapping. No DOM, no state.

import type { Obj, Rect, Size } from './types';

export type Handle = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w';
export const HANDLES: Handle[] = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'];

const rad = (deg: number) => (deg * Math.PI) / 180;
export const MIN_SIZE = 8;

export function center(r: Rect) {
  return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
}

/** Rotates (x, y) around (cx, cy) by `deg` degrees (clockwise on screen). */
export function rotateAround(x: number, y: number, cx: number, cy: number, deg: number) {
  const a = rad(deg);
  const dx = x - cx;
  const dy = y - cy;
  return { x: cx + dx * Math.cos(a) - dy * Math.sin(a), y: cy + dx * Math.sin(a) + dy * Math.cos(a) };
}

export function pointInObject(o: Obj, x: number, y: number): boolean {
  const c = center(o.frame);
  const p = o.rotation ? rotateAround(x, y, c.x, c.y, -o.rotation) : { x, y };
  return p.x >= o.frame.x && p.x <= o.frame.x + o.frame.w && p.y >= o.frame.y && p.y <= o.frame.y + o.frame.h;
}

/** Topmost selectable object under the point (objects are bottom-to-top). */
export function hitTest(objects: Obj[], x: number, y: number): Obj | null {
  for (let i = objects.length - 1; i >= 0; i--) {
    const o = objects[i];
    if (!o.locked && pointInObject(o, x, y)) return o;
  }
  return null;
}

/** Axis-aligned bounds of an object including its rotation. */
export function aabb(o: Obj): Rect {
  const { x, y, w, h } = o.frame;
  if (!o.rotation) return { x, y, w, h };
  const c = center(o.frame);
  const pts = [
    rotateAround(x, y, c.x, c.y, o.rotation),
    rotateAround(x + w, y, c.x, c.y, o.rotation),
    rotateAround(x + w, y + h, c.x, c.y, o.rotation),
    rotateAround(x, y + h, c.x, c.y, o.rotation),
  ];
  const xs = pts.map((p) => p.x);
  const ys = pts.map((p) => p.y);
  const minX = Math.min(...xs);
  const minY = Math.min(...ys);
  return { x: minX, y: minY, w: Math.max(...xs) - minX, h: Math.max(...ys) - minY };
}

export function unionRects(rs: Rect[]): Rect | null {
  if (!rs.length) return null;
  const x0 = Math.min(...rs.map((r) => r.x));
  const y0 = Math.min(...rs.map((r) => r.y));
  const x1 = Math.max(...rs.map((r) => r.x + r.w));
  const y1 = Math.max(...rs.map((r) => r.y + r.h));
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

export function intersects(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
}

export function normRect(x0: number, y0: number, x1: number, y1: number): Rect {
  return { x: Math.min(x0, x1), y: Math.min(y0, y1), w: Math.abs(x1 - x0), h: Math.abs(y1 - y0) };
}

const SIGNS: Record<Handle, [number, number]> = {
  nw: [-1, -1],
  n: [0, -1],
  ne: [1, -1],
  e: [1, 0],
  se: [1, 1],
  s: [0, 1],
  sw: [-1, 1],
  w: [-1, 0],
};

export interface ResizeOpts {
  keepAspect?: boolean;
  fromCenter?: boolean;
}

/**
 * New frame when dragging `handle` to the page point (px, py). Works in the object's own
 * (rotated) axes so the opposite edge stays put in page space.
 */
export function resizeRect(orig: Rect, rotation: number, handle: Handle, px: number, py: number, opts: ResizeOpts = {}): Rect {
  const [sx, sy] = SIGNS[handle];
  const c0 = center(orig);
  const p = rotation ? rotateAround(px, py, c0.x, c0.y, -rotation) : { x: px, y: py };
  const hw = orig.w / 2;
  const hh = orig.h / 2;
  let l = -hw;
  let r = hw;
  let t = -hh;
  let b = hh;
  const lx = p.x - c0.x;
  const ly = p.y - c0.y;
  if (sx === 1) r = lx;
  if (sx === -1) l = lx;
  if (sy === 1) b = ly;
  if (sy === -1) t = ly;
  if (opts.fromCenter) {
    if (sx !== 0) {
      const e = Math.max(Math.abs(lx), MIN_SIZE / 2);
      l = -e;
      r = e;
    }
    if (sy !== 0) {
      const e = Math.max(Math.abs(ly), MIN_SIZE / 2);
      t = -e;
      b = e;
    }
  }
  let w = r - l;
  let h = b - t;
  if (opts.keepAspect && sx !== 0 && sy !== 0) {
    const k = Math.max(Math.abs(w) / orig.w, Math.abs(h) / orig.h);
    const nw = orig.w * k;
    const nh = orig.h * k;
    if (opts.fromCenter) {
      l = -nw / 2;
      r = nw / 2;
      t = -nh / 2;
      b = nh / 2;
    } else {
      if (sx === 1) r = l + nw;
      else l = r - nw;
      if (sy === 1) b = t + nh;
      else t = b - nh;
    }
    w = r - l;
    h = b - t;
  }
  // Dragging past the opposite edge flips; clamp instead so objects never invert.
  if (w < MIN_SIZE) {
    if (sx === 1) r = l + MIN_SIZE;
    else l = r - MIN_SIZE;
    w = MIN_SIZE;
  }
  if (h < MIN_SIZE) {
    if (sy === 1) b = t + MIN_SIZE;
    else t = b - MIN_SIZE;
    h = MIN_SIZE;
  }
  const lc = { x: (l + r) / 2, y: (t + b) / 2 };
  const pc = rotation ? rotateAround(c0.x + lc.x, c0.y + lc.y, c0.x, c0.y, rotation) : { x: c0.x + lc.x, y: c0.y + lc.y };
  return { x: pc.x - w / 2, y: pc.y - h / 2, w, h };
}

export interface SnapResult {
  dx: number;
  dy: number;
  guidesX: number[];
  guidesY: number[];
}

function bestSnap(values: number[], lines: number[], threshold: number) {
  let best: { d: number; line: number } | null = null;
  for (const v of values) {
    for (const line of lines) {
      const d = line - v;
      if (Math.abs(d) <= threshold && (!best || Math.abs(d) < Math.abs(best.d))) best = { d, line };
    }
  }
  return best;
}

/** Snap lines offered by the page edges/center and every other object. */
export function snapLines(page: Size, others: Rect[]) {
  const xs = [0, page.w / 2, page.w];
  const ys = [0, page.h / 2, page.h];
  for (const r of others) {
    xs.push(r.x, r.x + r.w / 2, r.x + r.w);
    ys.push(r.y, r.y + r.h / 2, r.y + r.h);
  }
  return { xs, ys };
}

/** How far to shift a moving rectangle so its edges/center line up with something nearby. */
export function snapMove(r: Rect, lines: { xs: number[]; ys: number[] }, threshold: number): SnapResult {
  const bx = bestSnap([r.x, r.x + r.w / 2, r.x + r.w], lines.xs, threshold);
  const by = bestSnap([r.y, r.y + r.h / 2, r.y + r.h], lines.ys, threshold);
  return { dx: bx?.d ?? 0, dy: by?.d ?? 0, guidesX: bx ? [bx.line] : [], guidesY: by ? [by.line] : [] };
}

/** Snap a single coordinate (a dragged resize edge). */
export function snapValue(v: number, lines: number[], threshold: number): { d: number; line: number | null } {
  const b = bestSnap([v], lines, threshold);
  return { d: b?.d ?? 0, line: b?.line ?? null };
}

export const round = (n: number, places = 0) => {
  const k = 10 ** places;
  return Math.round(n * k) / k;
};
