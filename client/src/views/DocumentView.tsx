import { useMemo } from 'react';
import { t } from '../i18n';
import {
  CountdownBlock,
  FieldsBlock,
  GraphBlock,
  HeadingBlock,
  ImageBlock,
  ListBlock,
  TagsBlock,
  TextBlock,
  TrackBlock,
} from './blocks/Blocks';
import {
  interpret,
  type Interpretation,
  type ResolvedBlock,
  type SchemaInput,
} from './interpret';

/**
 * One node document, drawn by its registered view (M20.2), or shown as read-only JSON
 * when it has none or does not match its schema. Where the drawn blocks go (main, side
 * panel, composer) is the app shell's call (M20.3), from the manifest's slot.
 *
 * A manifest's labels are the integration's content and are shown as given. Only what
 * this component says for itself (why a document is JSON) goes through `t()`.
 */
export function DocumentView({
  document,
  schema,
}: {
  readonly document: { readonly schemaId: string; readonly bodyJson: string };
  readonly schema: SchemaInput | undefined;
}) {
  const { bodyJson, schemaId } = document;
  const jsonSchema = schema?.jsonSchema;
  const viewManifest = schema?.viewManifest;
  // The schema check is the expensive part, so it reruns only when the document, its
  // schema or its view changes, not whenever a panel around it re-renders.
  const result = useMemo(
    () =>
      interpret(
        { bodyJson },
        jsonSchema === undefined ? undefined : { jsonSchema, viewManifest },
      ),
    [bodyJson, jsonSchema, viewManifest],
  );
  return <InterpretationView schemaId={schemaId} result={result} />;
}

/** An interpretation already made, drawn. The layout (M20.3) interprets first, to place. */
export function InterpretationView({
  schemaId,
  result,
}: {
  readonly schemaId: string;
  readonly result: Interpretation;
}) {
  if (result.kind === 'json') {
    return (
      <figure className="document-json">
        <figcaption>{t(`view.json.${result.reason}`, { schemaId })}</figcaption>
        <pre>{result.text}</pre>
      </figure>
    );
  }
  return (
    <div className="document-view">
      {result.blocks.map((block, index) => (
        <Block key={index} block={block} />
      ))}
    </div>
  );
}

function Block({ block }: { readonly block: ResolvedBlock }) {
  switch (block.block) {
    case 'heading':
      return <HeadingBlock value={block.value} />;
    case 'text':
      return <TextBlock label={block.label} value={block.value} />;
    case 'fields':
      return <FieldsBlock label={block.label} items={block.items} />;
    case 'list':
      return <ListBlock label={block.label} value={block.value} />;
    case 'tags':
      return <TagsBlock label={block.label} value={block.value} />;
    case 'track':
      return <TrackBlock label={block.label} value={block.value} />;
    case 'countdown':
      return <CountdownBlock label={block.label} value={block.value} />;
    case 'image':
      return <ImageBlock label={block.label} value={block.value} />;
    case 'graph':
      return <GraphBlock label={block.label} nodes={block.nodes} edges={block.edges} />;
  }
}
