/// <reference types="bun" />
import { describe, expect, test } from 'bun:test';
import { indexBlocks } from './doc-index.js';
import { locateNotes, prefixOf, editSpan, mapOffset } from './notes.js';

/** @param {number} id @param {string} text @returns {import('$lib/rust-editor.js').EditorBlock} */
const para = (id, text) => ({ id, kind: 'paragraph', runs: [{ type: 'text', text, length: text.length }] });

describe('locateNotes', () => {
  const index = indexBlocks([para(1, 'the bell rang'), para(2, 'and the bell rang again')]);

  test('prefers the place after its prefix', () => {
    const [found] = locateNotes(index, [{ id: 'n', quote: 'bell', prefix: 'and the ' }]);
    expect(index.slice(found.from - 8, found.to)).toBe('and the bell');
  });

  test('falls back to the first place the quote appears', () => {
    expect(locateNotes(index, [{ id: 'n', quote: 'bell', prefix: 'nowhere ' }])[0].from).toBe(4);
  });

  test('leaves out a note whose words are gone', () => {
    expect(locateNotes(index, [{ id: 'n', quote: 'whistle', prefix: '' }])).toEqual([]);
  });

  test('remembers the text before a note as its prefix', () => {
    expect(prefixOf(index, 22)).toBe('the bell rang\nand the ');
  });
});

describe('mapOffset', () => {
  // A note on "bell" in "the bell rang": [4, 8).
  const through = (/** @type {string} */ after) => {
    const span = editSpan('the bell rang', after);
    return [mapOffset(4, span, 'from'), mapOffset(8, span, 'to')];
  };

  test('shifts with text typed before it', () => expect(through('so the bell rang')).toEqual([7, 11]));
  test('stays put for text typed after it', () => expect(through('the bell rang out')).toEqual([4, 8]));
  test('grows with text typed inside it', () => expect(through('the beell rang')).toEqual([4, 9]));
  test('keeps text typed at its edges outside', () => {
    expect(through('the xbell rang')).toEqual([5, 9]);
    expect(through('the bellx rang')).toEqual([4, 8]);
  });
  test('shrinks to nothing when its words are deleted', () => expect(through('the  rang')).toEqual([4, 4]));
});
