import { Validator, type Schema, type SchemaDraft } from '@cfworker/json-schema';
import type { FieldItem } from './blocks/Blocks';

/**
 * The manifest interpreter (M20.2): one document, its registered schema and its view
 * manifest in, and out either the blocks to draw or the reason it is shown as JSON.
 *
 * Pure, and knows nothing of any kind of work. The server never reads a document
 * (docs/v0.3-scope.md), so this is the first place one is checked against its schema.
 * A document that fails, or has no view, is still shown, as read-only JSON: a reader
 * sees what is there, and an integration's author sees why it is not drawn.
 */

export const SLOTS = ['main', 'side', 'composer'] as const;
export type Slot = (typeof SLOTS)[number];

type Labelled = { readonly label?: string };

/** One manifest block, its pointers resolved to the values they name. */
export type ResolvedBlock =
  | { readonly block: 'heading'; readonly value: unknown }
  | (Labelled & { readonly block: 'text'; readonly value: unknown })
  | (Labelled & { readonly block: 'fields'; readonly items: readonly FieldItem[] })
  | (Labelled & {
      readonly block: 'list' | 'tags' | 'track' | 'countdown' | 'image';
      readonly value: unknown;
    })
  | (Labelled & {
      readonly block: 'graph';
      readonly nodes: unknown;
      readonly edges: unknown;
    });

/**
 * Why a document is shown as JSON:
 * - `notJson`: its body does not parse.
 * - `noSchema`: no schema of its id has reached this client.
 * - `badSchema`: the registered schema cannot be used to check anything.
 * - `failsSchema`: the document does not match its schema.
 * - `noView`: the schema was registered without a view.
 * - `badView`: the view cannot be read by this client.
 */
export type JsonReason =
  'notJson' | 'noSchema' | 'badSchema' | 'failsSchema' | 'noView' | 'badView';

export type Interpretation =
  | {
      readonly kind: 'view';
      readonly slot: Slot;
      readonly blocks: readonly ResolvedBlock[];
    }
  | { readonly kind: 'json'; readonly reason: JsonReason; readonly text: string };

export type DocumentInput = { readonly bodyJson: string };
export type SchemaInput = {
  readonly jsonSchema: string;
  readonly viewManifest: string | undefined;
};

export function interpret(
  document: DocumentInput,
  schema: SchemaInput | undefined,
): Interpretation {
  let body: unknown;
  try {
    body = JSON.parse(document.bodyJson);
  } catch {
    return { kind: 'json', reason: 'notJson', text: document.bodyJson };
  }
  const asJson = (reason: JsonReason): Interpretation => ({
    kind: 'json',
    reason,
    text: JSON.stringify(body, null, 2),
  });

  if (schema === undefined) return asJson('noSchema');
  const check = checkAgainstSchema(schema.jsonSchema, body);
  if (check !== 'valid') return asJson(check);
  if (schema.viewManifest === undefined) return asJson('noView');
  const manifest = parseManifest(schema.viewManifest);
  if (manifest === undefined) return asJson('badView');
  return {
    kind: 'view',
    slot: manifest.slot,
    blocks: resolveBlocks(manifest.blocks, body),
  };
}

// ---------------------------------------------------------------------------
// The schema check
// ---------------------------------------------------------------------------

/**
 * The draft a schema names in `$schema`, defaulting to 2020-12, the contract's own.
 * The validator interprets a schema rather than compiling it to code, which matters
 * here: the schema is an integration's data, run in every viewer's browser.
 */
export function schemaDraft(schema: unknown): SchemaDraft {
  const uri =
    typeof schema === 'object' && schema !== null && '$schema' in schema
      ? String(schema.$schema)
      : '';
  if (uri.includes('draft-04')) return '4';
  if (uri.includes('draft-07')) return '7';
  if (uri.includes('2019-09')) return '2019-09';
  return '2020-12';
}

export function checkAgainstSchema(
  jsonSchema: string,
  body: unknown,
): 'valid' | 'badSchema' | 'failsSchema' {
  let schema: unknown;
  try {
    schema = JSON.parse(jsonSchema);
  } catch {
    return 'badSchema';
  }
  if (typeof schema === 'boolean') return schema ? 'valid' : 'failsSchema';
  if (typeof schema !== 'object' || schema === null || Array.isArray(schema)) {
    return 'badSchema';
  }
  try {
    const validator = new Validator(schema as Schema, schemaDraft(schema));
    return validator.validate(body).valid ? 'valid' : 'failsSchema';
  } catch {
    // An unresolvable $ref, for one. The schema is at fault, not the document.
    return 'badSchema';
  }
}

// ---------------------------------------------------------------------------
// JSON Pointers (RFC 6901)
// ---------------------------------------------------------------------------

/**
 * The value a JSON Pointer names in a document, or `undefined` if it names nothing.
 * Only a document's own keys are followed, never an inherited one such as
 * `__proto__` or `constructor`, and an array index is digits with no leading zero.
 */
