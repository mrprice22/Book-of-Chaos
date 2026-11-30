/**
 * Works, the generic core, against a live database (M16).
 *
 * `works` is a private table, and `visible_works` is the only way to read it: a
 * caller sees the works it owns, the works that authorized it as a worker, and every
 * public one. Only the owner changes a work or decides who its workers are.
 *
 * Each refusal has a positive control: the same call, with the same arguments, made
 * by the owner and accepted. Without one, a refusal could come from a bad id or a
 * renamed field and look exactly like authorization working.
 *
 * Kinds here are neutral strings such as `demo`. No integration is named (M16.1).
 */
import { test, expect } from '@playwright/test';
import type { Work, WorkVisibility } from '../src/module_bindings/types';
import type { MockIssuer } from './support/mockIssuer';
import { Timestamp } from 'spacetimedb';
import { requestWait } from '../src/works/requestWait';
import { CLAIM_TIMEOUT_SECS } from './support/claimTimeout';
import { connectAs, connectSignedIn, startTrustedIssuer, uniqueSub, type Caller } from './support/signIn';

/** The exact text of `rules::NOT_WORK_OWNER`, the same for every work reducer by design. */
const NOT_WORK_OWNER = 'Only the owner of this work can change it.';

const PRIVATE: WorkVisibility = { tag: 'Private' };
const PUBLIC: WorkVisibility = { tag: 'Public' };

let issuer: MockIssuer;
let owner: Caller;
const opened: Caller[] = [];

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

