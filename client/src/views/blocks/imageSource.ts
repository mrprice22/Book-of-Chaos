import type { Read } from './read';

/**
 * Which pictures the image block (M20.1, put in v0.3 by the owner on 2026-12-24) will
 * show. A picture's source is a document field an integration wrote, and every viewer's
 * browser loads it, so the rule is an allowlist:
 *
 * - an absolute `https:` URL, fetched with no referrer, so the host learns nothing of
 *   which page asked; or
 * - an inline `data:image/...;base64,` picture in PNG, JPEG, GIF, WebP or AVIF, which
 *   the document's 256 KiB cap (decision 0003) bounds.
 *
 * Refused: `http:` (mixed content on the hosted reader), relative URLs (they would
 * reach this app's own origin), `javascript:` and every other scheme, and SVG, which
 * is a document format rather than a picture. A refused source is never put in the DOM.
 */
const DATA_IMAGE = /^data:image\/(png|jpeg|gif|webp|avif);base64,[A-Za-z0-9+/]+={0,2}$/;

export function safeImageSource(src: string): string | undefined {
  const trimmed = src.trim();
  if (DATA_IMAGE.test(trimmed)) return trimmed;
  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    return undefined;
  }
  if (url.protocol !== 'https:' || url.hostname === '') return undefined;
  if (url.username !== '' || url.password !== '') return undefined;
  return url.href;
}

export type Picture = { readonly src: string; readonly alt?: string };

/**
 * An image: a source string, or `{ "src": "...", "alt": "..." }`, the alt optional.
 * A source the allowlist refuses is unreadable, so the block says it cannot show the
 * picture rather than showing a broken one.
 */
export function readImage(value: unknown): Read<Picture> {
  if (value === undefined || value === null || value === '') return { kind: 'empty' };
  let src: unknown;
  let alt: unknown;
  if (typeof value === 'string') {
    src = value;
  } else if (typeof value === 'object' && !Array.isArray(value)) {
    ({ src, alt } = value as { src?: unknown; alt?: unknown });
  } else {
    return { kind: 'unreadable' };
  }
  if (typeof src !== 'string') return { kind: 'unreadable' };
  if (alt !== undefined && typeof alt !== 'string') return { kind: 'unreadable' };
  const safe = safeImageSource(src);
  if (safe === undefined) return { kind: 'unreadable' };
  return { kind: 'ok', value: alt === undefined ? { src: safe } : { src: safe, alt } };
}
