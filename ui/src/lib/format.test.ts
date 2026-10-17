// Run with: npm test
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { baseName, formatBytes, plural } from './format.ts';

test('formatBytes picks a readable unit', () => {
  assert.equal(formatBytes(0), '0 bytes');
  assert.equal(formatBytes(1023), '1023 bytes');
  assert.equal(formatBytes(1536), '1.5 KB');
  assert.equal(formatBytes(2048), '2 KB');
  assert.equal(formatBytes(41 * 1024 * 1024), '41 MB');
  assert.equal(formatBytes(560 * 1024 * 1024), '560 MB');
  assert.equal(formatBytes(3 * 1024 ** 3), '3 GB');
  assert.equal(formatBytes(-1), '');
});

test('baseName handles both path styles and trailing separators', () => {
  assert.equal(baseName('C:\\Users\\ada\\My Book.pubcoder'), 'My Book.pubcoder');
  assert.equal(baseName('/home/ada/My Book.pubcoder'), 'My Book.pubcoder');
  assert.equal(baseName('  C:\\Books\\x.iba\\ '), 'x.iba');
  assert.equal(baseName('plain.pubcoder'), 'plain.pubcoder');
  assert.equal(baseName(''), '');
});

test('plural counts and inflects', () => {
  assert.equal(plural(1, 'page'), '1 page');
  assert.equal(plural(86, 'page'), '86 pages');
  assert.equal(plural(3021, 'object'), '3,021 objects');
  assert.equal(plural(0, 'file'), '0 files');
  assert.equal(plural(2, 'warning', 'warnings'), '2 warnings');
});
