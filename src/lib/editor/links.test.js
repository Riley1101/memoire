/// <reference types="bun" />
import { describe, expect, test } from 'bun:test';
import { linkAt, hrefWithin, normalizeHref } from './links.js';

/**
 * @param {string} text @param {string} [href] @param {string[]} [marks]
 * @returns {import('$lib/rust-editor.js').EditorRun}
 */
const run = (text, href, marks) => ({ type: 'text', text, length: text.length, href, marks });

describe('linkAt', () => {
  const runs = [run('see '), run('the ', 'https://a'), run('site', 'https://a', ['bold']), run(' now')];

  test('spans every run of one link, formatting and all', () => {
    expect(linkAt(runs, 6)).toEqual({ start: 4, end: 12, href: 'https://a' });
  });

  test('counts a caret at either edge as in the link', () => {
    expect(linkAt(runs, 4)?.start).toBe(4);
    expect(linkAt(runs, 12)?.end).toBe(12);
  });

  test('is null away from a link', () => {
    expect(linkAt(runs, 2)).toBeNull();
    expect(linkAt(runs, 14)).toBeNull();
  });

  test('keeps neighbouring links apart', () => {
    const two = [run('a', 'x'), run('b', 'y')];
    expect(linkAt(two, 0)).toEqual({ start: 0, end: 1, href: 'x' });
  });

  test('finds a link that ends the block', () => {
    expect(linkAt([run('hi '), run('end', 'z')], 6)).toEqual({ start: 3, end: 6, href: 'z' });
  });
});

describe('hrefWithin', () => {
  test('finds a link overlapping the range', () => {
    expect(hrefWithin([run('ab'), run('cd', 'u')], 1, 3)).toBe('u');
    expect(hrefWithin([run('ab'), run('cd', 'u')], 0, 2)).toBe('');
  });
});

describe('normalizeHref', () => {
  test('adds what a bare address is missing', () => {
    expect(normalizeHref('example.com')).toBe('https://example.com');
    expect(normalizeHref('me@example.com')).toBe('mailto:me@example.com');
    expect(normalizeHref('memorie://doc/a.md')).toBe('memorie://doc/a.md');
    expect(normalizeHref('  ')).toBe('');
  });
});
