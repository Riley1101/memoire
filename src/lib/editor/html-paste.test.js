/// <reference types="bun" />
import { describe, expect, test } from 'bun:test';
import { htmlToMarkdown } from './html-paste.js';

/** @typedef {import('./html-paste.js').HtmlNode} HtmlNode */

/**
 * @param {string} tag
 * @param {Record<string, string> | HtmlNode | string} [attrs]
 * @param {(HtmlNode | string)[]} children
 * @returns {HtmlNode}
 */
function h(tag, attrs = {}, ...children) {
  if (typeof attrs === 'string' || 'tag' in attrs || 'value' in attrs) {
    children.unshift(/** @type {HtmlNode | string} */ (attrs));
    attrs = {};
  }
  return {
    type: 'element',
    tag,
    attrs: /** @type {Record<string, string>} */ (attrs),
    children: children.map((c) => (typeof c === 'string' ? { type: 'text', value: c } : c)),
  };
}

const md = (/** @type {HtmlNode[]} */ ...nodes) => htmlToMarkdown(h('body', {}, ...nodes));

describe('htmlToMarkdown', () => {
  test('keeps headings, paragraphs and emphasis', () => {
    expect(md(h('h2', 'Part one'), h('p', 'A ', h('strong', 'bold'), ' and ', h('em', 'soft'), ' word.'))).toBe(
      '## Part one\n\nA **bold** and *soft* word.'
    );
  });

  test('keeps the spaces at an emphasis edge outside it', () => {
    expect(md(h('p', 'a', h('b', ' bold '), 'b'))).toBe('a **bold** b');
  });

  test('reads Google Docs styling, and its not-bold wrapper', () => {
    const docs = h(
      'b',
      { style: 'font-weight:normal;', id: 'docs-internal-guid-1' },
      h('p', h('span', { style: 'font-weight:700' }, 'Loud'), ' ', h('span', { style: 'font-style:italic' }, 'soft'))
    );
    expect(md(docs)).toBe('**Loud** *soft*');
  });

  test('keeps links and images', () => {
    expect(md(h('p', h('a', { href: 'https://x.org/a b' }, 'here'), h('img', { src: 'p.png', alt: 'pic' })))).toBe(
      '[here](<https://x.org/a b>)![pic](p.png)'
    );
  });

  test('drops script links', () => {
    expect(md(h('p', h('a', { href: 'javascript:alert(1)' }, 'x')))).toBe('x');
  });

  test('writes lists, nested and task lists', () => {
    expect(
      md(
        h('ul', h('li', 'one', h('ul', h('li', 'inner'))), h('li', h('input', { type: 'checkbox', checked: '' }), 'done')),
        h('ol', { start: '3' }, h('li', 'three'))
      )
    ).toBe('- one\n  - inner\n- [x] done\n\n3. three');
  });

  test('writes a code block with its language, and inline code', () => {
    expect(md(h('pre', h('code', { class: 'language-js' }, 'let a = `b`;\n')), h('p', 'run ', h('code', 'ls'))))
      .toBe('```js\nlet a = `b`;\n```\n\nrun `ls`');
  });

  test('writes a table', () => {
    expect(md(h('table', h('tr', h('th', 'A'), h('th', 'B')), h('tr', h('td', '1'), h('td', 'x|y'))))).toBe(
      '| A | B |\n| --- | --- |\n| 1 | x\\|y |'
    );
  });

  test('escapes what Markdown would read as syntax', () => {
    expect(md(h('p', '# not a heading *or* [link]'), h('p', '1. not a list'))).toBe(
      '\\# not a heading \\*or\\* \\[link\\]\n\n1\\. not a list'
    );
  });

  test('quotes a blockquote and skips scripts and styles', () => {
    expect(md(h('style', 'p{}'), h('blockquote', h('p', 'said'), h('p', 'twice')))).toBe('> said\n>\n> twice');
  });

  test('turns <br> into a hard break', () => {
    expect(md(h('p', 'line', h('br'), 'next'))).toBe('line\\\nnext');
  });
});
