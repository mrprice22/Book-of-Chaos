import { readImage, safeImageSource } from './imageSource';

const PNG = 'data:image/png;base64,iVBORw0KGgo=';

describe('safeImageSource', () => {
  it.each([
    ['an https URL', 'https://example.com/a.png', 'https://example.com/a.png'],
    [
      'an https URL with a query',
      'https://example.com/a?w=2',
      'https://example.com/a?w=2',
    ],
    ['an inline PNG', PNG, PNG],
    [
      'an inline WebP',
      'data:image/webp;base64,UklGRg==',
      'data:image/webp;base64,UklGRg==',
    ],
    ['surrounding spaces, trimmed', `  ${PNG} `, PNG],
  ])('allows %s', (_why, src, expected) => {
    expect(safeImageSource(src)).toBe(expected);
  });

  it.each([
    ['plain http, mixed content on the hosted reader', 'http://example.com/a.png'],
    ['a relative URL, which reaches this app', '/api/thing.png'],
    ['a protocol-relative URL', '//example.com/a.png'],
    ['javascript', 'javascript:alert(1)'],
    ['an inline SVG', 'data:image/svg+xml;base64,PHN2Zz4='],
    ['inline HTML', 'data:text/html;base64,PGI+'],
    ['an inline picture that is not base64', 'data:image/png,rawbytes'],
    ['an inline picture with junk after it', `${PNG}"onerror="x`],
    ['a URL carrying credentials', 'https://user:pw@example.com/a.png'],
    ['a blob URL', 'blob:https://example.com/1234'],
    ['a file URL', 'file:///etc/passwd'],
    ['nothing', ''],
  ])('refuses %s', (_why, src) => {
    expect(safeImageSource(src)).toBeUndefined();
  });
});

describe('readImage', () => {
  it('takes a bare source', () => {
    expect(readImage('https://example.com/a.png')).toEqual({
      kind: 'ok',
      value: { src: 'https://example.com/a.png' },
    });
  });

  it('takes a source with its alt text', () => {
    expect(readImage({ src: PNG, alt: 'A red door' })).toEqual({
      kind: 'ok',
      value: { src: PNG, alt: 'A red door' },
    });
  });

  it.each([
    ['absent', undefined, 'empty'],
    ['null', null, 'empty'],
    ['an empty string', '', 'empty'],
    ['a refused source', 'http://example.com/a.png', 'unreadable'],
    ['a refused source inside an object', { src: 'javascript:x' }, 'unreadable'],
    ['an object with no src', { alt: 'x' }, 'unreadable'],
    ['an alt that is not text', { src: PNG, alt: 3 }, 'unreadable'],
    ['a list', [PNG], 'unreadable'],
    ['a number', 5, 'unreadable'],
  ])('reads %s', (_why, value, kind) => {
    expect(readImage(value).kind).toBe(kind);
  });
});
