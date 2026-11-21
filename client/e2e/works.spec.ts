/**
 * Works, the generic core, against a live database (M16).
 *
 * `works` is a private table, and `visible_works` is the only way to read it: a
 * caller sees the works it owns and every public one. Only the owner changes a work.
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

test('a malformed kind or settings is refused, and a good one is not', async () => {
  const r = owner.conn.reducers;
  const create = (kind: string, settingsJson: string) =>
    refusalFrom(r.createWork({ kind, title: `Refused ${uniqueSub('w')}`, visibility: PRIVATE, settingsJson }));
  expect(await create('Not A Kind', '{}')).toContain('lowercase');
  expect(await create('demo', '[]')).toContain('JSON object');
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

test('the works table itself cannot be subscribed to, only the view', async () => {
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
  expect(await raw('SELECT * FROM works')).toBe('refused');
});
