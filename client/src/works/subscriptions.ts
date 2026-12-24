import { useTable } from 'spacetimedb/react';
import { tables } from '../module_bindings';

/**
 * The only module that subscribes to a work table (M20.4, decision 0004).
 *
 * The client cache is shared per table, so one unfiltered `useTable` on a work table,
 * anywhere, pulls every row the caller can see across every work. So every query here
 * carries a `WHERE` the server runs, and `subscriptions.test.ts` holds that, and also
 * that no other source file names a work table at all.
 */

/** The work tables: every view whose rows belong to one work. */
export const WORK_TABLES = [
  'visibleWorks',
  'visibleWorkWorkers',
  'visibleWorkSchemas',
  'visibleBranches',
  'visibleNodes',
  'visibleNodeDocuments',
  'visibleOwnerState',
  'visibleRequests',
  'visibleWorkPresence',
] as const;

/** One work's rows, by `work_id`. */
export function workQueries(workId: bigint) {
  return {
    works: tables.visibleWorks.where((r) => r.workId.eq(workId)),
    branches: tables.visibleBranches.where((r) => r.workId.eq(workId)),
    nodes: tables.visibleNodes.where((r) => r.workId.eq(workId)),
  };
}

/** One node, by id: how `/n/:nodeId` learns which work it is in. */
export function nodeQuery(nodeId: string) {
  return tables.visibleNodes.where((r) => r.nodeId.eq(nodeId));
}

/**
 * One work's rows, live. With no work id yet (a node route whose node has not arrived)
 * nothing is subscribed, and nothing reads as ready.
 */
export function useWorkRows(workId: bigint | undefined) {
  const enabled = workId !== undefined;
  const queries = workQueries(workId ?? 0n);
  const [works, worksReady] = useTable(queries.works, { enabled });
  const [branches, branchesReady] = useTable(queries.branches, { enabled });
  const [nodes, nodesReady] = useTable(queries.nodes, { enabled });
  return {
    ready: enabled && worksReady && branchesReady && nodesReady,
    work: works[0],
    branches,
    nodes,
  };
}

/** One node, live. */
export function useNodeRow(nodeId: string | undefined) {
  const [nodes, ready] = useTable(nodeQuery(nodeId ?? ''), {
    enabled: nodeId !== undefined,
  });
  return { ready, node: nodes[0] };
}
