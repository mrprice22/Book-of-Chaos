/**
 * A work's timeline as the client reads it (M20.4). Pure, over plain rows.
 *
 * The server's `documents.rs` walks the same tree for documents. Here it is walked for
 * what a screen shows: a branch's story is its head's ancestor path, which for a fork
 * runs back through the branch it grew from.
 */

export type TimelineNode = {
  readonly nodeId: string;
  readonly parent: string | undefined;
  readonly branchId: bigint;
};

export type TimelineBranch = {
  readonly branchId: bigint;
  readonly forkNode: string | undefined;
  readonly head: string | undefined;
};

/**
 * The path from the root to `nodeId`, root first. A parent this client cannot see (a
 * hidden branch's node, say) ends the walk there, rather than inventing a gap. A cycle
 * cannot happen, since a node's parent existed before it, but a walk that meets a node
 * twice stops rather than looping.
 */
export function ancestorPath<N extends TimelineNode>(
  nodes: readonly N[],
  nodeId: string,
): readonly N[] {
  const byId = new Map(nodes.map((node) => [node.nodeId, node]));
  const path: N[] = [];
  const seen = new Set<string>();
  let current = byId.get(nodeId);
  while (current !== undefined && !seen.has(current.nodeId)) {
    seen.add(current.nodeId);
    path.push(current);
    current = current.parent === undefined ? undefined : byId.get(current.parent);
  }
  return path.reverse();
}

/**
 * A work's trunk: the branch that did not fork from anything. `create_work` makes
 * exactly one; if a client ever sees more, the oldest (lowest id) is the trunk.
 */
export function trunkOf<B extends TimelineBranch>(branches: readonly B[]): B | undefined {
  return branches
    .filter((branch) => branch.forkNode === undefined)
    .reduce<B | undefined>(
      (oldest, branch) =>
        oldest === undefined || branch.branchId < oldest.branchId ? branch : oldest,
      undefined,
    );
}