async function refusalFrom(call: Promise<void>): Promise<string> {
  try {
    await call;
    return '';
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

function workOf(caller: Caller, workId: bigint): Work | undefined {
  return [...caller.conn.db.visibleWorks.iter()].find((w) => w.workId === workId);
}

/** A new work owned by `owner`, read back from its subscription. */
async function makeWork(visibility: WorkVisibility, settingsJson = '{}'): Promise<Work> {
  const title = `Work ${uniqueSub('work')}`;
  await owner.conn.reducers.createWork({ kind: 'demo', title, visibility, settingsJson });
  return waitFor(() => [...owner.conn.db.visibleWorks.iter()].find((w) => w.title === title), title);
}

test.beforeAll(async () => {
  issuer = await startTrustedIssuer();
  owner = await subscribed(connectSignedIn(issuer, { sub: uniqueSub('work-owner') }));
});

test.afterAll(async () => {
  for (const c of opened) c.conn.disconnect();
  await issuer?.close();
});

test('the owner creates a work of any kind string and configures it', async () => {
  const work = await makeWork(PRIVATE, '{"note":"kept as written"}');
  expect(work.kind).toBe('demo');
  expect(work.owner.toHexString()).toBe(owner.identity.toHexString());
  expect(work.visibility.tag).toBe('Private');
  expect(work.settingsJson).toBe('{"note":"kept as written"}');

  await owner.conn.reducers.updateWork({
    workId: work.workId,
    title: 'Renamed by its owner',
    visibility: PUBLIC,
    settingsJson: '{"changed":true}',
  });
  const updated = await waitFor(() => {
    const w = workOf(owner, work.workId);
    return w?.title === 'Renamed by its owner' ? w : undefined;
  }, 'the update');
  expect(updated.visibility.tag).toBe('Public');
  expect(updated.settingsJson).toBe('{"changed":true}');
  expect(updated.kind, 'the kind is fixed at creation').toBe('demo');
});

test('update_work is refused for a non-owner', async () => {
  const work = await makeWork(PUBLIC);
  const stranger = await subscribed(connectSignedIn(issuer));
  await waitFor(() => workOf(stranger, work.workId), 'the public work, for the stranger');

  const args = { workId: work.workId, title: 'Renamed', visibility: PRIVATE, settingsJson: '{}' };
  expect(await refusalFrom(stranger.conn.reducers.updateWork(args))).toContain(NOT_WORK_OWNER);
  expect(workOf(owner, work.workId)?.title, 'nothing changed').toBe(work.title);

  // The control: the same arguments, from the owner.
  expect(await refusalFrom(owner.conn.reducers.updateWork(args))).toBe('');
  await waitFor(() => (workOf(owner, work.workId)?.title === 'Renamed' ? true : undefined), 'the rename');
});

test('a malformed kind, settings or fork policy is refused, and a good one is not', async () => {
  const r = owner.conn.reducers;
  const create = (kind: string, settingsJson: string) =>
    refusalFrom(r.createWork({ kind, title: `Refused ${uniqueSub('w')}`, visibility: PRIVATE, settingsJson }));
  expect(await create('Not A Kind', '{}')).toContain('lowercase');
  expect(await create('demo', '[]')).toContain('JSON object');
  // The fork policy (M16.4) is checked by the reducer, not left to the client.
  expect(await create('demo', '{"fork":{"mode":"maybe"}}')).toContain('"open" or "off"');
  expect(await create('demo', '{"fork":{"mode":"open","per_day":0}}')).toContain('from 1 to');
  expect(await create('demo', '{}'), 'the control').toBe('');
});

test('a private work is read by its owner only, and a public one by anyone', async () => {
  const privateWork = await makeWork(PRIVATE);
  const publicWork = await makeWork(PUBLIC);
  const readers: [string, Caller][] = [
    ['a signed-in stranger', await subscribed(connectSignedIn(issuer))],
    ['an anonymous caller', await subscribed(connectAs())],
  ];
  for (const [who, reader] of readers) {
    // Wait on the public work first, so "not there" is a settled answer.
    await waitFor(() => workOf(reader, publicWork.workId), `the public work, for ${who}`);
    expect(workOf(reader, privateWork.workId), who).toBeUndefined();
  }
});

test('making a work private takes it away from an open subscription', async () => {
  const work = await makeWork(PUBLIC);
  const anon = await subscribed(connectAs());
  await waitFor(() => workOf(anon, work.workId), 'the work, before');

  await owner.conn.reducers.updateWork({
    workId: work.workId,
    title: work.title,
    visibility: PRIVATE,
    settingsJson: work.settingsJson,
  });
  await waitFor(() => (workOf(anon, work.workId) === undefined ? true : undefined), 'the work to go');
});

// ---------------------------------------------------------------------------
// Workers (M16.3): identities the owner authorizes to write for a work
// ---------------------------------------------------------------------------

/** A worker connects the way decision 0005 says: a plain SpacetimeDB token, never signed in. */
const connectWorker = () => subscribed(connectAs());

function authorizationsOf(caller: Caller, workId: bigint) {
  return [...caller.conn.db.visibleWorkWorkers.iter()].filter((row) => row.workId === workId);
}

test('an authorized worker reads its private work, and loses it when revoked', async () => {
  const work = await makeWork(PRIVATE);
  const worker = await connectWorker();
  expect(workOf(worker, work.workId), 'before it is authorized').toBeUndefined();

  await owner.conn.reducers.authorizeWorker({ workId: work.workId, worker: worker.identity });
  await waitFor(() => workOf(worker, work.workId), 'the private work, for its worker');
  expect(authorizationsOf(worker, work.workId).map((row) => row.worker.toHexString())).toEqual([
    worker.identity.toHexString(),
  ]);
  // The owner sees the authorization too, and authorizing again adds no second row.
  await owner.conn.reducers.authorizeWorker({ workId: work.workId, worker: worker.identity });
  await waitFor(() => (authorizationsOf(owner, work.workId).length === 1 ? true : undefined), 'one row');

  await owner.conn.reducers.revokeWorker({ workId: work.workId, worker: worker.identity });
  await waitFor(() => (workOf(worker, work.workId) === undefined ? true : undefined), 'the work to go');
  expect(authorizationsOf(worker, work.workId)).toEqual([]);
  expect(authorizationsOf(owner, work.workId)).toEqual([]);
});

test('only the owner authorizes or revokes a worker', async () => {
  const work = await makeWork(PUBLIC);
  const stranger = await subscribed(connectSignedIn(issuer));
  const worker = await connectWorker();
  const args = { workId: work.workId, worker: worker.identity };

  expect(await refusalFrom(stranger.conn.reducers.authorizeWorker(args))).toContain(NOT_WORK_OWNER);
  // An authorized worker cannot pass its authority on, or revoke anyone.
  await owner.conn.reducers.authorizeWorker(args);
  await waitFor(() => (authorizationsOf(worker, work.workId).length === 1 ? true : undefined), 'authorized');
  const another = { workId: work.workId, worker: stranger.identity };
  expect(await refusalFrom(worker.conn.reducers.authorizeWorker(another))).toBe('Sign in to make changes.');
  expect(await refusalFrom(stranger.conn.reducers.revokeWorker(args))).toContain(NOT_WORK_OWNER);
  expect(authorizationsOf(owner, work.workId), 'nothing changed').toHaveLength(1);

  // The control: the same revoke, from the owner.
  expect(await refusalFrom(owner.conn.reducers.revokeWorker(args))).toBe('');
  await waitFor(() => (authorizationsOf(owner, work.workId).length === 0 ? true : undefined), 'revoked');
});

test('a stranger cannot see who writes for a work', async () => {
  const work = await makeWork(PUBLIC);
  const worker = await connectWorker();
  await owner.conn.reducers.authorizeWorker({ workId: work.workId, worker: worker.identity });
  await waitFor(() => (authorizationsOf(owner, work.workId).length === 1 ? true : undefined), 'authorized');

  const stranger = await subscribed(connectSignedIn(issuer));
  // The work is public, so the stranger's subscription is settled once it is there.
  await waitFor(() => workOf(stranger, work.workId), 'the public work, for the stranger');
  expect(authorizationsOf(stranger, work.workId)).toEqual([]);
});

// ---------------------------------------------------------------------------
// Schemas and views (M16.5)
// ---------------------------------------------------------------------------

/** The exact text of `rules::NOT_WORK_WRITER`. */
const NOT_WORK_WRITER = 'Only the owner of this work, or a worker it authorized, can do that.';
const NOT_SIGNED_IN = 'Sign in to make changes.';

const SCHEMA = JSON.stringify({ type: 'object', properties: { tags: { type: 'array' } } });
const VIEW = JSON.stringify({
  version: 1,
  slot: 'side',
  blocks: [
    { block: 'heading', text: 'A demo panel' },
    { block: 'tags', label: 'Tags', field: '/tags' },
  ],
});

function schemasOf(caller: Caller, workId: bigint) {
  return [...caller.conn.db.visibleWorkSchemas.iter()].filter((row) => row.workId === workId);
}

test('a schema and its view are read by whoever can read the work', async () => {
  const publicWork = await makeWork(PUBLIC);
  const privateWork = await makeWork(PRIVATE);
  for (const work of [publicWork, privateWork]) {
    await owner.conn.reducers.registerSchema({
      workId: work.workId,
      schemaId: 'demo.sheet.v1',
      jsonSchema: SCHEMA,
      viewManifest: VIEW,
    });
  }
  const mine = await waitFor(() => schemasOf(owner, privateWork.workId)[0], 'the private schema');
  expect(mine.schemaId).toBe('demo.sheet.v1');
  expect(mine.viewManifest).toBe(VIEW);

  const anon = await subscribed(connectAs());
  const theirs = await waitFor(() => schemasOf(anon, publicWork.workId)[0], 'the public schema');
  expect(theirs.jsonSchema).toBe(SCHEMA);
  expect(schemasOf(anon, privateWork.workId), 'a private work keeps its schemas').toEqual([]);
});

test('a worker registers a schema, and is refused from its very next call once revoked', async () => {
  const work = await makeWork(PRIVATE);
  const worker = await connectWorker();
  await owner.conn.reducers.authorizeWorker({ workId: work.workId, worker: worker.identity });
  await waitFor(() => workOf(worker, work.workId), 'the work, for its worker');

  const register = (schemaId: string) =>
    refusalFrom(
      worker.conn.reducers.registerSchema({ workId: work.workId, schemaId, jsonSchema: SCHEMA, viewManifest: VIEW }),
    );
  // The worker's token is not signed in (decision 0005), and it writes anyway.
  expect(await register('demo.first.v1')).toBe('');
  await waitFor(() => schemasOf(owner, work.workId)[0], 'the worker’s schema');
  expect(schemasOf(owner, work.workId)[0]?.registeredBy.toHexString()).toBe(worker.identity.toHexString());

  await owner.conn.reducers.revokeWorker({ workId: work.workId, worker: worker.identity });
  // No waiting for the revocation to reach anyone: the next call is the test.
  expect(await register('demo.second.v1')).toBe(NOT_SIGNED_IN);
  expect(schemasOf(owner, work.workId).map((row) => row.schemaId)).toEqual(['demo.first.v1']);
});

test('register_schema is refused for a stranger, and for a worker of another work', async () => {
  const work = await makeWork(PUBLIC);
  const elsewhere = await makeWork(PUBLIC);
  const stranger = await subscribed(connectSignedIn(issuer));
  const otherWorker = await connectWorker();
  await owner.conn.reducers.authorizeWorker({ workId: elsewhere.workId, worker: otherWorker.identity });
  await waitFor(() => (authorizationsOf(otherWorker, elsewhere.workId).length === 1 ? true : undefined), 'authorized');

  const args = { workId: work.workId, schemaId: 'demo.v1', jsonSchema: SCHEMA, viewManifest: undefined };
  expect(await refusalFrom(stranger.conn.reducers.registerSchema(args))).toBe(NOT_WORK_WRITER);
  expect(await refusalFrom(otherWorker.conn.reducers.registerSchema(args))).toBe(NOT_SIGNED_IN);
  // The control: the same call, from the owner.
  expect(await refusalFrom(owner.conn.reducers.registerSchema(args))).toBe('');
});

test('a malformed view, or a changed schema under an old id, is refused', async () => {
  const work = await makeWork(PRIVATE);
  const register = (schemaId: string, jsonSchema: string, viewManifest?: string) =>
    refusalFrom(owner.conn.reducers.registerSchema({ workId: work.workId, schemaId, jsonSchema, viewManifest }));
  const withBlock = (block: object) => JSON.stringify({ version: 1, slot: 'main', blocks: [block] });

  expect(await register('demo.v1', SCHEMA, withBlock({ block: 'chart', field: '/x' }))).toContain('"chart"');
  expect(await register('demo.v1', SCHEMA, withBlock({ block: 'list', field: 'x' }))).toContain('JSON Pointer');
  expect(await register('demo.v1', SCHEMA, JSON.stringify({ version: 1, slot: 'footer', blocks: [] }))).toContain(
    'slot',
  );
  expect(await register('demo.v1', SCHEMA, withBlock({ block: 'list', field: '/x' })), 'the control').toBe('');

  // The same schema again replaces the view. A different one under the same id does not.
  expect(await register('demo.v1', SCHEMA, VIEW)).toBe('');
  await waitFor(() => (schemasOf(owner, work.workId)[0]?.viewManifest === VIEW ? true : undefined), 'the new view');
  expect(await register('demo.v1', '{"type":"string"}')).toContain('demo.v1.v2');
  expect(schemasOf(owner, work.workId)).toHaveLength(1);
});

test('the work tables themselves cannot be subscribed to, only the views', async () => {
  const raw = async (sql: string) => {
    const anon = await connectAs();
    opened.push(anon);
    return new Promise<'applied' | 'refused' | 'timedOut'>((resolve) => {
      anon.conn
        .subscriptionBuilder()
        .onApplied(() => resolve('applied'))
        .onError(() => resolve('refused'))
        .subscribe(sql);
      setTimeout(() => resolve('timedOut'), 15_000);
    });
  };
  expect(await raw('SELECT * FROM visible_works'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM visible_work_workers'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM works')).toBe('refused');
  expect(await raw('SELECT * FROM work_workers')).toBe('refused');
  expect(await raw('SELECT * FROM visible_work_schemas'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM work_schemas')).toBe('refused');
  expect(await raw('SELECT * FROM visible_branches'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM branches')).toBe('refused');
  expect(await raw('SELECT * FROM visible_nodes'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM nodes')).toBe('refused');
  expect(await raw('SELECT * FROM visible_node_documents'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM node_documents')).toBe('refused');
  expect(await raw('SELECT * FROM visible_owner_state'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM owner_state')).toBe('refused');
  expect(await raw('SELECT * FROM visible_requests'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM requests')).toBe('refused');
  expect(await raw('SELECT * FROM claim_expiries')).toBe('refused');
  expect(await raw('SELECT * FROM visible_work_presence'), 'the control').toBe('applied');
  expect(await raw('SELECT * FROM work_presence')).toBe('refused');
});

// ---------------------------------------------------------------------------
// Branches (M17.2): a work's timeline, starting with the trunk made with it
// ---------------------------------------------------------------------------

function branchesOf(caller: Caller, workId: bigint) {
  return [...caller.conn.db.visibleBranches.iter()].filter((b) => b.workId === workId);
}

test('a work is made with its trunk, which whoever can read the work reads', async () => {
  const privateWork = await makeWork(PRIVATE);
  const publicWork = await makeWork(PUBLIC);

  const trunk = await waitFor(() => branchesOf(owner, privateWork.workId)[0], 'the trunk, for its owner');
  expect(branchesOf(owner, privateWork.workId), 'exactly one branch').toHaveLength(1);
  expect(trunk.owner.toHexString()).toBe(owner.identity.toHexString());
  expect(trunk.forkNode, 'a trunk was not forked').toBeUndefined();
  expect(trunk.head, 'nothing has been appended yet').toBeUndefined();
  expect(trunk.visibility.tag).toBe('Public');
  expect(trunk.hidden).toBe(false);

  const worker = await connectWorker();
  await owner.conn.reducers.authorizeWorker({ workId: privateWork.workId, worker: worker.identity });
  await waitFor(() => branchesOf(worker, privateWork.workId)[0], 'the private trunk, for its worker');

  const anon = await subscribed(connectAs());
  const readers: [string, Caller][] = [
    ['a signed-in stranger', await subscribed(connectSignedIn(issuer))],
    ['an anonymous caller', anon],
  ];
  for (const [who, reader] of readers) {
    // Wait on the public trunk first, so "not there" is a settled answer.
    await waitFor(() => branchesOf(reader, publicWork.workId)[0], `the public trunk, for ${who}`);
    expect(branchesOf(reader, privateWork.workId), who).toEqual([]);
  }

  // A branch is never more visible than its work.
  await owner.conn.reducers.updateWork({
    workId: publicWork.workId,
    title: publicWork.title,
    visibility: PRIVATE,
    settingsJson: publicWork.settingsJson,
  });
  await waitFor(() => (branchesOf(anon, publicWork.workId).length === 0 ? true : undefined), 'the trunk to go');
});

// ---------------------------------------------------------------------------
// Nodes (M17.3): appended at a branch's head, and only there
// ---------------------------------------------------------------------------

/** The exact text of `rules::NOT_AT_HEAD` and `rules::NOT_BRANCH_WRITER`. */
const NOT_AT_HEAD = 'This branch has moved on since you last saw it. Add to its latest step instead.';
const NOT_BRANCH_WRITER = 'Only the owner of this branch, or a worker its work authorized, can add to it.';

function nodesOf(caller: Caller, branchId: bigint) {
  return [...caller.conn.db.visibleNodes.iter()].filter((n) => n.branchId === branchId);
}

async function trunkOf(work: Work) {
  return waitFor(() => branchesOf(owner, work.workId)[0], 'the trunk');
}

/** Append as `caller`, then wait for the owner to see the branch's head move. */
async function append(caller: Caller, branchId: bigint, parent: string | undefined, payloadJson: string) {
  await caller.conn.reducers.appendNode({ branchId, parent, payloadJson });
  return waitFor(() => {
    const head = [...owner.conn.db.visibleBranches.iter()].find((b) => b.branchId === branchId)?.head;
    return head !== undefined && head !== parent ? head : undefined;
  }, 'the head to move');
}

test('nodes are appended at the head, as a line, and each becomes the head', async () => {
  const work = await makeWork(PRIVATE);
  const trunk = await trunkOf(work);

  const first = await append(owner, trunk.branchId, undefined, '{"say":"hello"}');
  const second = await append(owner, trunk.branchId, first, '{"say":"again"}');
  expect(first).toMatch(/^[0-7][0-9A-HJKMNP-TV-Z]{25}$/);
  expect(second > first, 'a later node sorts later').toBe(true);

  const nodes = await waitFor(() => {
    const n = nodesOf(owner, trunk.branchId);
    return n.length === 2 ? n : undefined;
  }, 'both nodes');
  const byId = new Map(nodes.map((n) => [n.nodeId, n]));
  const root = byId.get(first);
  const next = byId.get(second);
  expect(root?.parent, 'the first node of a trunk has no parent').toBeUndefined();
  expect(next?.parent).toBe(first);
  for (const n of [root, next]) {
    expect(n?.workId).toBe(work.workId);
    expect(n?.role.tag).toBe('Human');
    expect(n?.author.toHexString()).toBe(owner.identity.toHexString());
  }
  expect(next?.payloadJson, 'the payload is kept as written').toBe('{"say":"again"}');
});

test('an append anywhere but the head is refused, and changes nothing', async () => {
  const work = await makeWork(PRIVATE);
  const { branchId } = await trunkOf(work);
  const first = await append(owner, branchId, undefined, '{}');
  const second = await append(owner, branchId, first, '{}');

  const attempt = (parent: string | undefined) =>
    refusalFrom(owner.conn.reducers.appendNode({ branchId, parent, payloadJson: '{}' }));
  expect(await attempt(first), 'behind the head').toBe(NOT_AT_HEAD);
  expect(await attempt(undefined), 'a second root').toBe(NOT_AT_HEAD);
  expect(await attempt('01ARYZ6S41TSV4RRFFQ69G5FAV'), 'a node that does not exist').toBe(NOT_AT_HEAD);
  expect(nodesOf(owner, branchId)).toHaveLength(2);

  // The control: the same call, at the head, is accepted.
  expect(await attempt(second)).toBe('');
  await waitFor(() => (nodesOf(owner, branchId).length === 3 ? true : undefined), 'the third node');
});

test('a worker appends as a worker, and is refused from its very next call once revoked', async () => {
  const work = await makeWork(PRIVATE);
  const { branchId } = await trunkOf(work);
  const first = await append(owner, branchId, undefined, '{"turn":"human"}');
  const worker = await connectWorker();

  expect(
    await refusalFrom(worker.conn.reducers.appendNode({ branchId, parent: first, payloadJson: '{}' })),
    'before it is authorized',
  ).toBe(NOT_SIGNED_IN);

  await owner.conn.reducers.authorizeWorker({ workId: work.workId, worker: worker.identity });
  const answer = await append(worker, branchId, first, '{"turn":"worker"}');
  const node = await waitFor(() => nodesOf(owner, branchId).find((n) => n.nodeId === answer), 'its node');
  expect(node.role.tag).toBe('Worker');
  expect(node.author.toHexString()).toBe(worker.identity.toHexString());
  await waitFor(() => nodesOf(worker, branchId).find((n) => n.nodeId === answer), 'its node, for the worker');

  await owner.conn.reducers.revokeWorker({ workId: work.workId, worker: worker.identity });
  expect(
    await refusalFrom(worker.conn.reducers.appendNode({ branchId, parent: answer, payloadJson: '{}' })),
  ).toBe(NOT_SIGNED_IN);
});

test('a stranger cannot append, and reads a work’s nodes only if it can read the work', async () => {
  const privateWork = await makeWork(PRIVATE);
  const publicWork = await makeWork(PUBLIC);
  const privateTrunk = await trunkOf(privateWork);
  const publicTrunk = await trunkOf(publicWork);
  const onPrivate = await append(owner, privateTrunk.branchId, undefined, '{}');
  const onPublic = await append(owner, publicTrunk.branchId, undefined, '{}');

  const stranger = await subscribed(connectSignedIn(issuer));
  expect(
    await refusalFrom(
      stranger.conn.reducers.appendNode({ branchId: publicTrunk.branchId, parent: onPublic, payloadJson: '{}' }),
    ),
  ).toBe(NOT_BRANCH_WRITER);
  expect(
    await refusalFrom(stranger.conn.reducers.appendNode({ branchId: 999_999_999n, parent: undefined, payloadJson: '{}' })),
  ).toBe('That branch no longer exists.');

  const anon = await subscribed(connectAs());
  for (const [who, reader] of [
    ['a signed-in stranger', stranger],
    ['an anonymous caller', anon],
  ] as const) {
    // Wait on the public node first, so "not there" is a settled answer.
    await waitFor(() => nodesOf(reader, publicTrunk.branchId).find((n) => n.nodeId === onPublic), who);
    expect(nodesOf(reader, privateTrunk.branchId), who).toEqual([]);
  }
  expect(nodesOf(owner, privateTrunk.branchId).map((n) => n.nodeId)).toEqual([onPrivate]);
});

// ---------------------------------------------------------------------------
// Documents (M18.1): written once, at a branch's head, and read as the node is
// ---------------------------------------------------------------------------

/** The exact text of `rules::NOT_DOCUMENT_WRITER` and `rules::DOCUMENT_NOT_AT_HEAD`. */
const NOT_DOCUMENT_WRITER = 'Only the owner of this branch, or a worker its work authorized, can write its documents.';
const DOCUMENT_NOT_AT_HEAD = 'This step is no longer the latest on its branch. Write documents at the latest step.';
const SHEET = 'demo.sheet.v1';

function documentsOf(caller: Caller, nodeId: string) {
  return [...caller.conn.db.visibleNodeDocuments.iter()].filter((d) => d.nodeId === nodeId);
}

async function registerSheet(work: Work) {
  await owner.conn.reducers.registerSchema({
    workId: work.workId,
    schemaId: SHEET,
    jsonSchema: SCHEMA,
    viewManifest: undefined,
  });
}

const put = (caller: Caller, nodeId: string, bodyJson: string, schemaId = SHEET) =>
  refusalFrom(caller.conn.reducers.putDocument({ nodeId, schemaId, bodyJson }));

test('a document is written once, at the head, and read by whoever reads its node', async () => {
  const work = await makeWork(PUBLIC);
  await registerSheet(work);
  const { branchId } = await trunkOf(work);
  const first = await append(owner, branchId, undefined, '{}');

  expect(await put(owner, first, '{"tags":["new"]}')).toBe('');
  const anon = await subscribed(connectAs());
  for (const reader of [owner, anon]) {
    const [doc] = await waitFor(() => {
      const docs = documentsOf(reader, first);
      return docs.length === 1 ? docs : undefined;
    }, 'the document');
    expect(doc?.schemaId).toBe(SHEET);
    expect(doc?.bodyJson, 'the body is kept as written').toBe('{"tags":["new"]}');
    expect(doc?.branchId).toBe(branchId);
    expect(doc?.workId).toBe(work.workId);
    expect(doc?.author.toHexString()).toBe(owner.identity.toHexString());
  }

  // The same bytes again change nothing, so a lost answer can be retried. Anything
  // else is refused: a document is never changed.
  expect(await put(owner, first, '{"tags":["new"]}'), 'a retry').toBe('');
  expect(await put(owner, first, '{"tags":["changed"]}')).toContain('never changed');
  expect(await put(owner, first, '{ "tags": ["new"] }'), 'the same value, spelled differently').toContain(
    'never changed',
  );
  expect(await put(owner, first, '{}', 'demo.unregistered.v1')).toContain('is not a schema registered');
  expect(await put(owner, first, 'x'.repeat(256 * 1024 + 1), 'demo.other.v1')).toContain('256 KiB');

  // Once the branch moves on, the step behind its head is closed to new documents.
  await owner.conn.reducers.registerSchema({
    workId: work.workId,
    schemaId: 'demo.other.v1',
    jsonSchema: SCHEMA,
    viewManifest: undefined,
  });
  const second = await append(owner, branchId, first, '{}');
  expect(await put(owner, first, '{}', 'demo.other.v1'), 'behind the head').toBe(DOCUMENT_NOT_AT_HEAD);
  expect(await put(owner, second, '{}', 'demo.other.v1'), 'the control, at the head').toBe('');
  await waitFor(() => documentsOf(owner, second)[0], 'the second document');
  expect(documentsOf(owner, first).map((d) => d.bodyJson), 'the first document is untouched').toEqual([
    '{"tags":["new"]}',
  ]);
});

test('a worker writes documents, a stranger cannot, and a revoked worker is refused at once', async () => {
  const work = await makeWork(PUBLIC);
  await registerSheet(work);
  const { branchId } = await trunkOf(work);
  const head = await append(owner, branchId, undefined, '{}');
  const worker = await connectWorker();
  const stranger = await subscribed(connectSignedIn(issuer));
  const anon = await subscribed(connectAs());

  expect(await put(worker, head, '{}'), 'a worker not yet authorized').toBe(NOT_SIGNED_IN);
  expect(await put(anon, head, '{}')).toBe(NOT_SIGNED_IN);
  expect(await put(stranger, head, '{}')).toBe(NOT_DOCUMENT_WRITER);
  expect(await put(owner, '01ARYZ6S41TSV4RRFFQ69G5FAV', '{}'), 'a node that does not exist').toBe(NODE_GONE);
  expect(documentsOf(owner, head)).toEqual([]);

  await owner.conn.reducers.authorizeWorker({ workId: work.workId, worker: worker.identity });
  expect(await put(worker, head, '{"by":"worker"}'), 'once authorized').toBe('');
  const doc = await waitFor(() => documentsOf(stranger, head)[0], 'the worker’s document, for a stranger');
  expect(doc.author.toHexString()).toBe(worker.identity.toHexString());

  await owner.conn.reducers.revokeWorker({ workId: work.workId, worker: worker.identity });
  const next = await append(owner, branchId, head, '{}');
  expect(await put(worker, next, '{}'), 'its very next call').toBe(NOT_SIGNED_IN);
});

test('a document on a private fork reaches only those who read the fork', async () => {
  const { work, c, forker, fork } = await forkedLine();
  await registerSheet(work);
  const forkHead = fork.head ?? '';
  const stranger = await subscribed(connectSignedIn(issuer));

  expect(await put(forker, c, '{}'), 'the trunk is not the forker’s').toBe(NOT_DOCUMENT_WRITER);
  expect(await put(owner, forkHead, '{}'), 'nor is the fork the work owner’s').toBe(NOT_DOCUMENT_WRITER);
  expect(await put(forker, forkHead, '{"tags":["mine"]}'), 'the control').toBe('');
  expect(await put(owner, c, '{"tags":["trunk"]}')).toBe('');

  await waitFor(() => documentsOf(forker, forkHead)[0], 'the fork’s document, for the forker');
  await waitFor(() => documentsOf(owner, forkHead)[0], 'the fork’s document, for the work’s owner');
  // Wait on the trunk's document first, so "not there" is a settled answer.
  await waitFor(() => documentsOf(stranger, c)[0], 'the trunk’s document, for a stranger');
  expect(documentsOf(stranger, forkHead)).toEqual([]);

  await forker.conn.reducers.shareBranch({ branchId: fork.branchId, visibility: { tag: 'Shared' } });
  await waitFor(() => documentsOf(stranger, forkHead)[0], 'the shared fork’s document, for a stranger');
});

// ---------------------------------------------------------------------------
// Owner-only state (M18.3): written by the work's worker, read by it and the owner
// ---------------------------------------------------------------------------

/** The exact text of `rules::NOT_OWNER_STATE_WRITER`. */
const NOT_OWNER_STATE_WRITER = 'Only a worker this work authorized can write its owner-only state.';
const JOURNAL = { tag: 'Journal' } as const;
const CHECKPOINT = { tag: 'Checkpoint' } as const;

function chunksOf(caller: Caller, workId: bigint) {
  return [...caller.conn.db.visibleOwnerState.iter()]
    .filter((c) => c.workId === workId)
    .sort((a, b) => (a.kind.tag === b.kind.tag ? a.seq - b.seq : a.kind.tag < b.kind.tag ? -1 : 1));
}

const putChunk = (caller: Caller, nodeId: string, kind: typeof JOURNAL | typeof CHECKPOINT, seq: number, body: string) =>
  refusalFrom(caller.conn.reducers.putOwnerState({ nodeId, kind, seq, body }));

/** A public work with one node on its trunk, and a worker it authorized. */
async function workWithWorker() {
  const work = await makeWork(PUBLIC);
  const { branchId } = await trunkOf(work);
  const node = await append(owner, branchId, undefined, '{}');
  const worker = await connectWorker();
  await owner.conn.reducers.authorizeWorker({ workId: work.workId, worker: worker.identity });
  await waitFor(() => workOf(worker, work.workId), 'the work, for its worker');
  return { work, node, worker };
}

test('a worker stores owner-only state in ordered chunks, read by it and the work’s owner', async () => {
  const { work, node, worker } = await workWithWorker();

  expect(await putChunk(worker, node, JOURNAL, 0, 'journal, part one')).toBe('');
  expect(await putChunk(worker, node, JOURNAL, 1, 'journal, part two')).toBe('');
  expect(await putChunk(worker, node, CHECKPOINT, 0, 'a checkpoint')).toBe('');
  for (const reader of [owner, worker]) {
    const chunks = await waitFor(() => {
      const c = chunksOf(reader, work.workId);
      return c.length === 3 ? c : undefined;
    }, 'three chunks');
    expect(chunks.map((c) => [c.kind.tag, c.seq, c.body])).toEqual([
      ['Checkpoint', 0, 'a checkpoint'],
      ['Journal', 0, 'journal, part one'],
      ['Journal', 1, 'journal, part two'],
    ]);
    for (const c of chunks) {
      expect(c.nodeId).toBe(node);
      expect(c.writtenBy.toHexString()).toBe(worker.identity.toHexString());
    }
  }

  // A retry of the same bytes changes nothing. Anything else about a stored chunk,
  // a gap, or an oversized chunk is refused.
  expect(await putChunk(worker, node, JOURNAL, 1, 'journal, part two'), 'a retry').toBe('');
  expect(await putChunk(worker, node, JOURNAL, 1, 'rewritten')).toContain('never changed');
  expect(await putChunk(worker, node, JOURNAL, 3, 'a gap')).toContain('the next one for this step is 2');
  expect(await putChunk(worker, node, JOURNAL, 2, 'x'.repeat(256 * 1024 + 1))).toContain('256 KiB');
  expect(await putChunk(worker, '01ARYZ6S41TSV4RRFFQ69G5FAV', JOURNAL, 0, 'x')).toBe(NODE_GONE);
  expect(chunksOf(owner, work.workId)).toHaveLength(3);
});

test('owner-only state is written by no one but the worker, and read by no one else', async () => {
  const { work, node, worker } = await workWithWorker();
  const stranger = await subscribed(connectSignedIn(issuer));
  const anon = await subscribed(connectAs());

  expect(await putChunk(owner, node, JOURNAL, 0, 'x'), 'not even the work’s owner').toBe(NOT_OWNER_STATE_WRITER);
  expect(await putChunk(stranger, node, JOURNAL, 0, 'x')).toBe(NOT_OWNER_STATE_WRITER);
  expect(await putChunk(anon, node, JOURNAL, 0, 'x')).toBe(NOT_SIGNED_IN);
  expect(await putChunk(worker, node, JOURNAL, 0, 'the control')).toBe('');
  await waitFor(() => chunksOf(owner, work.workId)[0], 'the chunk, for the owner');

  // Both readers can read the work and its node, so an empty answer is the view's.
  const { branchId } = await trunkOf(work);
  for (const reader of [stranger, anon]) {
    await waitFor(() => nodesOf(reader, branchId).find((n) => n.nodeId === node), 'the node');
    expect(chunksOf(reader, work.workId)).toEqual([]);
  }

  await owner.conn.reducers.revokeWorker({ workId: work.workId, worker: worker.identity });
  expect(await putChunk(worker, node, JOURNAL, 1, 'x'), 'its very next call').toBe(NOT_SIGNED_IN);
});

// ---------------------------------------------------------------------------
// Forks (M17.4): a new human node beside an existing one, on a branch of one's own
// ---------------------------------------------------------------------------

/** The exact text of `rules::FORKS_OFF` and `rules::NODE_GONE`. */
const FORKS_OFF = 'The owner of this work has not opened it to forks.';
const NODE_GONE = 'That step no longer exists.';
const OPEN = (caps = '') => `{"fork":{"mode":"open"${caps}}}`;

/** Every field of every row, bigints and identities included, as one comparable string. */
const exactly = (rows: unknown[]) =>
  JSON.stringify(rows, (_key, value: unknown) => (typeof value === 'bigint' ? value.toString() : value));

function nodesOn(caller: Caller, branchId: bigint) {
  return nodesOf(caller, branchId).sort((a, b) => (a.nodeId < b.nodeId ? -1 : 1));
}

/** The fork `caller` owns on this work, once its subscription has it. */
function forkOf(caller: Caller, workId: bigint) {
  return waitFor(
    () =>
      branchesOf(caller, workId).find(
        (b) => b.forkNode !== undefined && b.owner.toHexString() === caller.identity.toHexString(),
      ),
    'the fork',
  );
}

/** A public work, open to forks, whose trunk is a line of three nodes. */
async function lineOfThree(settingsJson: string) {
  const work = await makeWork(PUBLIC, settingsJson);
  const { branchId } = await trunkOf(work);
  const a = await append(owner, branchId, undefined, '{"n":1}');
  const b = await append(owner, branchId, a, '{"n":2}');
  const c = await append(owner, branchId, b, '{"n":3}');
  await waitFor(() => (nodesOf(owner, branchId).length === 3 ? true : undefined), 'three nodes');
  return { work, trunkId: branchId, a, b, c };
}

test('a fork is a private sibling, and the branch it came from is byte-identical afterwards', async () => {
  const { work, trunkId, a, b, c } = await lineOfThree(OPEN());
  const nodesBefore = exactly(nodesOn(owner, trunkId));
  const trunkBefore = exactly(branchesOf(owner, work.workId));

  const viewer = await subscribed(connectSignedIn(issuer));
  await waitFor(() => nodesOf(viewer, trunkId).find((n) => n.nodeId === c), 'the trunk, for the viewer');
  await viewer.conn.reducers.fork({ nodeId: b, payloadJson: '{"n":"2, differently"}' });

  const fork = await forkOf(viewer, work.workId);
  expect(fork.visibility.tag, 'private by default').toBe('Private');
  expect(fork.hidden).toBe(false);
  expect(fork.head, 'the fork node is the new branch’s head').toBe(fork.forkNode);
  const [node, ...more] = nodesOf(viewer, fork.branchId);
  expect(more).toEqual([]);
  expect(node?.nodeId).toBe(fork.forkNode);
  expect(node?.parent, 'a sibling of the node forked: its parent is that node’s parent').toBe(a);
  expect(node?.role.tag).toBe('Human');
  expect(node?.author.toHexString()).toBe(viewer.identity.toHexString());
  expect(node?.payloadJson).toBe('{"n":"2, differently"}');

  // The original is untouched: every field of every node, and the trunk's own row.
  await waitFor(() => branchesOf(owner, work.workId).find((br) => br.branchId === fork.branchId), 'the fork, for the work owner');
  expect(exactly(nodesOn(owner, trunkId))).toBe(nodesBefore);
  expect(exactly(branchesOf(owner, work.workId).filter((br) => br.branchId === trunkId))).toBe(trunkBefore);

  // Private: another reader of the work sees the trunk and not the fork.
  const other = await subscribed(connectSignedIn(issuer));
  await waitFor(() => (nodesOf(other, trunkId).length === 3 ? true : undefined), 'the trunk, for another reader');
  expect(branchesOf(other, work.workId).map((br) => br.branchId)).toEqual([trunkId]);
  expect(nodesOf(other, fork.branchId)).toEqual([]);

  // The fork is its owner's line: they append to it, and the work's owner cannot.
  const forkHead = fork.head ?? '';
  expect(
    await refusalFrom(owner.conn.reducers.appendNode({ branchId: fork.branchId, parent: forkHead, payloadJson: '{}' })),
  ).toBe(NOT_BRANCH_WRITER);
  expect(
    await refusalFrom(viewer.conn.reducers.appendNode({ branchId: fork.branchId, parent: forkHead, payloadJson: '{}' })),
  ).toBe('');
});

test('fork is refused when the work’s policy says so, and the owner is bound by none of it', async () => {
  const closed = await lineOfThree('{}');
  const viewer = await subscribed(connectSignedIn(issuer));
  await waitFor(() => nodesOf(viewer, closed.trunkId).find((n) => n.nodeId === closed.b), 'the closed work');
  expect(await refusalFrom(viewer.conn.reducers.fork({ nodeId: closed.b, payloadJson: '{}' }))).toBe(FORKS_OFF);
  // The control, and the owner's exemption: the same call by the owner is accepted.
  expect(await refusalFrom(owner.conn.reducers.fork({ nodeId: closed.b, payloadJson: '{}' }))).toBe('');

  const capped = await lineOfThree(OPEN(',"per_user_per_day":1,"per_day":2'));
  const [first, second, third] = [
    await subscribed(connectSignedIn(issuer)),
    await subscribed(connectSignedIn(issuer)),
    await subscribed(connectSignedIn(issuer)),
  ];
  const forkB = (who: Caller) => refusalFrom(who.conn.reducers.fork({ nodeId: capped.b, payloadJson: '{}' }));
  expect(await forkB(first), 'one under both caps').toBe('');
  expect(await forkB(first), 'the per-user cap').toContain('(1 a day)');
  expect(await forkB(second), 'the second fork on the work').toBe('');
  expect(await forkB(third), 'the per-work cap').toContain('as many forks today');
  expect(await refusalFrom(owner.conn.reducers.fork({ nodeId: capped.b, payloadJson: '{}' })), 'the owner').toBe('');
});

test('fork is refused to a caller who is not signed in, or cannot read the node', async () => {
  const work = await makeWork(PRIVATE, OPEN());
  const { branchId } = await trunkOf(work);
  const secret = await append(owner, branchId, undefined, '{}');

  const stranger = await subscribed(connectSignedIn(issuer));
  expect(await refusalFrom(stranger.conn.reducers.fork({ nodeId: secret, payloadJson: '{}' })), 'a private work’s node').toBe(
    NODE_GONE,
  );
  expect(
    await refusalFrom(stranger.conn.reducers.fork({ nodeId: '01ARYZ6S41TSV4RRFFQ69G5FAV', payloadJson: '{}' })),
    'a node that never existed reads the same',
  ).toBe(NODE_GONE);
  const anon = await subscribed(connectAs());
  expect(await refusalFrom(anon.conn.reducers.fork({ nodeId: secret, payloadJson: '{}' }))).toBe(NOT_SIGNED_IN);
  expect(branchesOf(owner, work.workId), 'no branch was made').toHaveLength(1);
});

// ---------------------------------------------------------------------------
// The request queue (M19.2). A request reaches its maker, the work's owner and its
// workers. The owner's fork caps count a fork request while it waits.
// ---------------------------------------------------------------------------

/** The exact text of `rules::NOT_TURN_TAKER`, `BRANCH_GONE` and `TURN_WAITING`. */
const NOT_TURN_TAKER = 'Only the owner of this branch can take its next turn. Fork it to take a turn of your own.';
const BRANCH_GONE = 'That branch no longer exists.';
const TURN_WAITING = 'Your last turn on this branch is still waiting. Ask again once it is answered.';

function requestsOf(caller: Caller, workId: bigint) {
  return [...caller.conn.db.visibleRequests.iter()].filter((r) => r.workId === workId);
}

/** A public work open to forks, a line of three on its trunk, and an authorized worker. */
async function queueWork(settingsJson = OPEN()) {
  const line = await lineOfThree(settingsJson);
  const worker = await connectWorker();
  await owner.conn.reducers.authorizeWorker({ workId: line.work.workId, worker: worker.identity });
  await waitFor(() => workOf(worker, line.work.workId), 'the work, for its worker');
  return { ...line, worker };
}

test('a turn request is queued at the head, read by its maker, the work’s owner and its worker only', async () => {
  const { work, trunkId, b, worker } = await queueWork();
  const reader = await subscribed(connectSignedIn(issuer));
  await waitFor(() => nodesOf(reader, trunkId).find((n) => n.nodeId === b), 'the trunk, for the reader');
  await reader.conn.reducers.fork({ nodeId: b, payloadJson: '{"n":"2, differently"}' });
  const fork = await forkOf(reader, work.workId);

  expect(await refusalFrom(reader.conn.reducers.requestTurn({ branchId: fork.branchId, text: 'And then?' }))).toBe('');
  const request = await waitFor(() => requestsOf(reader, work.workId)[0], 'the request, for its maker');
  expect(request.kind.tag).toBe('Turn');
  expect(request.status.tag).toBe('Queued');
  expect(request.branchId).toBe(fork.branchId);
  expect(request.nodeId, 'it answers the head').toBe(fork.head);
  expect(request.text).toBe('And then?');
  expect(request.requester.toHexString()).toBe(reader.identity.toHexString());
  expect(request.claimedBy).toBeUndefined();
  expect(request.claimedAt).toBeUndefined();

  // The queue: the work's owner and its worker read it.
  for (const [who, caller] of [
    ['the work’s owner', owner],
    ['its worker', worker],
  ] as const) {
    const seen = await waitFor(() => requestsOf(caller, work.workId)[0], `the request, for ${who}`);
    expect(seen.requestId, who).toBe(request.requestId);
  }
  // Another reader of the same public work does not, and holds no request at all.
  const other = await subscribed(connectSignedIn(issuer));
  await waitFor(() => nodesOf(other, trunkId).find((n) => n.nodeId === b), 'the trunk, for another reader');
  expect([...other.conn.db.visibleRequests.iter()]).toEqual([]);
});

test('request_turn is refused on a branch the caller does not own or cannot read, or while its last turn waits', async () => {
  const { work, trunkId, b } = await queueWork();
  const reader = await subscribed(connectSignedIn(issuer));
  await waitFor(() => nodesOf(reader, trunkId).find((n) => n.nodeId === b), 'the trunk, for the reader');
  const turn = (who: Caller, branchId: bigint, text = 'Go on.') =>
    refusalFrom(who.conn.reducers.requestTurn({ branchId, text }));

  // The trunk is the work owner's line: a reader of it is refused, its owner is not.
  expect(await turn(reader, trunkId), 'a reader of the trunk').toBe(NOT_TURN_TAKER);
  expect(await turn(owner, trunkId), 'the control: the trunk’s owner').toBe('');
  expect(await turn(owner, trunkId), 'a second turn while the first waits').toBe(TURN_WAITING);

  // A private fork is the reader's; to another reader it does not exist.
  await reader.conn.reducers.fork({ nodeId: b, payloadJson: '{}' });
  const fork = await forkOf(reader, work.workId);
  const other = await subscribed(connectSignedIn(issuer));
  expect(await turn(other, fork.branchId), 'someone else’s private fork').toBe(BRANCH_GONE);
  expect(await turn(other, 987_654_321n), 'a branch that never existed reads the same').toBe(BRANCH_GONE);
  expect(await turn(reader, fork.branchId, '  '), 'no words').toBe('Write something to send.');
  const anon = await subscribed(connectAs());
  expect(await turn(anon, fork.branchId)).toBe(NOT_SIGNED_IN);

  await waitFor(() => (requestsOf(owner, work.workId).length === 1 ? true : undefined), 'the one request');
  expect(requestsOf(owner, work.workId).map((r) => r.requester.toHexString())).toEqual([owner.identity.toHexString()]);
});

test('an over-cap fork request is refused by the server, and a waiting one counts against the caps', async () => {
  const closed = await queueWork('{}');
  const viewer = await subscribed(connectSignedIn(issuer));
  await waitFor(() => nodesOf(viewer, closed.trunkId).find((n) => n.nodeId === closed.b), 'the closed work');
  const ask = (who: Caller, nodeId: string) =>
    refusalFrom(who.conn.reducers.requestFork({ nodeId, text: 'What if instead…' }));
  expect(await ask(viewer, closed.b), 'forks off').toBe(FORKS_OFF);
  expect(await ask(owner, closed.b), 'the control, and the owner’s exemption').toBe('');

  const capped = await queueWork(OPEN(',"per_user_per_day":1,"per_day":2'));
  const [first, second, third] = [
    await subscribed(connectSignedIn(issuer)),
    await subscribed(connectSignedIn(issuer)),
    await subscribed(connectSignedIn(issuer)),
  ];
  expect(await ask(first, capped.b), 'one under both caps').toBe('');
  const request = await waitFor(() => requestsOf(first, capped.work.workId)[0], 'the fork request');
  expect(request.kind.tag).toBe('Fork');
  expect(request.nodeId, 'the node to grow from').toBe(capped.b);
  expect(request.branchId).toBe(capped.trunkId);

  expect(await ask(first, capped.b), 'the per-user cap').toContain('(1 a day)');
  // The waiting request is a fork to be: a fork made by hand is refused at the cap too.
  expect(
    await refusalFrom(first.conn.reducers.fork({ nodeId: capped.b, payloadJson: '{}' })),
    'a fork by hand, at the cap',
  ).toContain('(1 a day)');
  expect(await ask(second, capped.b), 'the second on the work').toBe('');
  expect(await ask(third, capped.b), 'the per-work cap').toContain('as many forks today');
  expect(await ask(owner, capped.b), 'the owner').toBe('');

  const stranger = await subscribed(connectSignedIn(issuer));
  const secretWork = await makeWork(PRIVATE, OPEN());
  const secret = await append(owner, (await trunkOf(secretWork)).branchId, undefined, '{}');
  expect(await ask(stranger, secret), 'a private work’s node').toBe(NODE_GONE);
});

// ---------------------------------------------------------------------------
// Claiming requests (M19.3). Only an authorized worker claims, one claim stands at
// a time, and a claim nobody finishes runs out on the database's own timer.
// ---------------------------------------------------------------------------

/** The exact text of the claiming refusals in `rules.rs`. */
const NOT_QUEUE_WORKER = 'Only a worker this work authorized can take its requests.';
const REQUEST_DONE = 'This request has already been answered.';
const REQUEST_TAKEN = 'Another worker has already claimed this request.';
const REQUEST_NOT_CLAIMED = 'Claim this request first. If you had claimed it, your claim ran out.';

/** A queued turn request on a work with two authorized workers, made by its owner. */
async function queuedTurn() {
  const queue = await queueWork();
  const second = await connectWorker();
  await owner.conn.reducers.authorizeWorker({ workId: queue.work.workId, worker: second.identity });
  await waitFor(() => workOf(second, queue.work.workId), 'the work, for the second worker');
  await owner.conn.reducers.requestTurn({ branchId: queue.trunkId, text: 'Go on.' });
  const request = await waitFor(() => requestsOf(owner, queue.work.workId)[0], 'the request');
  for (const worker of [queue.worker, second]) {
    await waitFor(() => requestsOf(worker, queue.work.workId)[0], 'the request, for a worker');
  }
  return { ...queue, workers: [queue.worker, second] as const, requestId: request.requestId };
}

function requestNow(caller: Caller, requestId: bigint) {
  return [...caller.conn.db.visibleRequests.iter()].find((r) => r.requestId === requestId);
}

test('two workers racing for one request leave exactly one claim', async () => {
  const { workers, requestId } = await queuedTurn();
  const outcomes = await Promise.all(
    workers.map((w) => refusalFrom(w.conn.reducers.claimRequest({ requestId }))),
  );
  expect([...outcomes].sort(), 'one claim, one refusal').toEqual(['', REQUEST_TAKEN]);
  const winner = outcomes[0] === '' ? workers[0] : workers[1];
  const loser = winner === workers[0] ? workers[1] : workers[0];

  await waitFor(() => (requestNow(owner, requestId)?.status.tag === 'Claimed' ? true : undefined), 'the claim');
  const claimed = requestNow(owner, requestId);
  expect(claimed?.claimedBy?.toHexString(), 'held by the winner').toBe(winner.identity.toHexString());
  expect(claimed?.claimedAt, 'and stamped').toBeDefined();
  expect(await refusalFrom(winner.conn.reducers.claimRequest({ requestId })), 'a retry by the winner').toBe('');
  expect(exactly([requestNow(owner, requestId)?.claimedAt]), 'the claim stands as it was').toBe(
    exactly([claimed?.claimedAt]),
  );

  // Only the claim's holder finishes it.
  expect(await refusalFrom(loser.conn.reducers.completeRequest({ requestId }))).toBe(REQUEST_TAKEN);
  expect(await refusalFrom(loser.conn.reducers.releaseRequest({ requestId }))).toBe(REQUEST_TAKEN);
  expect(await refusalFrom(winner.conn.reducers.completeRequest({ requestId })), 'the control').toBe('');
  await waitFor(() => (requestNow(owner, requestId)?.status.tag === 'Done' ? true : undefined), 'the request, done');
  expect(requestNow(owner, requestId)?.claimedBy?.toHexString(), 'the record of who answered').toBe(
    winner.identity.toHexString(),
  );
  for (const w of workers) {
    expect(await refusalFrom(w.conn.reducers.claimRequest({ requestId }))).toBe(REQUEST_DONE);
  }
});

test('only an authorized worker claims, and a released claim goes back to the queue', async () => {
  const { work, workers, requestId } = await queuedTurn();
  const [worker] = workers;
  const stranger = await subscribed(connectSignedIn(issuer));
  const anon = await subscribed(connectAs());
  const otherWorker = await connectWorker();
  for (const [who, caller, want] of [
    ['the work’s owner', owner, NOT_QUEUE_WORKER],
    ['a signed-in stranger', stranger, NOT_QUEUE_WORKER],
    ['an anonymous caller', anon, NOT_SIGNED_IN],
    ['a worker of no work', otherWorker, NOT_SIGNED_IN],
  ] as const) {
    expect(await refusalFrom(caller.conn.reducers.claimRequest({ requestId })), who).toBe(want);
  }
  expect(
    await refusalFrom(owner.conn.reducers.claimRequest({ requestId: 987_654_321n })),
    'a request that never existed reads the same',
  ).toBe(NOT_QUEUE_WORKER);
  expect(await refusalFrom(worker.conn.reducers.releaseRequest({ requestId })), 'nothing to release').toBe(
    REQUEST_NOT_CLAIMED,
  );

  expect(await refusalFrom(worker.conn.reducers.claimRequest({ requestId })), 'the control').toBe('');
  await waitFor(() => (requestNow(owner, requestId)?.status.tag === 'Claimed' ? true : undefined), 'the claim');
  expect(await refusalFrom(worker.conn.reducers.releaseRequest({ requestId }))).toBe('');
  await waitFor(() => (requestNow(owner, requestId)?.status.tag === 'Queued' ? true : undefined), 'back in the queue');
  const released = requestNow(owner, requestId);
  expect(released?.claimedBy).toBeUndefined();
  expect(released?.claimedAt).toBeUndefined();

  // A revoked worker is refused from its very next call.
  await owner.conn.reducers.revokeWorker({ workId: work.workId, worker: worker.identity });
  await waitFor(() => (requestNow(worker, requestId) === undefined ? true : undefined), 'the queue, gone from the revoked worker');
  expect(await refusalFrom(worker.conn.reducers.claimRequest({ requestId }))).toBe(NOT_SIGNED_IN);
});

test('a claim nobody finishes runs out, and the request goes back to the queue', async () => {
  test.setTimeout(CLAIM_TIMEOUT_SECS * 1000 + 60_000);
  const { workers, requestId } = await queuedTurn();
  const [slow, other] = workers;
  expect(await refusalFrom(slow.conn.reducers.claimRequest({ requestId }))).toBe('');
  await waitFor(() => (requestNow(owner, requestId)?.status.tag === 'Claimed' ? true : undefined), 'the claim');
  expect(await refusalFrom(other.conn.reducers.claimRequest({ requestId })), 'held, before it runs out').toBe(
    REQUEST_TAKEN,
  );

  // Released by the timer, with no call from anyone: watched on an open subscription.
  const deadline = Date.now() + CLAIM_TIMEOUT_SECS * 1000 + 30_000;
  while (requestNow(owner, requestId)?.status.tag !== 'Queued') {
    if (Date.now() > deadline) throw new Error('the stale claim was never released');
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  expect(requestNow(owner, requestId)?.claimedBy).toBeUndefined();
  expect(await refusalFrom(slow.conn.reducers.completeRequest({ requestId })), 'too late').toBe(REQUEST_NOT_CLAIMED);
  expect(await refusalFrom(other.conn.reducers.claimRequest({ requestId })), 'free to claim again').toBe('');
});

// ---------------------------------------------------------------------------
// Worker presence (M19.4). A worker's heartbeat shows its works' worker online, to
// whoever reads the work, so a waiting request can say why it waits.
// ---------------------------------------------------------------------------

/** The exact text of `rules::NOT_A_WORKER`. */
const NOT_A_WORKER = 'Only a worker that a work authorized can report itself online.';

function presenceOf(caller: Caller, workId: bigint) {
  return [...caller.conn.db.visibleWorkPresence.iter()].find((p) => p.workId === workId);
}

test('a request made while no worker is online shows as waiting, until a worker reports in', async () => {
  const { work, trunkId, worker } = await queueWork();
  await owner.conn.reducers.requestTurn({ branchId: trunkId, text: 'Anyone there?' });
  const request = await waitFor(() => requestsOf(owner, work.workId)[0], 'the request');
  expect(presenceOf(owner, work.workId), 'no worker has ever reported in').toBeUndefined();
  expect(requestWait(request, presenceOf(owner, work.workId), Timestamp.now())).toBe('waitingForWorker');

  expect(await refusalFrom(worker.conn.reducers.heartbeat({}))).toBe('');
  const presence = await waitFor(() => presenceOf(owner, work.workId), 'the worker, online');
  expect(requestWait(request, presence, Timestamp.now())).toBe('queued');
  // Online for three missed beats, and no longer: the server's clock sets it.
  const ahead = presence.onlineUntil.microsSinceUnixEpoch - Timestamp.now().microsSinceUnixEpoch;
  expect(ahead).toBeGreaterThan(60_000_000n);
  expect(ahead).toBeLessThanOrEqual(90_000_000n);

  // Any reader of the work sees it, since any reader may wait on a request there.
  const reader = await subscribed(connectSignedIn(issuer));
  const seen = await waitFor(() => presenceOf(reader, work.workId), 'the presence, for a reader');
  expect(seen.onlineUntil.microsSinceUnixEpoch).toBe(presence.onlineUntil.microsSinceUnixEpoch);
  // A later beat moves it forward.
  expect(await refusalFrom(worker.conn.reducers.heartbeat({}))).toBe('');
  await waitFor(
    () =>
      (presenceOf(owner, work.workId)?.onlineUntil.microsSinceUnixEpoch ?? 0n) > presence.onlineUntil.microsSinceUnixEpoch
        ? true
        : undefined,
    'the next beat',
  );
});

test('only a worker reports itself online, and a private work’s presence reaches none but its readers', async () => {
  const secretWork = await makeWork(PRIVATE);
  const worker = await connectWorker();
  expect(await refusalFrom(worker.conn.reducers.heartbeat({})), 'a worker of no work yet').toBe(NOT_SIGNED_IN);
  await owner.conn.reducers.authorizeWorker({ workId: secretWork.workId, worker: worker.identity });
  await waitFor(() => workOf(worker, secretWork.workId), 'the work, for its worker');
  expect(await refusalFrom(worker.conn.reducers.heartbeat({})), 'the control').toBe('');
  await waitFor(() => presenceOf(owner, secretWork.workId), 'the presence, for the owner');

  expect(await refusalFrom(owner.conn.reducers.heartbeat({})), 'the work’s owner is no worker').toBe(NOT_A_WORKER);
  const stranger = await subscribed(connectSignedIn(issuer));
  expect(await refusalFrom(stranger.conn.reducers.heartbeat({}))).toBe(NOT_A_WORKER);
  const anon = await subscribed(connectAs());
  expect(await refusalFrom(anon.conn.reducers.heartbeat({}))).toBe(NOT_SIGNED_IN);
  for (const who of [stranger, anon]) {
    expect(presenceOf(who, secretWork.workId), 'a stranger to the private work').toBeUndefined();
  }
});

// ---------------------------------------------------------------------------
// Sharing, hiding and purging (M17.5). `shared` reaches every signed-in reader of
// the work, `public` anonymous ones too, and hiding wins over both.
// ---------------------------------------------------------------------------

/** The exact text of `rules::NOT_BRANCH_OWNER`, `NOT_BRANCH_MODERATOR` and the purge refusals. */
const NOT_BRANCH_OWNER = 'Only the owner of this branch can change who reads it.';
const NOT_BRANCH_MODERATOR = 'Only the owner of this work can hide or purge its branches.';
const PURGE_NOT_HIDDEN = 'Hide this branch before purging it.';
const PURGE_TRUNK = "A work's first branch cannot be purged.";
const PURGE_HAS_FORKS = 'Other branches grew from this one. Purge the branches that grew from it first.';

const sees = (caller: Caller, workId: bigint, branchId: bigint) =>
  branchesOf(caller, workId).some((b) => b.branchId === branchId);

/** Wait until `caller` does, or does not, read the branch. */
const settles = (caller: Caller, workId: bigint, branchId: bigint, want: boolean, what: string) =>
  waitFor(() => (sees(caller, workId, branchId) === want ? true : undefined), what);

/** A line of three on a public, open work, and a fork of its middle node by a new reader. */
async function forkedLine() {
  const line = await lineOfThree(OPEN());
  const forker = await subscribed(connectSignedIn(issuer));
  await waitFor(() => nodesOf(forker, line.trunkId).find((n) => n.nodeId === line.c), 'the trunk, for the forker');
  await forker.conn.reducers.fork({ nodeId: line.b, payloadJson: '{"n":"2, mine"}' });
  const fork = await forkOf(forker, line.work.workId);
  return { ...line, forker, fork };
}

test('a shared branch is read by signed-in readers of the work, and a public one by anonymous ones too', async () => {
  const { work, trunkId, forker, fork } = await forkedLine();
  const stranger = await subscribed(connectSignedIn(issuer));
  const anon = await subscribed(connectAs());
  for (const reader of [stranger, anon]) await settles(reader, work.workId, trunkId, true, 'the trunk');
  expect(sees(stranger, work.workId, fork.branchId), 'private, to a stranger').toBe(false);

  // Only the branch's owner shares it: not a stranger, and not the work's owner.
  const shared = { branchId: fork.branchId, visibility: { tag: 'Shared' } as const };
  expect(await refusalFrom(stranger.conn.reducers.shareBranch(shared))).toBe(NOT_BRANCH_OWNER);
  expect(await refusalFrom(owner.conn.reducers.shareBranch(shared))).toBe(NOT_BRANCH_OWNER);
  expect(await refusalFrom(anon.conn.reducers.shareBranch(shared))).toBe(NOT_SIGNED_IN);
  expect(await refusalFrom(forker.conn.reducers.shareBranch(shared)), 'the control').toBe('');

  await settles(stranger, work.workId, fork.branchId, true, 'the shared fork, for a signed-in stranger');
  await waitFor(() => nodesOf(stranger, fork.branchId).find((n) => n.nodeId === fork.forkNode), 'its node');
  expect(sees(anon, work.workId, fork.branchId), 'shared, to an anonymous caller').toBe(false);
  expect(nodesOf(anon, fork.branchId)).toEqual([]);

  await forker.conn.reducers.shareBranch({ branchId: fork.branchId, visibility: { tag: 'Public' } });
  await settles(anon, work.workId, fork.branchId, true, 'the public fork, for an anonymous caller');
  await waitFor(() => nodesOf(anon, fork.branchId).find((n) => n.nodeId === fork.forkNode), 'its node, anonymously');

  // And back: private again, for both.
  await forker.conn.reducers.shareBranch({ branchId: fork.branchId, visibility: { tag: 'Private' } });
  await settles(anon, work.workId, fork.branchId, false, 'private again, anonymously');
  await settles(stranger, work.workId, fork.branchId, false, 'private again, signed in');
});

test('the work’s owner hides any branch from everyone but those who always read it, and unhides it', async () => {
  const { work, trunkId, forker, fork } = await forkedLine();
  await forker.conn.reducers.shareBranch({ branchId: fork.branchId, visibility: { tag: 'Public' } });
  const stranger = await subscribed(connectSignedIn(issuer));
  await settles(stranger, work.workId, fork.branchId, true, 'the public fork');

  const hide = { branchId: fork.branchId, hidden: true };
  expect(await refusalFrom(forker.conn.reducers.hideBranch(hide)), 'not its own branch owner').toBe(NOT_BRANCH_MODERATOR);
  expect(await refusalFrom(stranger.conn.reducers.hideBranch(hide))).toBe(NOT_BRANCH_MODERATOR);
  expect(await refusalFrom(owner.conn.reducers.hideBranch(hide)), 'the control').toBe('');

  await settles(stranger, work.workId, fork.branchId, false, 'hidden from a stranger');
  expect(nodesOf(stranger, fork.branchId)).toEqual([]);
  expect(sees(forker, work.workId, fork.branchId), 'its owner still reads it').toBe(true);
  expect(sees(owner, work.workId, fork.branchId), 'the work’s owner still reads it').toBe(true);

  // The trunk is a branch of the work like any other.
  await owner.conn.reducers.hideBranch({ branchId: trunkId, hidden: true });
  await settles(stranger, work.workId, trunkId, false, 'the trunk, hidden');
  await owner.conn.reducers.hideBranch({ branchId: trunkId, hidden: false });
  await owner.conn.reducers.hideBranch({ branchId: fork.branchId, hidden: false });
  await settles(stranger, work.workId, fork.branchId, true, 'the fork, unhidden');
  await settles(stranger, work.workId, trunkId, true, 'the trunk, unhidden');
});

test('purge deletes a hidden fork whole, and only that, once nothing grew from it', async () => {
  const { work, trunkId, forker, fork } = await forkedLine();
  const forkHead = fork.head ?? '';
  const second = await append(forker, fork.branchId, forkHead, '{"n":"3, mine"}');
  // A fork of the fork's second node: its first node's parent is the fork's first node.
  const grower = await subscribed(connectSignedIn(issuer));
  await forker.conn.reducers.shareBranch({ branchId: fork.branchId, visibility: { tag: 'Shared' } });
  await waitFor(() => nodesOf(grower, fork.branchId).find((n) => n.nodeId === second), 'the fork, for the grower');
  await grower.conn.reducers.fork({ nodeId: second, payloadJson: '{}' });
  const grown = await forkOf(grower, work.workId);
  await settles(owner, work.workId, grown.branchId, true, 'the second fork, for the work owner');
  const trunkBefore = exactly(nodesOn(owner, trunkId));
  const grownBefore = exactly(nodesOn(owner, grown.branchId));

  const purge = (who: Caller, branchId: bigint) => refusalFrom(who.conn.reducers.purgeBranch({ branchId }));
  expect(await purge(owner, fork.branchId), 'not hidden yet').toBe(PURGE_NOT_HIDDEN);
  expect(await purge(owner, trunkId), 'the trunk').toBe(PURGE_TRUNK);
  await owner.conn.reducers.hideBranch({ branchId: fork.branchId, hidden: true });
  expect(await purge(forker, fork.branchId), 'its own owner').toBe(NOT_BRANCH_MODERATOR);
  expect(await purge(owner, fork.branchId), 'a fork grew from it').toBe(PURGE_HAS_FORKS);
  expect(nodesOn(owner, fork.branchId).map((n) => n.nodeId), 'nothing was deleted').toEqual(
    [fork.forkNode, second].sort(),
  );

  // The branch that grew from it goes first, then the fork itself.
  await owner.conn.reducers.hideBranch({ branchId: grown.branchId, hidden: true });
  expect(await purge(owner, grown.branchId)).toBe('');
  await settles(owner, work.workId, grown.branchId, false, 'the second fork, purged');
  expect(await purge(owner, fork.branchId), 'the control').toBe('');
  await settles(owner, work.workId, fork.branchId, false, 'the fork, purged');
  await settles(forker, work.workId, fork.branchId, false, 'the fork, purged, for its owner');

  expect(nodesOf(owner, fork.branchId), 'every node on it is gone').toEqual([]);
  expect(nodesOf(forker, fork.branchId)).toEqual([]);
  expect(nodesOf(owner, grown.branchId)).toEqual([]);
  expect(grownBefore, 'the second fork had nodes to lose').not.toBe('[]');
  expect(exactly(nodesOn(owner, trunkId)), 'the trunk is byte-identical').toBe(trunkBefore);
  expect(await purge(owner, fork.branchId), 'gone means gone').toBe('That branch no longer exists.');
});
