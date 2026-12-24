import { interpret, type Interpretation, type SchemaInput, type Slot } from './interpret';

/**
 * Which slot of the app shell each document goes in (M20.3). Pure.
 *
 * A drawn document goes where its view says. A document shown as JSON has no view to
 * say, so it goes in `main`: it is the one place sure to be on screen, and a document
 * that cannot be drawn is still the work's content. Within a slot, documents keep the
 * order they were given in.
 */
export type PlacedDocument = {
  readonly key: string;
  readonly schemaId: string;
  readonly bodyJson: string;
  readonly schema: SchemaInput | undefined;
};

export type Placed = {
  readonly key: string;
  readonly schemaId: string;
  readonly result: Interpretation;
};

export type Placement = Readonly<Record<Slot, readonly Placed[]>>;

export function placeDocuments(documents: readonly PlacedDocument[]): Placement {
  const placement: Record<Slot, Placed[]> = { main: [], side: [], composer: [] };
  for (const document of documents) {
    const result = interpret(document, document.schema);
    const slot: Slot = result.kind === 'view' ? result.slot : 'main';
    placement[slot].push({ key: document.key, schemaId: document.schemaId, result });
  }
  return placement;
}
