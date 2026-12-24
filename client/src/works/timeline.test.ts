import { ancestorPath, trunkOf } from './timeline';

const node = (nodeId: string, parent: string | undefined, branchId = 1n) => ({
  nodeId,
  parent,
  branchId,
});

// A trunk a → b → c, and a fork at b: b' (parent a) → d, on branch 2.
const NODES = [
  node('a', undefined),
  node('b', 'a'),
  node('c', 'b'),
  node('b2', 'a', 2n),
  node('d', 'b2', 2n),
];

const ids = (path: readonly { nodeId: string }[]) => path.map((n) => n.nodeId);

describe('ancestorPath', () => {
  it('runs from the root to the node', () => {
    expect(ids(ancestorPath(NODES, 'c'))).toEqual(['a', 'b', 'c']);
  });

  it("runs back through the branch a fork grew from, and never into a sibling's steps", () => {
    expect(ids(ancestorPath(NODES, 'd'))).toEqual(['a', 'b2', 'd']);
  });

  it('stops at a parent this client cannot see', () => {
    expect(ids(ancestorPath([node('x', 'hidden'), node('y', 'x')], 'y'))).toEqual([
      'x',
      'y',
    ]);
  });

  it('is empty for a node it does not have', () => {
    expect(ancestorPath(NODES, 'nope')).toEqual([]);
  });

  it('stops rather than loops if the rows ever form a cycle', () => {
    expect(ids(ancestorPath([node('p', 'q'), node('q', 'p')], 'p'))).toEqual(['q', 'p']);
  });
});

describe('trunkOf', () => {
  const branch = (branchId: bigint, forkNode: string | undefined) => ({
    branchId,
    forkNode,
    head: undefined,
  });

  it('is the branch that forked from nothing', () => {
    expect(trunkOf([branch(5n, 'b2'), branch(3n, undefined)])?.branchId).toBe(3n);
  });

  it('is the oldest such branch, if ever there are two', () => {
    expect(trunkOf([branch(9n, undefined), branch(4n, undefined)])?.branchId).toBe(4n);
  });

  it('is nothing when only forks are visible', () => {
    expect(trunkOf([branch(5n, 'b2')])).toBeUndefined();
  });
});
