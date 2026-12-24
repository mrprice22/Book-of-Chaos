import type { MouseEvent } from 'react';
import { t } from '../i18n';
import type { Node } from '../module_bindings/types';
import { navigate, nodePath, type Route } from '../routing/route';
import { readText } from '../views/blocks/read';
import { useNodeRow, useWorkRows } from './subscriptions';
import { ancestorPath, trunkOf } from './timeline';

type WorkRoute = Extract<Route, { name: 'work' | 'branch' | 'node' }>;

/**
 * `/w/:workId`, `/w/:workId/b/:branchId` and `/n/:nodeId` (M20.4).
 *
 * Every subscription is filtered to the one work (decision 0004). A node route first
 * subscribes to that one node, to learn its work, and only then to the work.
 *
 * What is shown is the story up to the selected node: a branch's head, or the node a
 * `/n/` link names. The branch tree and the panels' documents come with M20.5.
 */
export function WorkScreen({ route }: { readonly route: WorkRoute }) {
  const nodeRoute = route.name === 'node' ? route.nodeId : undefined;
  const { ready: nodeReady, node } = useNodeRow(nodeRoute);
  const workId = route.name === 'node' ? node?.workId : route.workId;
  const rows = useWorkRows(workId);

  if (route.name === 'node' && nodeReady && node === undefined) {
    return <p className="work-status">{t('work.nodeNotFound')}</p>;
  }
  if (!rows.ready) return <p className="work-status">{t('work.loading')}</p>;
  if (rows.work === undefined) return <p className="work-status">{t('work.notFound')}</p>;

  const branch =
    route.name === 'work'
      ? trunkOf(rows.branches)
      : rows.branches.find(
          (b) =>
            b.branchId === (route.name === 'branch' ? route.branchId : node?.branchId),
        );
  if (branch === undefined) {
    return <p className="work-status">{t('work.branchNotFound')}</p>;
  }

  const selected = route.name === 'node' ? route.nodeId : branch.head;
  const story = selected === undefined ? [] : ancestorPath(rows.nodes, selected);

  return (
    <article className="work">
      <h2>{rows.work.title}</h2>
      {story.length === 0 ? (
        <p className="work-status">{t('work.empty')}</p>
      ) : (
        <ol className="work-timeline">
          {story.map((entry) => (
            <TimelineEntry
              key={entry.nodeId}
              node={entry}
              selected={entry.nodeId === selected}
            />
          ))}
        </ol>
      )}
    </article>
  );
}

function TimelineEntry({
  node,
  selected,
}: {
  readonly node: Node;
  readonly selected: boolean;
}) {
  const href = nodePath(node.nodeId);
  const onClick = (event: MouseEvent<HTMLAnchorElement>) => {
    if (
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey
    ) {
      return;
    }
    event.preventDefault();
    navigate(href);
  };
  return (
    <li
      className={`work-node work-node-${node.role.tag.toLowerCase()}`}
      aria-current={selected ? 'step' : undefined}
    >
      <a href={href} onClick={onClick}>
        {t(node.role.tag === 'Human' ? 'work.role.human' : 'work.role.worker')}
      </a>{' '}
      <span className="work-node-payload">{payloadText(node.payloadJson)}</span>
    </li>
  );
}

/** A node's payload is the integration's JSON, shown as text, never as HTML. */
function payloadText(payloadJson: string): string {
  let payload: unknown;
  try {
    payload = JSON.parse(payloadJson);
  } catch {
    return payloadJson;
  }
  const read = readText(payload);
  return read.kind === 'ok' ? read.value : '';
}
