/**
 * Owner-only state must not reach a viewer (M18.4).
 *
 * `owner_state` holds a work's journal and checkpoints, the worker's backup of the
 * work (M18.3). Decision 0001 settled how it is kept from everyone else: a private
 * table, read only through `visible_owner_state`, which returns the rows of the
 * caller's own works and of the works whose `work_workers` names the caller. This file
 * is that claim tested against the real module, in the style of `answer-key.spec.ts`,
 * the way `spikes/m14.1-owner-view/run.sh` tested it against a stand-in.
 *
 * What makes an empty answer mean something:
 *
 * - **The stranger owns rows of its own.** It has a work with a worker writing chunks,
 *   and it reads them. So "the stranger reads none of the owner's rows" cannot pass
 *   because the view returns nothing to anybody.
 * - **The stranger can read the work.** It is public, and the stranger reads its
 *   nodes and documents. So the owner-only rows are withheld by the view, not by the
 *   stranger being unable to see the work at all. This is the release's acceptance
 *   line: a viewer's subscription carries documents and never owner-only state.
 * - **The owner and its worker read the same rows** (the positive control), and the
 *   secret text is looked for in every table the stranger's client holds.
 *
 * **Watched failing.** With `visible_owner_state` changed to return the chunks of
 * every work the caller can *read* (`readable_works`, a plausible mistake, since it is
 * what every other view in the module uses), the viewer, narrowing and revoke tests went
 * red on 2026-11-29, each at its own assertion: the stranger held the owner's chunks,
 * the narrowed query returned rows, and the rows never left the revoked worker. The
 * bindings, raw-table and control tests stayed green, so the red came from the view's
 * filtering and nothing next to it. The leaky view is not kept as a switch in the
 * module: a flag that widens a private view is the one thing this file keeps out.
 *
 * No browser: this drives the real SDK from Node, and is a Playwright test only to
 * reuse the one `webServer` that brings the stack up.
 */
import { test, expect } from '@playwright/test';
import type { DbConnection } from '../src/module_bindings';
import type { Work } from '../src/module_bindings/types';
import type { MockIssuer } from './support/mockIssuer';
import { connectAs, connectSignedIn, startTrustedIssuer, uniqueSub, type Caller } from './support/signIn';

let issuer: MockIssuer;
const opened: Caller[] = [];

/** What the owner's worker writes, so it can be looked for by text anywhere. */
const SECRET = `owner journal ${uniqueSub('secret')}`;
const STRANGER_SECRET = `stranger journal ${uniqueSub('secret')}`;
const DOCUMENT = '{"tags":["seen by viewers"]}';
const SCHEMA_ID = 'demo.sheet.v1';

/** The owner's world, set up once: a public work, a node, a document, two chunks. */
const OWNER_SUB = uniqueSub('state-owner');
let owner: Caller;
let ownerWorker: Caller;
let work: Work;
let nodeId: string;
/** A stranger with a work and a worker of its own. */
let stranger: Caller;
let strangerWorker: Caller;
let strangerWork: Work;

async function waitFor<T>(find: () => T | undefined, what: string): Promise<T> {
  for (let attempt = 0; attempt < 100; attempt++) {
    const found = find();
    if (found !== undefined) return found;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`Gave up waiting for ${what}`);
}

async function subscribed(caller: Promise<Caller>): Promise<Caller> {
  const c = await caller;
  opened.push(c);
  await new Promise<void>((resolve, reject) => {
    c.conn
      .subscriptionBuilder()
      .onApplied(() => resolve())
      .onError((ctx) => reject(new Error(ctx.event?.message ?? 'subscription refused')))
      .subscribeToAllTables();
  });
  return c;
}

function chunksOf(caller: Caller, workId: bigint) {
  return [...caller.conn.db.visibleOwnerState.iter()].filter((c) => c.workId === workId);
}

/** Wait until `caller` reads exactly `count` chunks of the work. */
const holds = (caller: Caller, workId: bigint, count: number, what: string) =>
  waitFor(() => (chunksOf(caller, workId).length === count ? true : undefined), what);

