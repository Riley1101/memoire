/**
 * @file Pasted HTML as Markdown, for the Rust surface: a web page, a Word or
 * Google Docs document, or another app's rich text keeps its headings, lists,
 * emphasis and links, as it does in the Milkdown editor.
 *
 * The engine takes Markdown (`insertMarkdown`), so HTML is turned into that
 * here rather than given a second parser in Rust. Only what the document model
 * can hold comes through; everything else becomes its text.
 *
 * It works on a small plain node shape (`HtmlNode`) rather than on the DOM
 * itself, so it runs under `bun test` as well as in the webview; `fromDom`
 * makes that shape from what the browser's `DOMParser` produced.
 */

/**
 * @typedef {{ type: 'text', value: string }
 *   | { type: 'element', tag: string, attrs: Record<string, string>, children: HtmlNode[] }} HtmlNode
 */

/** Elements whose content is never text the writer meant. */
const SKIP = new Set(['script', 'style', 'head', 'meta', 'link', 'title', 'template', 'noscript', 'button', 'svg']);

/** Elements that start a block of their own. */
const BLOCK = new Set([
  'p', 'div', 'section', 'article', 'main', 'header', 'footer', 'aside', 'nav', 'figure', 'figcaption',
  'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'blockquote', 'ul', 'ol', 'li', 'pre', 'hr', 'table', 'dl', 'dt', 'dd',
  'address', 'body', 'html',
]);

/**
 * The node shape from a DOM node.
 * @param {Node} node
 * @returns {HtmlNode | null}
 */
export function fromDom(node) {
  if (node.nodeType === 3) return { type: 'text', value: node.nodeValue ?? '' };
  if (node.nodeType !== 1) return null;
  const element = /** @type {Element} */ (node);
  /** @type {Record<string, string>} */
  const attrs = {};
  for (const { name, value } of Array.from(element.attributes)) attrs[name] = value;
  /** @type {HtmlNode[]} */
  const children = [];
  for (const child of Array.from(element.childNodes)) {
    const converted = fromDom(child);
    if (converted) children.push(converted);
  }
  return { type: 'element', tag: element.tagName.toLowerCase(), attrs, children };
}

/**
 * Markdown for a parsed HTML fragment, or '' when it holds no text.
 * @param {HtmlNode} root
 */
export function htmlToMarkdown(root) {
  return blocks(root.type === 'element' ? root.children : [root])
    .join('\n\n')
    .trim();
}

/** @param {HtmlNode} node @param {string} tag */
const is = (node, tag) => node.type === 'element' && node.tag === tag;

/** @param {Extract<HtmlNode, { type: 'element' }>} node */
function style(node) {
  return (node.attrs.style ?? '').toLowerCase();
}

/**
 * Bold by tag or by style. Google Docs wraps a whole paste in a `<b>` styled
 * `font-weight:normal`, which is not bold.
 * @param {Extract<HtmlNode, { type: 'element' }>} node
 */
function isBold(node) {
  const css = style(node);
  if (/font-weight:\s*(normal|[1-5]00)\b/.test(css)) return false;
  return node.tag === 'strong' || node.tag === 'b' || /font-weight:\s*(bold|[6-9]00)\b/.test(css);
}

/** @param {Extract<HtmlNode, { type: 'element' }>} node */
function isItalic(node) {
  const css = style(node);
  if (/font-style:\s*normal\b/.test(css)) return false;
  return node.tag === 'em' || node.tag === 'i' || /font-style:\s*italic\b/.test(css);
}

/** @param {Extract<HtmlNode, { type: 'element' }>} node */
function isStrike(node) {
  return ['s', 'del', 'strike'].includes(node.tag) || /text-decoration[^;]*line-through/.test(style(node));
}

/**
 * The blocks in a list of nodes, as Markdown blocks. Inline content between
 * blocks becomes a paragraph.
 * @param {HtmlNode[]} nodes
 * @returns {string[]}
 */
