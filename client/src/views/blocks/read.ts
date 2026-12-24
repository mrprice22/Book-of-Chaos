/**
 * What a generic display block (M20.1) makes of the value a view manifest points it at.
 *
 * A document is JSON the integration wrote, and the core never checked it. The manifest
 * interpreter (M20.2) checks it against its registered schema first, but a schema can
 * leave a field optional or loose, so every block still reads its value as `unknown`
 * and says which of three things it found:
 *
 * - `ok`: something to draw.
 * - `empty`: nothing there (absent, null, or an empty list). Not a fault: a sheet with
 *   no tags yet is ordinary.
 * - `unreadable`: something of the wrong shape, such as a string where a list belongs.
 *   That is the integration's bug, and the block says so rather than guessing.
 *
 * None of this knows what kind of work it is reading.
 */
export type Read<T> =
  | { readonly kind: 'ok'; readonly value: T }
  | { readonly kind: 'empty' }
  | { readonly kind: 'unreadable' };

const ok = <T>(value: T): Read<T> => ({ kind: 'ok', value });
const empty: Read<never> = { kind: 'empty' };
const unreadable: Read<never> = { kind: 'unreadable' };

function isRecord(value: unknown): value is Readonly<Record<string, unknown>> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/**
 * Any JSON value as one line of text. A string is itself and a number or boolean its
 * usual spelling. An object or a list is shown as compact JSON: a manifest that points
 * a text block at a whole document still shows the reader something true.
 */
export function readText(value: unknown): Read<string> {
  if (value === undefined || value === null) return empty;
  if (typeof value === 'string') return value === '' ? empty : ok(value);
  if (typeof value === 'number' || typeof value === 'boolean') return ok(String(value));
  return ok(JSON.stringify(value));
}

/** A list: an array, each entry shown as text. */
export function readList(value: unknown): Read<readonly string[]> {
  if (value === undefined || value === null) return empty;
  if (!Array.isArray(value)) return unreadable;
  if (value.length === 0) return empty;
  return ok(value.map(text));
}

/** An entry with nothing in it (null, "") is an empty line, not a missing one. */
function text(value: unknown): string {
  const read = readText(value);
  return read.kind === 'ok' ? read.value : '';
}

/** Tags: an array of short strings. Numbers are allowed; anything else is not a tag. */
export function readTags(value: unknown): Read<readonly string[]> {
  if (value === undefined || value === null) return empty;
  if (!Array.isArray(value)) return unreadable;
  if (!value.every((tag) => typeof tag === 'string' || typeof tag === 'number')) {
    return unreadable;
  }
  const tags = value.map(String).filter((tag) => tag !== '');
  return tags.length === 0 ? empty : ok(tags);
}

/** A track: a row of boxes, each marked (`true`) or not (`false`). */
export function readTrack(value: unknown): Read<readonly boolean[]> {
  if (value === undefined || value === null) return empty;
  if (!Array.isArray(value)) return unreadable;
  if (!value.every((box) => typeof box === 'boolean')) return unreadable;
  return value.length === 0 ? empty : ok(value);
}

export type Countdown = { readonly current: number; readonly max?: number };

/**
 * A countdown: a number, or `{ "current": n, "max": m }`. A max below zero, or a
 * current that is not a finite number, is unreadable. A current above its max is
 * shown as it is: the block draws the document, it does not correct it.
 */
export function readCountdown(value: unknown): Read<Countdown> {
  if (value === undefined || value === null) return empty;
  if (typeof value === 'number') {
    return Number.isFinite(value) ? ok({ current: value }) : unreadable;
  }
  if (!isRecord(value)) return unreadable;
  const { current, max } = value;
  if (typeof current !== 'number' || !Number.isFinite(current)) return unreadable;
  if (max === undefined) return ok({ current });
  if (typeof max !== 'number' || !Number.isFinite(max) || max < 0) return unreadable;
  return ok({ current, max });
}

export type GraphNode = { readonly id: string; readonly label: string };
export type GraphEdge = {
  readonly from: string;
  readonly to: string;
  readonly label?: string;
};
export type Graph = {
  readonly nodes: readonly GraphNode[];
  readonly edges: readonly GraphEdge[];
};

/**
 * A graph from two arrays. A node is a string (its id and its label) or
 * `{ "id": "...", "label": "..." }`, the label optional. An edge is
 * `{ "from": id, "to": id, "label": "..." }`, the label optional. Ids may be strings
 * or numbers. An edge naming a node that is not in the list is dropped, as the
 * knowledge map drops a prerequisite outside its book, rather than drawn to nothing.
 * A node listed twice keeps its first entry.
 */
export function readGraph(nodes: unknown, edges: unknown): Read<Graph> {
  if (
    (nodes === undefined || nodes === null) &&
    (edges === undefined || edges === null)
  ) {
    return empty;
  }
  const nodeList = nodes === undefined || nodes === null ? [] : nodes;
  const edgeList = edges === undefined || edges === null ? [] : edges;
  if (!Array.isArray(nodeList) || !Array.isArray(edgeList)) return unreadable;

  const readNodes: GraphNode[] = [];
  const seen = new Set<string>();
  for (const node of nodeList) {
    const read = readGraphNode(node);
    if (read === undefined) return unreadable;
    if (seen.has(read.id)) continue;
    seen.add(read.id);
    readNodes.push(read);
  }

  const readEdges: GraphEdge[] = [];
  for (const edge of edgeList) {
    if (!isRecord(edge)) return unreadable;
    const from = readId(edge.from);
    const to = readId(edge.to);
    if (from === undefined || to === undefined) return unreadable;
    if (edge.label !== undefined && typeof edge.label !== 'string') return unreadable;
    if (!seen.has(from) || !seen.has(to)) continue;
    readEdges.push(
      edge.label === undefined || edge.label === ''
        ? { from, to }
        : { from, to, label: edge.label },
    );
  }

  return readNodes.length === 0 ? empty : ok({ nodes: readNodes, edges: readEdges });
}

function readId(value: unknown): string | undefined {
  if (typeof value === 'string' && value !== '') return value;
  if (typeof value === 'number' && Number.isFinite(value)) return String(value);
  return undefined;
}

function readGraphNode(node: unknown): GraphNode | undefined {
  const bare = readId(node);
  if (bare !== undefined) return { id: bare, label: bare };
  if (!isRecord(node)) return undefined;
  const id = readId(node.id);
  if (id === undefined) return undefined;
  if (node.label === undefined) return { id, label: id };
  if (typeof node.label !== 'string') return undefined;
  return { id, label: node.label === '' ? id : node.label };
}