/**
 * A public work owned by `by`, with one node on its trunk, a worker authorized to
 * write for it, and that worker's journal and checkpoint for the node.
 */
async function workWithState(by: Caller, journal: string) {
  const title = `Owner state ${uniqueSub('work')}`;
  await by.conn.reducers.createWork({ kind: 'demo', title, visibility: { tag: 'Public' }, settingsJson: '{}' });
  const made = await waitFor(() => [...by.conn.db.visibleWorks.iter()].find((w) => w.title === title), title);
  const trunk = await waitFor(
    () => [...by.conn.db.visibleBranches.iter()].find((b) => b.workId === made.workId),
    'the trunk',
  );
  await by.conn.reducers.appendNode({ branchId: trunk.branchId, parent: undefined, payloadJson: '{}' });
  const node = await waitFor(
    () => [...by.conn.db.visibleBranches.iter()].find((b) => b.branchId === trunk.branchId)?.head,
    'the first node',
  );
  const worker = await subscribed(connectAs());
  await by.conn.reducers.authorizeWorker({ workId: made.workId, worker: worker.identity });
  await waitFor(() => [...worker.conn.db.visibleWorks.iter()].find((w) => w.workId === made.workId), 'the work');
  await worker.conn.reducers.putOwnerState({ nodeId: node, kind: { tag: 'Journal' }, seq: 0, body: journal });
  await worker.conn.reducers.putOwnerState({ nodeId: node, kind: { tag: 'Checkpoint' }, seq: 0, body: journal });
  await holds(by, made.workId, 2, 'both chunks, for the work’s owner');
  return { work: made, nodeId: node, worker };
}

test.beforeAll(async () => {
  issuer = await startTrustedIssuer();
  owner = await subscribed(connectSignedIn(issuer, { sub: OWNER_SUB }));
  ({ work, nodeId, worker: ownerWorker } = await workWithState(owner, SECRET));
  await owner.conn.reducers.registerSchema({
    workId: work.workId,
    schemaId: SCHEMA_ID,
    jsonSchema: '{"type":"object"}',
    viewManifest: undefined,
  });
  await owner.conn.reducers.putDocument({ nodeId, schemaId: SCHEMA_ID, bodyJson: DOCUMENT });

  stranger = await subscribed(connectSignedIn(issuer, { sub: uniqueSub('state-stranger') }));
  ({ work: strangerWork, worker: strangerWorker } = await workWithState(stranger, STRANGER_SECRET));
});

test.afterAll(async () => {
  for (const c of opened) c.conn.disconnect();
  await issuer?.close();
});

// ---------------------------------------------------------------------------
// The client cannot ask for the table itself
// ---------------------------------------------------------------------------

type Outcome = { tag: 'applied'; conn: DbConnection } | { tag: 'refused' } | { tag: 'timedOut' };

/** One raw SQL subscription on a fresh connection, and what the server did with it. */
async function subscriptionOutcome(caller: Promise<Caller>, sql: string): Promise<Outcome> {
  const c = await caller;
  opened.push(c);
  return new Promise<Outcome>((resolve) => {
    c.conn
      .subscriptionBuilder()
      .onApplied(() => resolve({ tag: 'applied', conn: c.conn }))
      .onError(() => resolve({ tag: 'refused' }))
      .subscribe(sql);
    setTimeout(() => resolve({ tag: 'timedOut' }), 15_000);
  });
}

test('the bindings expose the view, and no owner_state table', () => {
  const keys = Object.keys(owner.conn.db);
  expect(keys, 'the control').toContain('visibleOwnerState');
  expect(keys).not.toContain('ownerState');
});

test('a raw subscription to owner_state is refused, and the view’s is applied', async () => {
  const view = await subscriptionOutcome(connectSignedIn(issuer), 'SELECT * FROM visible_owner_state');
  expect(view.tag, 'the control').toBe('applied');
  const raw = await subscriptionOutcome(connectSignedIn(issuer), 'SELECT * FROM owner_state');
  expect(raw.tag).toBe('refused');
});

// ---------------------------------------------------------------------------
// Who reads the rows
// ---------------------------------------------------------------------------

