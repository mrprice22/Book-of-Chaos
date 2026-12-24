import {
  checkAgainstSchema,
  interpret,
  parseManifest,
  resolvePointer,
  schemaDraft,
} from './interpret';

const SHEET_SCHEMA = JSON.stringify({
  $schema: 'https://json-schema.org/draft/2020-12/schema',
  type: 'object',
  required: ['name'],
  properties: {
    name: { type: 'string' },
    speed: { type: 'integer' },
    tags: { type: 'array', items: { type: 'string' } },
  },
});

const SHEET_VIEW = JSON.stringify({
  version: 1,
  slot: 'side',
  blocks: [
    { block: 'heading', field: '/name' },
    { block: 'heading', text: 'Sheet' },
    { block: 'text', label: 'About', field: '/about' },
    { block: 'text', text: 'Fixed words' },
    { block: 'fields', label: 'Stats', items: [{ label: 'Speed', field: '/speed' }] },
    { block: 'tags', label: 'Tags', field: '/tags' },
    { block: 'list', field: '/missing' },
    { block: 'track', field: '/boxes' },
    { block: 'countdown', field: '/clock' },
    { block: 'image', label: 'Portrait', field: '/portrait' },
    { block: 'graph', nodes: '/map/nodes', edges: '/map/edges' },
  ],
});

const doc = (body: unknown) => ({ bodyJson: JSON.stringify(body) });

describe('interpret', () => {
  it('draws a document that matches its schema by its view, pointers resolved', () => {
    const result = interpret(
      doc({
        name: 'Ada',
        speed: 3,
        tags: ['brave'],
        boxes: [true, false],
        clock: { current: 1, max: 4 },
        portrait: 'https://example.com/a.png',
        map: { nodes: ['a'], edges: [] },
      }),
      { jsonSchema: SHEET_SCHEMA, viewManifest: SHEET_VIEW },
    );
    expect(result).toEqual({
      kind: 'view',
      slot: 'side',
      blocks: [
        { block: 'heading', value: 'Ada' },
        { block: 'heading', value: 'Sheet' },
        { block: 'text', label: 'About', value: undefined },
        { block: 'text', label: undefined, value: 'Fixed words' },
        { block: 'fields', label: 'Stats', items: [{ label: 'Speed', value: 3 }] },
        { block: 'tags', label: 'Tags', value: ['brave'] },
        { block: 'list', label: undefined, value: undefined },
        { block: 'track', label: undefined, value: [true, false] },
        { block: 'countdown', label: undefined, value: { current: 1, max: 4 } },
        { block: 'image', label: 'Portrait', value: 'https://example.com/a.png' },
        { block: 'graph', label: undefined, nodes: ['a'], edges: [] },
      ],
    });
  });

  it('shows a document that fails its schema as JSON, even with a view', () => {
    const result = interpret(doc({ speed: 'fast' }), {
      jsonSchema: SHEET_SCHEMA,
      viewManifest: SHEET_VIEW,
    });
    expect(result).toEqual({
      kind: 'json',
      reason: 'failsSchema',
      text: JSON.stringify({ speed: 'fast' }, null, 2),
    });
  });

  it('shows a document whose schema has no view as JSON', () => {
    expect(
      interpret(doc({ name: 'Ada' }), {
        jsonSchema: SHEET_SCHEMA,
        viewManifest: undefined,
      }),
    ).toMatchObject({ kind: 'json', reason: 'noView' });
  });

  it('shows a document whose schema has not arrived as JSON', () => {
    expect(interpret(doc({ name: 'Ada' }), undefined)).toMatchObject({
      kind: 'json',
      reason: 'noSchema',
    });
  });

  it('shows a body that is not JSON as it was stored', () => {
    expect(interpret({ bodyJson: '{not json' }, undefined)).toEqual({
      kind: 'json',
      reason: 'notJson',
      text: '{not json',
    });
  });

  it('shows the document as JSON when the view cannot be read', () => {
    const view = JSON.stringify({
      version: 1,
      slot: 'side',
      blocks: [{ block: 'hologram', field: '/x' }],
    });
    expect(
      interpret(doc({ name: 'Ada' }), { jsonSchema: SHEET_SCHEMA, viewManifest: view }),
    ).toMatchObject({ kind: 'json', reason: 'badView' });
  });

  it('shows the document as JSON when the schema cannot be used', () => {
    expect(
      interpret(doc({ name: 'Ada' }), { jsonSchema: '[1]', viewManifest: SHEET_VIEW }),
    ).toMatchObject({ kind: 'json', reason: 'badSchema' });
  });
});

