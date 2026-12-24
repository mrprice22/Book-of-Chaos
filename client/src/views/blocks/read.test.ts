import {
  readCountdown,
  readGraph,
  readList,
  readTags,
  readText,
  readTrack,
} from './read';

const EMPTY = { kind: 'empty' };
const UNREADABLE = { kind: 'unreadable' };
const ok = <T>(value: T) => ({ kind: 'ok', value });

describe('readText', () => {
  it.each([
    ['a string', 'Hello', ok('Hello')],
    ['a number', 3.5, ok('3.5')],
    ['zero', 0, ok('0')],
    ['false', false, ok('false')],
    ['an object, as compact JSON', { a: [1, 2] }, ok('{"a":[1,2]}')],
    ['a list, as compact JSON', ['x'], ok('["x"]')],
    ['an absent value', undefined, EMPTY],
    ['null', null, EMPTY],
    ['an empty string', '', EMPTY],
  ])('reads %s', (_why, value, expected) => {
    expect(readText(value)).toEqual(expected);
  });
});

describe('readList', () => {
  it('shows each entry as text, an empty entry as an empty line', () => {
    expect(readList(['a', 2, null, { b: 1 }])).toEqual(ok(['a', '2', '', '{"b":1}']));
  });

  it.each([
    ['absent', undefined, EMPTY],
    ['an empty list', [], EMPTY],
    ['a string where a list belongs', 'a, b', UNREADABLE],
    ['an object where a list belongs', { a: 1 }, UNREADABLE],
  ])('reads %s', (_why, value, expected) => {
    expect(readList(value)).toEqual(expected);
  });
});

describe('readTags', () => {
  it('takes strings and numbers, and skips empty tags', () => {
    expect(readTags(['brave', 7, ''])).toEqual(ok(['brave', '7']));
  });

  it.each([
    ['absent', undefined, EMPTY],
    ['only empty tags', [''], EMPTY],
    ['an object among them', ['a', { b: 1 }], UNREADABLE],
    ['a string where a list belongs', 'a', UNREADABLE],
  ])('reads %s', (_why, value, expected) => {
    expect(readTags(value)).toEqual(expected);
  });
});

describe('readTrack', () => {
  it('takes a row of booleans', () => {
    expect(readTrack([true, false, false])).toEqual(ok([true, false, false]));
  });

  it.each([
    ['absent', undefined, EMPTY],
    ['an empty row', [], EMPTY],
    ['numbers instead of booleans', [1, 0], UNREADABLE],
    ['a count instead of a row', 3, UNREADABLE],
  ])('reads %s', (_why, value, expected) => {
    expect(readTrack(value)).toEqual(expected);
  });
});

describe('readCountdown', () => {
  it.each([
    ['a bare number', 4, ok({ current: 4 })],
    ['current and max', { current: 2, max: 6 }, ok({ current: 2, max: 6 })],
    ['current only', { current: 2 }, ok({ current: 2 })],
    [
      'a current above its max, as it is',
      { current: 9, max: 6 },
      ok({ current: 9, max: 6 }),
    ],
    ['absent', undefined, EMPTY],
    ['a string', '4', UNREADABLE],
    ['no current', { max: 6 }, UNREADABLE],
    ['a negative max', { current: 1, max: -1 }, UNREADABLE],
    ['a max that is text', { current: 1, max: 'six' }, UNREADABLE],
    ['a list', [1, 2], UNREADABLE],
  ])('reads %s', (_why, value, expected) => {
    expect(readCountdown(value)).toEqual(expected);
  });
});

describe('readGraph', () => {
  it('takes bare and labelled nodes, and edges with or without a label', () => {
    expect(
      readGraph(
        ['a', { id: 'b', label: 'Bee' }, { id: 3 }],
        [
          { from: 'a', to: 'b' },
          { from: 'b', to: 3, label: 'then' },
        ],
      ),
    ).toEqual(
      ok({
        nodes: [
          { id: 'a', label: 'a' },
          { id: 'b', label: 'Bee' },
          { id: '3', label: '3' },
        ],
        edges: [
          { from: 'a', to: 'b' },
          { from: 'b', to: '3', label: 'then' },
        ],
      }),
    );
  });

  it('drops an edge to a node that is not listed, and keeps a repeated node once', () => {
    expect(
      readGraph(
        ['a', 'a', 'b'],
        [
          { from: 'a', to: 'ghost' },
          { from: 'a', to: 'b' },
        ],
      ),
    ).toEqual(
      ok({
        nodes: [
          { id: 'a', label: 'a' },
          { id: 'b', label: 'b' },
        ],
        edges: [{ from: 'a', to: 'b' }],
      }),
    );
  });

  it('draws nodes with no edges', () => {
    expect(readGraph(['a'], undefined)).toEqual(
      ok({ nodes: [{ id: 'a', label: 'a' }], edges: [] }),
    );
  });

  it.each([
    ['both absent', undefined, undefined, EMPTY],
    ['no nodes', [], [], EMPTY],
    ['nodes that are not a list', 'a', [], UNREADABLE],
    ['edges that are not a list', ['a'], { from: 'a' }, UNREADABLE],
    ['a node with no id', [{ label: 'x' }], [], UNREADABLE],
    ['a node that is a list', [['a']], [], UNREADABLE],
    ['an edge with no to', ['a'], [{ from: 'a' }], UNREADABLE],
    [
      'an edge label that is a number',
      ['a'],
      [{ from: 'a', to: 'a', label: 1 }],
      UNREADABLE,
    ],
  ])('reads %s', (_why, nodes, edges, expected) => {
    expect(readGraph(nodes, edges)).toEqual(expected);
  });
});
