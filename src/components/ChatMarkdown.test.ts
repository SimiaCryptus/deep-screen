import { describe, expect, it } from 'vitest';
import { parseMarkdownBlocks, renderInline } from './ChatMarkdown';

describe('parseMarkdownBlocks', () => {
  it('parses headings, lists, code blocks, quotes, and tables', () => {
    const md = [
      '## Summary',
      '',
      'Here is what is running:',
      '',
      '- **Vite** on `:3000`',
      '- `cargo watch` in PTY',
      '',
      '1. Inspect environment',
      '2. Approve pending command',
      '',
      '> Note: policy defaults to ask.',
      '',
      '```bash',
      'dscr inspect .',
      '```',
      '',
      '| PID | Port |',
      '| --- | --- |',
      '| 48210 | 3000 |',
    ].join('\n');

    const blocks = parseMarkdownBlocks(md);
    expect(blocks.map((b) => b.type)).toEqual([
      'heading',
      'paragraph',
      'ul',
      'ol',
      'blockquote',
      'code',
      'table',
    ]);
    const ul = blocks[2];
    if (ul.type === 'ul') expect(ul.items).toHaveLength(2);
    const ol = blocks[3];
    if (ol.type === 'ol') {
      expect(ol.start).toBe(1);
      expect(ol.items).toHaveLength(2);
    }
    const code = blocks[5];
    if (code.type === 'code') {
      expect(code.lang).toBe('bash');
      expect(code.code).toBe('dscr inspect .');
    }
    const table = blocks[6];
    if (table.type === 'table') {
      expect(table.headers).toEqual(['PID', 'Port']);
      expect(table.rows).toEqual([['48210', '3000']]);
    }
  });

  it('sanitizes unsafe javascript: links in renderInline', () => {
    const nodes = renderInline('Click [bad](javascript:alert(1)) or [ok](https://example.com)');
    // Unsafe link degrades to plain text label; safe link becomes an anchor element
    expect(nodes.some((n) => typeof n === 'string' && n === 'bad')).toBe(true);
    const anchor = nodes.find(
      (n) => typeof n === 'object' && n !== null && 'type' in n && (n as { type: unknown }).type === 'a'
    );
    expect(anchor).toBeTruthy();
  });
});
