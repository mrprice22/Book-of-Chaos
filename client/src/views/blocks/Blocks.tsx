import { useState, type ReactNode } from 'react';
import { t } from '../../i18n';
import { KnowledgeMap } from '../../map/KnowledgeMap';
import { graphSource } from './graphSource';
import { readImage } from './imageSource';
import {
  readCountdown,
  readGraph,
  readList,
  readTags,
  readText,
  readTrack,
  type Read,
} from './read';

/**
 * The generic display blocks (M20.1), one per block of the view manifest
 * (`docs/contracts/integration/view-manifest.schema.json`). The manifest interpreter
 * (M20.2) resolves each block's JSON Pointers and hands the values here.
 *
 * A label is the integration's content, like a book's text, so it is shown as given and
 * does not go through `t()`. Everything the blocks say for themselves does. Values are
 * rendered as text by React, never as HTML. No block knows what kind of work it draws.
 */

type Labelled = { readonly label?: string };

function Frame({
  block,
  label,
  children,
}: Labelled & { readonly block: string; readonly children: ReactNode }) {
  return (
    <section className={`view-block view-block-${block}`}>
      {label !== undefined && <h4 className="view-block-label">{label}</h4>}
      {children}
    </section>
  );
}

/** What a block shows instead of its value when the read found nothing to draw. */
function Notice({ read }: { readonly read: Read<unknown> }) {
  if (read.kind === 'ok') return null;
  return (
    <p className="view-block-notice">
      {t(read.kind === 'empty' ? 'view.block.empty' : 'view.block.unreadable')}
    </p>
  );
}

/** A heading: the manifest's fixed text, or a field's value. */
export function HeadingBlock({ value }: { readonly value: unknown }) {
  const read = readText(value);
  if (read.kind !== 'ok') return <Notice read={read} />;
  return <h3 className="view-block view-block-heading">{read.value}</h3>;
}

/** A paragraph: the manifest's fixed text, or a field's value. */
export function TextBlock({ label, value }: Labelled & { readonly value: unknown }) {
  const read = readText(value);
  return (
    <Frame block="text" label={label}>
      {read.kind === 'ok' ? (
        <p className="view-text">{read.value}</p>
      ) : (
        <Notice read={read} />
      )}
    </Frame>
  );
}

export type FieldItem = { readonly label: string; readonly value: unknown };

/** A key-value stat block. */
export function FieldsBlock({
  label,
  items,
}: Labelled & { readonly items: readonly FieldItem[] }) {
  return (
    <Frame block="fields" label={label}>
      <dl className="view-fields">
        {items.map((item, index) => {
          const read = readText(item.value);
          return (
            <div key={index} className="view-field">
              <dt>{item.label}</dt>
              <dd>{read.kind === 'ok' ? read.value : t('view.fields.noValue')}</dd>
            </div>
          );
        })}
      </dl>
    </Frame>
  );
}

/** A list: one entry per item of an array. */
export function ListBlock({ label, value }: Labelled & { readonly value: unknown }) {
  const read = readList(value);
  return (
    <Frame block="list" label={label}>
      {read.kind === 'ok' ? (
        <ul className="view-list">
          {read.value.map((entry, index) => (
            <li key={index}>{entry}</li>
          ))}
        </ul>
      ) : (
        <Notice read={read} />
      )}
    </Frame>
  );
}

/** Tags: an array of short strings, drawn as chips. */
export function TagsBlock({ label, value }: Labelled & { readonly value: unknown }) {
  const read = readTags(value);
  return (
    <Frame block="tags" label={label}>
      {read.kind === 'ok' ? (
        <ul className="view-tags">
          {read.value.map((tag, index) => (
            <li key={index} className="view-tag">
              {tag}
            </li>
          ))}
        </ul>
      ) : (
        <Notice read={read} />
      )}
    </Frame>
  );
}

/**
 * A track: a row of boxes, some marked. The boxes are drawn, and the row is read out
 * as one sentence ("2 of 4 marked"), since a screen reader has no use for each box.
 */
export function TrackBlock({ label, value }: Labelled & { readonly value: unknown }) {
  const read = readTrack(value);
  if (read.kind !== 'ok') {
    return (
      <Frame block="track" label={label}>
        <Notice read={read} />
      </Frame>
    );
  }
  const marked = read.value.filter(Boolean).length;
  return (
    <Frame block="track" label={label}>
      <div
        className="view-track"
        role="img"
        aria-label={t('view.track.summary', { marked, total: read.value.length })}
      >
        {read.value.map((isMarked, index) => (
          <span
            key={index}
            className={
              isMarked ? 'view-track-box view-track-box-marked' : 'view-track-box'
            }
          />
        ))}
      </div>
    </Frame>
  );
}

/** A countdown: a number, or a current value against a maximum, drawn as a meter. */
export function CountdownBlock({ label, value }: Labelled & { readonly value: unknown }) {
  const read = readCountdown(value);
  if (read.kind !== 'ok') {
    return (
      <Frame block="countdown" label={label}>
        <Notice read={read} />
      </Frame>
    );
  }
  const { current, max } = read.value;
  return (
    <Frame block="countdown" label={label}>
      {max === undefined ? (
        <p className="view-countdown">{String(current)}</p>
      ) : (
        <p className="view-countdown">
          <meter min={0} max={max} value={current} aria-hidden="true" />{' '}
          <span>{t('view.countdown.ofMax', { current, max })}</span>
        </p>
      )}
    </Frame>
  );
}

/** A graph of nodes and edges, drawn by the knowledge map's Mermaid renderer. */
export function GraphBlock({
  label,
  nodes,
  edges,
}: Labelled & { readonly nodes: unknown; readonly edges: unknown }) {
  const read = readGraph(nodes, edges);
  // The source is a string, and `KnowledgeMap` redraws only when its text changes, so
  // a panel re-rendering around an unchanged graph does not make Mermaid lay it out again.
  return (
    <Frame block="graph" label={label}>
      {read.kind === 'ok' ? (
        <KnowledgeMap source={graphSource(read.value)} />
      ) : (
        <Notice read={read} />
      )}
    </Frame>
  );
}

/**
 * A picture (put in v0.3 by the owner on 2026-12-24). Only a source `safeImageSource`
 * allows reaches the DOM. Its alt text is the document's, then the block's label;
 * with neither, the picture is marked decorative rather than given a made-up name.
 */
export function ImageBlock({ label, value }: Labelled & { readonly value: unknown }) {
  const read = readImage(value);
  const [failedSrc, setFailedSrc] = useState<string | undefined>(undefined);
  if (read.kind !== 'ok') {
    return (
      <Frame block="image" label={label}>
        <Notice read={read} />
      </Frame>
    );
  }
  const { src, alt } = read.value;
  return (
    <Frame block="image" label={label}>
      {failedSrc === src ? (
        <p className="view-block-notice">{t('view.image.failed')}</p>
      ) : (
        <img
          className="view-image"
          src={src}
          alt={alt ?? label ?? ''}
          loading="lazy"
          decoding="async"
          referrerPolicy="no-referrer"
          onError={() => setFailedSrc(src)}
        />
      )}
    </Frame>
  );
}
