/// <reference types="bun" />
import { describe, expect, test } from 'bun:test';
import { indexBlocks, LEAF } from './doc-index.js';

/** @param {string} text @returns {import('$lib/rust-editor.js').EditorRun} */
const text = (text) => ({ type: 'text', text, length: text.length });

/** @type {import('$lib/rust-editor.js').EditorBlock[]} */
const blocks = [
  { id: 1, kind: 'heading', level: 1, runs: [text('Title')] },
  {
    id: 2,
    kind: 'quote',
    children: [{ id: 3, kind: 'paragraph', runs: [text('a'), { type: 'break', length: 1 }, text('b')] }],
  },
  { id: 4, kind: 'thematicBreak' },
  { id: 5, kind: 'codeBlock', text: 'x = 1' },
];

describe('indexBlocks', () => {
  const index = indexBlocks(blocks);

  test('writes textblocks in order, joined by line breaks, atoms as LEAF', () => {
    expect(index.text).toBe(`Title\na${LEAF}b\nx = 1`);
  });

  test('maps engine positions to offsets and back', () => {
    expect(index.offsetOf({ block: 3, offset: 2 })).toBe(8);
    expect(index.positionAt(8)).toEqual({ block: 3, offset: 2 });
    expect(index.offsetOf({ block: 4, offset: 0 })).toBeNull();
  });

  test('puts a block break at the end of the block before', () => {
    expect(index.positionAt(5)).toEqual({ block: 1, offset: 5 });
  });

  test('splits a range into one per block', () => {
    expect(index.ranges(3, 8)).toEqual([
      { block: 1, start: 3, end: 5 },
      { block: 3, start: 0, end: 2 },
    ]);
  });
});
