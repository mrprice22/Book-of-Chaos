import { escapeLabel } from '../../map/mermaidSource';
import type { Graph } from './read';

/**
 * Mermaid flowchart source for the graph block (M20.1), on the pattern of the knowledge
 * map's `mermaidSource.ts`: the interesting part is a string a test can read, and
 * `KnowledgeMap` draws it.
 *
 * A document's node ids are the integration's own strings, and Mermaid ids must be
 * identifier-ish, so each node is drawn as `n0`, `n1`, ... in the document's order,
 * which is stable: the same document always gives byte-identical source. Labels go
 * through the knowledge map's escaping, since they are arbitrary text too, and an edge
 * label's `|` is escaped as well, because it closes the label. Nothing is
 * clickable: a graph block draws a document, it does not navigate.
 */
export function graphSource(graph: Graph): string {
  const ids = new Map(graph.nodes.map((node, index) => [node.id, `n${index}`]));
  const lines = ['flowchart TD'];
  for (const node of graph.nodes) {
    lines.push(`  ${ids.get(node.id)}["${escapeLabel(node.label)}"]`);
  }
  for (const edge of graph.edges) {
    const from = ids.get(edge.from);
    const to = ids.get(edge.to);
    if (from === undefined || to === undefined) continue;
    lines.push(
      edge.label === undefined
        ? `  ${from} --> ${to}`
        : `  ${from} -->|"${escapeLabel(edge.label).replace(/\|/g, '#124;')}"| ${to}`,
    );
  }
  return lines.join('\n');
}
