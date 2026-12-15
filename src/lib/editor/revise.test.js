/// <reference types="bun" />
import { describe, expect, test } from 'bun:test';
import { diffText } from './revise.js';

describe('diffText', () => {
  test('finds a replaced word', () => {
    const [change] = diffText('the bell rang', 'the gong rang');
    expect(change.removed).toBe('bell');
    expect('the gong rang'.slice(change.addStart, change.addEnd)).toBe('gong');
  });

  test('joins words changed on both sides of one space', () => {
    expect(diffText('a red bell rang', 'a blue gong rang')).toHaveLength(1);
  });

  test('ignores a paragraph split', () => {
    expect(diffText('one two', 'one\ntwo')).toEqual([]);
  });

  test('reports an addition with nothing removed', () => {
    const [change] = diffText('rang', 'it rang');
    expect(change.removed).toBe('');
    expect(change.newEnd).toBeGreaterThan(change.newStart);
  });
});