test('the work’s owner and its worker read its owner-only state', () => {
  for (const reader of [owner, ownerWorker]) {
    const bodies = chunksOf(reader, work.workId).map((c) => [c.kind.tag, c.body]);
    expect(bodies.sort()).toEqual([
      ['Checkpoint', SECRET],
      ['Journal', SECRET],
    ]);
  }
});

/** Every value of every row of every table `conn` holds, as one string. */
function everythingHeldBy(conn: DbConnection): string {
  const rows: unknown[] = [];
  for (const table of Object.values(conn.db) as unknown[]) {
    const iter = (table as { iter?: () => Iterable<unknown> }).iter;
    if (typeof iter === 'function') rows.push(...iter.call(table));
  }
  return JSON.stringify(rows, (_key, value: unknown) => (typeof value === 'bigint' ? value.toString() : value));
}

test('a viewer of the work gets its documents, and never its owner-only state', async () => {
  const anon = await subscribed(connectAs());
  const viewers: [string, Caller, number][] = [
    // [who, reader, the owner-only rows it holds of its own]
    ['a signed-in stranger with a work of its own', stranger, 2],
    ['a worker of another work', strangerWorker, 2],
    ['an anonymous caller', anon, 0],
  ];
  for (const [who, reader, own] of viewers) {
    // The viewer reads the work: its node and its document arrive.
    const doc = await waitFor(
      () => [...reader.conn.db.visibleNodeDocuments.iter()].find((d) => d.nodeId === nodeId),
      `the document, for ${who}`,
    );
    expect(doc.bodyJson, who).toBe(DOCUMENT);
    // Its own rows, where it has some, so an empty answer below is a settled one.
    await holds(reader, strangerWork.workId, own, `its own chunks, for ${who}`);
    expect(chunksOf(reader, work.workId), who).toEqual([]);
    expect([...reader.conn.db.visibleOwnerState.iter()].length, who).toBe(own);
    expect(everythingHeldBy(reader.conn), `${who} holds the secret nowhere`).not.toContain(SECRET);
  }
  // And the other way round: the stranger's rows reach neither the owner nor its worker.
  for (const reader of [owner, ownerWorker]) {
    expect(chunksOf(reader, strangerWork.workId)).toEqual([]);
    expect(everythingHeldBy(reader.conn)).not.toContain(STRANGER_SECRET);
  }
});

test('narrowing the view to the owner’s work cannot widen it', async () => {
  const sql = `SELECT * FROM visible_owner_state WHERE work_id = ${work.workId.toString()}`;
  const control = await subscriptionOutcome(connectSignedIn(issuer, { sub: OWNER_SUB }), sql);
  if (control.tag !== 'applied') throw new Error(`the control was ${control.tag}`);
  await waitFor(
    () => ([...control.conn.db.visibleOwnerState.iter()].length === 2 ? true : undefined),
    'the owner’s two chunks, narrowed',
  );

  const narrowed = await subscriptionOutcome(connectSignedIn(issuer), sql);
  if (narrowed.tag !== 'applied') throw new Error(`the stranger's query was ${narrowed.tag}`);
  // The control's rows arrived as one transaction would deliver them, so a short wait
  // here settles it.
  await new Promise((resolve) => setTimeout(resolve, 1_000));
  expect([...narrowed.conn.db.visibleOwnerState.iter()]).toEqual([]);
});

test('revoking a worker takes the rows from its open subscription, live', async () => {
  const mine = await workWithState(owner, `revoked journal ${uniqueSub('secret')}`);
  await holds(mine.worker, mine.work.workId, 2, 'the worker reads them first');

  await owner.conn.reducers.revokeWorker({ workId: mine.work.workId, worker: mine.worker.identity });
  await holds(mine.worker, mine.work.workId, 0, 'the rows to leave the worker, without a reconnect');
  // The work is public, so the worker still reads the work. Only the rows went.
  await waitFor(
    () => [...mine.worker.conn.db.visibleNodes.iter()].find((n) => n.nodeId === mine.nodeId),
    'the node, still readable',
  );
  expect(chunksOf(owner, mine.work.workId), 'the owner still reads them').toHaveLength(2);
});