describe('checkAgainstSchema', () => {
  it.each([
    ['a matching document', SHEET_SCHEMA, { name: 'Ada' }, 'valid'],
    ['a missing required field', SHEET_SCHEMA, {}, 'failsSchema'],
    ['a wrong type deep inside', SHEET_SCHEMA, { name: 'A', tags: [1] }, 'failsSchema'],
    ['the schema true', 'true', { anything: 1 }, 'valid'],
    ['the schema false', 'false', {}, 'failsSchema'],
    ['a schema that is not JSON', '{', {}, 'badSchema'],
    ['a schema that is a list', '[]', {}, 'badSchema'],
    [
      'a draft-07 schema',
      JSON.stringify({
        $schema: 'http://json-schema.org/draft-07/schema#',
        type: 'object',
        required: ['a'],
      }),
      {},
      'failsSchema',
    ],
    [
      'a schema whose $ref goes nowhere',
      JSON.stringify({ $ref: 'https://example.com/elsewhere.json' }),
      {},
      'badSchema',
    ],
  ])('%s', (_why, schema, body, expected) => {
    expect(checkAgainstSchema(schema, body)).toBe(expected);
  });
});

describe('schemaDraft', () => {
  it.each([
    [{ $schema: 'http://json-schema.org/draft-04/schema#' }, '4'],
    [{ $schema: 'http://json-schema.org/draft-07/schema#' }, '7'],
    [{ $schema: 'https://json-schema.org/draft/2019-09/schema' }, '2019-09'],
    [{ $schema: 'https://json-schema.org/draft/2020-12/schema' }, '2020-12'],
    [{}, '2020-12'],
  ])('%j is draft %s', (schema, draft) => {
    expect(schemaDraft(schema)).toBe(draft);
  });
});

describe('resolvePointer', () => {
  const document = {
    a: { b: [10, 20, { c: 'deep' }] },
    'x/y': 1,
    'm~n': 2,
    '': 'empty key',
  };

  it.each([
    ['', document],
    ['/a/b/0', 10],
    ['/a/b/2/c', 'deep'],
    ['/x~1y', 1],
    ['/m~0n', 2],
    ['/', 'empty key'],
  ])('%s names a value', (pointer, expected) => {
    expect(resolvePointer(document, pointer)).toEqual(expected);
  });

  it.each([
    ['/missing'],
    ['/a/b/3'],
    ['/a/b/01'],
    ['/a/b/-'],
    ['/a/b/0/deeper'],
    ['no-slash'],
    ['/__proto__'],
    ['/constructor'],
    ['/a/toString'],
  ])('%s names nothing', (pointer) => {
    expect(resolvePointer(document, pointer)).toBeUndefined();
  });
});

describe('parseManifest', () => {
  const view = (blocks: unknown[], extra: object = {}) =>
    JSON.stringify({ version: 1, slot: 'main', blocks, ...extra });

  it('reads every block', () => {
    expect(parseManifest(SHEET_VIEW)?.blocks).toHaveLength(11);
  });

  it.each([
    ['not JSON', '{'],
    ['a later version', JSON.stringify({ version: 2, slot: 'main', blocks: [] })],
    ['an unknown slot', view([{ block: 'tags', field: '/t' }], { slot: 'footer' })],
    ['no blocks', view([])],
    ['an unknown block', view([{ block: 'hologram', field: '/x' }])],
    [
      'a heading with both text and field',
      view([{ block: 'heading', text: 'a', field: '/a' }]),
    ],
    ['a heading with neither', view([{ block: 'heading' }])],
    ['a list with no field', view([{ block: 'list' }])],
    ['a label that is not text', view([{ block: 'list', field: '/a', label: 3 }])],
    ['a fields item with no field', view([{ block: 'fields', items: [{ label: 'a' }] }])],
    ['a graph with no edges', view([{ block: 'graph', nodes: '/n' }])],
  ])('refuses %s', (_why, text) => {
    expect(parseManifest(text)).toBeUndefined();
  });
});
