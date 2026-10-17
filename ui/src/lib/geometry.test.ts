// Run with: npm test   (Node's built-in test runner; no extra dependencies)
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { aabb, hitTest, normRect, pointInObject, resizeRect, rotateAround, snapMove, snapLines } from './geometry.ts';
import type { Obj } from './types.ts';

const near = (a: number, b: number, eps = 1e-6) => assert.ok(Math.abs(a - b) < eps, `${a} !≈ ${b}`);

const obj = (id: string, x: number, y: number, w: number, h: number, rotation = 0, locked = false): Obj => ({
  id,
  frame: { x, y, w, h },
  rotation: rotation || undefined,
  locked: locked || undefined,
  kind: { type: 'shape' },
});

test('hit-testing picks the topmost unlocked object', () => {
  const list = [obj('below', 0, 0, 100, 100), obj('top', 50, 50, 100, 100), obj('locked', 60, 60, 20, 20, 0, true)];
  assert.equal(hitTest(list, 10, 10)?.id, 'below');
  assert.equal(hitTest(list, 70, 70)?.id, 'top', 'locked objects are skipped');
  assert.equal(hitTest(list, 500, 500), null);
});

test('hit-testing respects rotation', () => {
  // A 100x20 bar rotated 90° around its centre becomes a vertical bar.
  const bar = obj('bar', 0, 40, 100, 20, 90);
  assert.ok(pointInObject(bar, 50, 5), 'inside the rotated (vertical) bar');
  assert.ok(!pointInObject(bar, 5, 50), 'where the unrotated bar used to be');
});

test('resizing an unrotated object moves only the dragged edges', () => {
  const r = resizeRect({ x: 100, y: 100, w: 200, h: 100 }, 0, 'se', 400, 250);
  assert.deepEqual(r, { x: 100, y: 100, w: 300, h: 150 });
  const w = resizeRect({ x: 100, y: 100, w: 200, h: 100 }, 0, 'w', 50, 0);
  assert.deepEqual(w, { x: 50, y: 100, w: 250, h: 100 });
});

test('a rotated object keeps its opposite corner fixed in page space', () => {
  const orig = { x: 100, y: 100, w: 200, h: 100 };
  const rot = 30;
  // Anchor = the north-west corner after rotation.
  const c = { x: 200, y: 150 };
  const before = rotateAround(orig.x, orig.y, c.x, c.y, rot);
  // Drag the south-east handle somewhere else (in page coordinates).
  const target = rotateAround(orig.x + orig.w + 40, orig.y + orig.h + 30, c.x, c.y, rot);
  const r = resizeRect(orig, rot, 'se', target.x, target.y);
  near(r.w, 240);
  near(r.h, 130);
  const c2 = { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  const after = rotateAround(r.x, r.y, c2.x, c2.y, rot);
  near(after.x, before.x);
  near(after.y, before.y);
});

test('shift keeps the aspect ratio and the minimum size is enforced', () => {
  const r = resizeRect({ x: 0, y: 0, w: 200, h: 100 }, 0, 'se', 400, 130, { keepAspect: true });
  near(r.w / r.h, 2);
  const tiny = resizeRect({ x: 0, y: 0, w: 200, h: 100 }, 0, 'e', -500, 0);
  assert.equal(tiny.w, 8, 'dragging past the opposite edge clamps instead of inverting');
});

test('alt resizes from the centre', () => {
  const r = resizeRect({ x: 100, y: 100, w: 200, h: 100 }, 0, 'e', 350, 150, { fromCenter: true });
  near(r.x + r.w / 2, 200);
  near(r.w, 300);
});

test('bounds of a rotated object', () => {
  const b = aabb(obj('a', 0, 40, 100, 20, 90));
  near(b.w, 20);
  near(b.h, 100);
});

test('snapping pulls edges to nearby lines but not to far ones', () => {
  const lines = snapLines({ w: 1024, h: 768 }, [{ x: 300, y: 300, w: 100, h: 100 }]);
  const near1 = snapMove({ x: 297, y: 10, w: 50, h: 50 }, lines, 6);
  assert.equal(near1.dx, 3);
  assert.deepEqual(near1.guidesX, [300]);
  const far = snapMove({ x: 140, y: 140, w: 50, h: 50 }, lines, 6);
  assert.equal(far.dx, 0);
  assert.equal(far.dy, 0);
});

test('marquee rectangles are normalised', () => {
  assert.deepEqual(normRect(50, 80, 10, 20), { x: 10, y: 20, w: 40, h: 60 });
});