function blocks(nodes) {
  /** @type {string[]} */
  const out = [];
  /** @type {HtmlNode[]} */
  let pending = [];
  const flush = () => {
    const text = paragraph(pending);
    if (text) out.push(text);
    pending = [];
  };
  for (const node of nodes) {
    if (node.type === 'element' && SKIP.has(node.tag)) continue;
    if (node.type === 'element' && BLOCK.has(node.tag)) {
      flush();
      out.push(...block(node));
    } else if (is(node, 'br') && pending.length === 0) {
      // A <br> between blocks is spacing, not a line of its own.
    } else {
      pending.push(node);
    }
  }
  flush();
  return out;
}

/** @param {HtmlNode[]} nodes */
function paragraph(nodes) {
  const text = inline(nodes).replace(/^[ \t]+|[ \t]+$/gm, '').replace(/^\\\n|\\\n$/g, '');
  return text.trim() ? escapeLineStart(text) : '';
}

/**
 * @param {Extract<HtmlNode, { type: 'element' }>} node
 * @returns {string[]}
 */
function block(node) {
  const { tag } = node;
  if (/^h[1-6]$/.test(tag)) {
    const text = inline(node.children).replace(/\s*\\\n\s*/g, ' ').trim();
    return text ? [`${'#'.repeat(Number(tag[1]))} ${text}`] : [];
  }
  if (tag === 'hr') return ['---'];
  if (tag === 'pre') return [codeBlock(node)];
  if (tag === 'blockquote') {
    const inner = blocks(node.children).join('\n\n');
    return inner ? [inner.replace(/^/gm, '> ').replace(/^> $/gm, '>')] : [];
  }
  if (tag === 'ul' || tag === 'ol') return [list(node)];
  if (tag === 'table') return [table(node)];
  return blocks(node.children);
}

/** @param {Extract<HtmlNode, { type: 'element' }>} node */
function codeBlock(node) {
  const code = node.children.find((child) => is(child, 'code'));
  const source = code && code.type === 'element' ? code : node;
  const language = /(?:^|\s)(?:language|lang)-([\w+-]+)/.exec(source.attrs.class ?? '')?.[1] ?? '';
  const text = textOf(source).replace(/\n$/, '');
  const fence = '`'.repeat(Math.max(3, longestRun(text, '`') + 1));
  return `${fence}${language}\n${text}\n${fence}`;
}

/** @param {Extract<HtmlNode, { type: 'element' }>} node */
function list(node) {
  const ordered = node.tag === 'ol';
  let number = Number(node.attrs.start ?? 1) || 1;
  /** @type {string[]} */
  const items = [];
  for (const item of node.children) {
    if (item.type !== 'element') continue;
    if (item.tag === 'ul' || item.tag === 'ol') {
      // A list nested straight in a list, as some editors write it: it belongs
      // to the item before.
      const nested = list(item).replace(/^/gm, '   ');
      if (items.length) items[items.length - 1] += `\n${nested}`;
      continue;
    }
    if (item.tag !== 'li') continue;
    const box = findCheckbox(item);
    const marker = ordered ? `${number++}. ` : '- ';
    const task = box ? (box.attrs.checked !== undefined ? '[x] ' : '[ ] ') : '';
    const body = blocks(item.children.filter((child) => child !== box)).join('\n');
    const pad = ' '.repeat(marker.length);
    items.push(marker + task + body.replace(/\n/g, `\n${pad}`).replace(/\n\s+$/gm, '\n'));
  }
  return items.join('\n');
}

/** @param {Extract<HtmlNode, { type: 'element' }>} item */
function findCheckbox(item) {
  for (const child of item.children) {
    if (child.type === 'element' && child.tag === 'input' && child.attrs.type === 'checkbox') return child;
    if (child.type === 'element' && child.tag === 'p') {
      const inner = child.children.find(
        (c) => c.type === 'element' && c.tag === 'input' && c.attrs.type === 'checkbox'
      );
      if (inner && inner.type === 'element') return inner;
    }
  }
  return null;
}