export function resolvePointer(document: unknown, pointer: string): unknown {
  if (pointer === '') return document;
  if (!pointer.startsWith('/')) return undefined;
  let current: unknown = document;
  for (const raw of pointer.slice(1).split('/')) {
    const token = raw.replace(/~1/g, '/').replace(/~0/g, '~');
    if (Array.isArray(current)) {
      if (!/^(0|[1-9][0-9]*)$/.test(token)) return undefined;
      current = current[Number(token)];
    } else if (typeof current === 'object' && current !== null) {
      if (!Object.prototype.hasOwnProperty.call(current, token)) return undefined;
      current = (current as Record<string, unknown>)[token];
    } else {
      return undefined;
    }
  }
  return current;
}

// ---------------------------------------------------------------------------
// The manifest, read again on this side
// ---------------------------------------------------------------------------

/**
 * The server refused a malformed manifest on write (`rules::validate_view_manifest`),
 * but a client still reads one defensively: a manifest written for a newer block than
 * this client knows, or a hand-edited row, must fall back to JSON, not crash a panel.
 * So a manifest this function cannot read whole is not read at all.
 */
type ManifestBlock =
  | { readonly block: 'heading'; readonly text?: string; readonly field?: string }
  | (Labelled & {
      readonly block: 'text';
      readonly text?: string;
      readonly field?: string;
    })
  | (Labelled & {
      readonly block: 'fields';
      readonly items: readonly { readonly label: string; readonly field: string }[];
    })
  | (Labelled & {
      readonly block: 'list' | 'tags' | 'track' | 'countdown' | 'image';
      readonly field: string;
    })
  | (Labelled & {
      readonly block: 'graph';
      readonly nodes: string;
      readonly edges: string;
    });

export type Manifest = { readonly slot: Slot; readonly blocks: readonly ManifestBlock[] };

const VALUE_BLOCKS = ['list', 'tags', 'track', 'countdown', 'image'] as const;

export function parseManifest(text: string): Manifest | undefined {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return undefined;
  }
  if (!isRecord(raw) || raw.version !== 1) return undefined;
  const slot = SLOTS.find((s) => s === raw.slot);
  if (slot === undefined || !Array.isArray(raw.blocks) || raw.blocks.length === 0) {
    return undefined;
  }
  const blocks: ManifestBlock[] = [];
  for (const entry of raw.blocks) {
    const block = parseBlock(entry);
    if (block === undefined) return undefined;
    blocks.push(block);
  }
  return { slot, blocks };
}

function isRecord(value: unknown): value is Readonly<Record<string, unknown>> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

const isString = (value: unknown): value is string => typeof value === 'string';
const optionalString = (value: unknown) => value === undefined || isString(value);

function parseBlock(entry: unknown): ManifestBlock | undefined {
  if (!isRecord(entry)) return undefined;
  const { block, label } = entry;
  if (!optionalString(label)) return undefined;
  const labelled = isString(label) ? { label } : {};

  switch (block) {
    case 'heading':
    case 'text': {
      const { text, field } = entry;
      if (!optionalString(text) || !optionalString(field)) return undefined;
      if ((text === undefined) === (field === undefined)) return undefined;
      const source = isString(text) ? { text } : isString(field) ? { field } : {};
      return block === 'heading'
        ? { block, ...source }
        : { block, ...labelled, ...source };
    }
    case 'fields': {
      const { items } = entry;
      if (!Array.isArray(items)) return undefined;
      const parsed: { label: string; field: string }[] = [];
      for (const item of items) {
        if (!isRecord(item) || !isString(item.label) || !isString(item.field)) {
          return undefined;
        }
        parsed.push({ label: item.label, field: item.field });
      }
      return { block, ...labelled, items: parsed };
    }
    case 'graph': {
      const { nodes, edges } = entry;
      if (!isString(nodes) || !isString(edges)) return undefined;
      return { block, ...labelled, nodes, edges };
    }
    default: {
      const name = VALUE_BLOCKS.find((b) => b === block);
      if (name === undefined || !isString(entry.field)) return undefined;
      return { block: name, ...labelled, field: entry.field };
    }
  }
}

function resolveBlocks(
  blocks: readonly ManifestBlock[],
  body: unknown,
): readonly ResolvedBlock[] {
  const at = (pointer: string) => resolvePointer(body, pointer);
  return blocks.map((block): ResolvedBlock => {
    switch (block.block) {
      case 'heading':
        return { block: 'heading', value: block.text ?? at(block.field ?? '') };
      case 'text':
        return {
          block: 'text',
          label: block.label,
          value: block.text ?? at(block.field ?? ''),
        };
      case 'fields':
        return {
          block: 'fields',
          label: block.label,
          items: block.items.map((item) => ({
            label: item.label,
            value: at(item.field),
          })),
        };
      case 'graph':
        return {
          block: 'graph',
          label: block.label,
          nodes: at(block.nodes),
          edges: at(block.edges),
        };
      default:
        return { block: block.block, label: block.label, value: at(block.field) };
    }
  });
}