/** @param {Extract<HtmlNode, { type: 'element' }>} node */
function table(node) {
  /** @type {string[][]} */
  const rows = [];
  /** @param {HtmlNode} n */
  const walk = (n) => {
    if (n.type !== 'element') return;
    if (n.tag === 'tr') {
      rows.push(
        n.children
          .filter((c) => is(c, 'td') || is(c, 'th'))
          .map((c) =>
            c.type === 'element'
              ? inline(c.children).replace(/\s*\\\n\s*/g, ' ').replace(/\|/g, '\\|').trim()
              : ''
          )
      );
      return;
    }
    n.children.forEach(walk);
  };
  walk(node);
  if (rows.length === 0) return '';
  const width = Math.max(...rows.map((row) => row.length));
  const line = (/** @type {string[]} */ row) =>
    `| ${Array.from({ length: width }, (_, i) => row[i] ?? '').join(' | ')} |`;
  return [line(rows[0]), `| ${Array(width).fill('---').join(' | ')} |`, ...rows.slice(1).map(line)].join('\n');
}

/**
 * Inline content as Markdown: emphasis, links, code, images and line breaks.
 * Whitespace is collapsed the way the browser would draw it.
 * @param {HtmlNode[]} nodes
 * @returns {string}
 */
function inline(nodes) {
  let out = '';
  for (const node of nodes) {
    if (node.type === 'text') {
      out += escapeText(node.value.replace(/\s+/g, ' '));
      continue;
    }
    if (SKIP.has(node.tag)) continue;
    if (node.tag === 'br') {
      out += '\\\n';
      continue;
    }
    if (node.tag === 'img') {
      const src = node.attrs.src ?? '';
      if (src) out += `![${escapeText(node.attrs.alt ?? '')}](${destination(src)})`;
      continue;
    }
    if (node.tag === 'code') {
      const text = textOf(node).replace(/\s+/g, ' ');
      if (text) {
        const ticks = '`'.repeat(longestRun(text, '`') + 1);
        const pad = text.startsWith('`') || text.endsWith('`') ? ' ' : '';
        out += `${ticks}${pad}${text}${pad}${ticks}`;
      }
      continue;
    }
    let inner = inline(node.children);
    if (node.tag === 'a' && node.attrs.href && !node.attrs.href.startsWith('javascript:')) {
      inner = inner.trim() ? `[${inner}](${destination(node.attrs.href)})` : '';
    }
    if (isStrike(node)) inner = wrap(inner, '~~');
    if (isItalic(node)) inner = wrap(inner, '*');
    if (isBold(node)) inner = wrap(inner, '**');
    out += inner;
  }
  return out;
}

/**
 * Wraps text in an emphasis marker, keeping the spaces at either end outside
 * it — `** bold**` is not bold in Markdown.
 * @param {string} text
 * @param {string} marker
 */
function wrap(text, marker) {
  const match = /^(\s*)([\s\S]*?)(\s*)$/.exec(text);
  if (!match || !match[2]) return text;
  return `${match[1]}${marker}${match[2]}${marker}${match[3]}`;
}

/** A link or image destination, in angle brackets when it has spaces or parentheses. @param {string} url */
function destination(url) {
  return /[\s()<>]/.test(url) ? `<${url.replace(/[<>]/g, encodeURIComponent)}>` : url;
}

/** Text that Markdown would otherwise read as syntax. @param {string} text */
function escapeText(text) {
  return text.replace(/[\\`*_[\]<]/g, '\\$&');
}

/**
 * A paragraph's first characters, where Markdown would read a heading, a
 * quote, a list or a rule.
 * @param {string} text
 */
function escapeLineStart(text) {
  return text
    .replace(/^([#>+-])/, '\\$1')
    .replace(/^(\d+)([.)])/, '$1\\$2');
}

/** All the text under a node, verbatim. @param {HtmlNode} node @returns {string} */
function textOf(node) {
  if (node.type === 'text') return node.value;
  if (node.tag === 'br') return '\n';
  return node.children.map(textOf).join('');
}

/** @param {string} text @param {string} character */
function longestRun(text, character) {
  let longest = 0;
  let run = 0;
  for (const c of text) {
    run = c === character ? run + 1 : 0;
    longest = Math.max(longest, run);
  }
  return longest;
}
