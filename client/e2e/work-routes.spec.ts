/**
 * The work routes in a real browser (M20.4): `/w/:workId`, `/w/:workId/b/:branchId`
 * and `/n/:nodeId`, against a live database.
 *
 * Decision 0004 measured filtered subscriptions from Node and left "a real browser
 * rendering the hook" unmeasured, naming the first M20.4 route as where it would be.
 * This is that: the page's own websocket frames are read, and every subscription it
 * sends for a work table must carry a `WHERE`. The unit test holds the queries the code
 * builds; this holds what actually crossed the wire.
 *
 * The works are written over the SDK by a signed-in owner and read by the page as an
 * anonymous visitor, which is what a shared link to a public work is.
 */
import { expect, test, type Page } from '@playwright/test';
import type { Work } from '../src/module_bindings/types';
import type { MockIssuer } from './support/mockIssuer';
import { connectSignedIn, startTrustedIssuer, uniqueSub, type Caller } from './support/signIn';

let issuer: MockIssuer;
let owner: Caller;
let forker: Caller;

/** The work under test: a trunk a → b → c, and a public fork at b whose node is b2. */
let story: { work: Work; trunkId: bigint; a: string; b: string; c: string; forkId: bigint; b2: string };
/** Another public work, whose step must never reach a page showing the first. */
let elsewhere: Work;

const ELSEWHERE_STEP = 'a step from some other work';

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
  await new Promise<void>((resolve, reject) => {
    c.conn
      .subscriptionBuilder()
      .onApplied(() => resolve())
      .onError((ctx) => reject(new Error(ctx.event?.message ?? 'subscription refused')))
      .subscribeToAllTables();
  });
  return c;
}

async function makeWork(): Promise<Work> {
  const title = `Work ${uniqueSub('route')}`;
  await owner.conn.reducers.createWork({
    kind: 'demo',
    title,
    visibility: { tag: 'Public' },
    settingsJson: '{"fork":{"mode":"open"}}',
  });
  return waitFor(() => [...owner.conn.db.visibleWorks.iter()].find((w) => w.title === title), title);
}

const trunkOf = (workId: bigint) =>
  waitFor(
    () => [...owner.conn.db.visibleBranches.iter()].find((b) => b.workId === workId && b.forkNode === undefined),
    'the trunk',
  );

/** Append as `caller`, and wait for the owner to see the branch's head move to it. */
async function append(caller: Caller, branchId: bigint, parent: string | undefined, say: string) {
  await caller.conn.reducers.appendNode({ branchId, parent, payloadJson: JSON.stringify({ say }) });
  return waitFor(() => {
    const head = [...owner.conn.db.visibleBranches.iter()].find((b) => b.branchId === branchId)?.head;
    return head !== undefined && head !== parent ? head : undefined;
  }, `the head to move past ${say}`);
}

test.beforeAll(async () => {
  issuer = await startTrustedIssuer();
  owner = await subscribed(connectSignedIn(issuer));
  forker = await subscribed(connectSignedIn(issuer));

  const work = await makeWork();
  const trunkId = (await trunkOf(work.workId)).branchId;
  const a = await append(owner, trunkId, undefined, 'the first step');
  const b = await append(owner, trunkId, a, 'the second step');
  const c = await append(owner, trunkId, b, 'the third step');

  await waitFor(() => [...forker.conn.db.visibleNodes.iter()].find((n) => n.nodeId === b), 'b, for the forker');
  await forker.conn.reducers.fork({ nodeId: b, payloadJson: JSON.stringify({ say: 'the second step, retold' }) });
  const fork = await waitFor(
    () => [...forker.conn.db.visibleBranches.iter()].find((br) => br.workId === work.workId && br.forkNode !== undefined),
    'the fork',
  );
  await forker.conn.reducers.shareBranch({ branchId: fork.branchId, visibility: { tag: 'Public' } });
  story = { work, trunkId, a, b, c, forkId: fork.branchId, b2: fork.forkNode ?? '' };

  elsewhere = await makeWork();
  await append(owner, (await trunkOf(elsewhere.workId)).branchId, undefined, ELSEWHERE_STEP);
});

test.afterAll(async () => {
  owner?.conn.disconnect();
  forker?.conn.disconnect();
  await issuer?.close();
});

/**
 * Every SQL statement the page sends over its websocket. Client messages are
 * uncompressed BSATN, where a string is its UTF-8 bytes after a length, so a query
 * reads straight out of the frame.
 */
function recordQueries(page: Page): string[] {
  const queries: string[] = [];
  page.on('websocket', (ws) => {
    ws.on('framesent', ({ payload }) => {
      const raw = typeof payload === 'string' ? payload : payload.toString('latin1');
      // A length prefix or the next field ends a query: every control byte becomes a break.
      const text = Array.from(raw, (ch) => (ch.charCodeAt(0) < 0x20 ? '\n' : ch)).join('');
      for (const match of text.matchAll(/SELECT [^\n]*/g)) queries.push(match[0]);
    });
  });
  return queries;
}

/** The work tables (`client/src/works/subscriptions.ts`), as the server names them. */
const WORK_TABLE = /\bFROM "?visible_(works|work_workers|work_schemas|branches|nodes|node_documents|owner_state|requests|work_presence)\b/;

/** The steps the timeline shows, in order. */
const steps = (page: Page) => page.locator('.work-timeline .work-node-payload');

test('a work opens on its trunk, and a step opens the story as it was then', async ({ page }) => {
  const queries = recordQueries(page);
  await page.goto(`/w/${story.work.workId}`);
  await expect(page.getByRole('heading', { name: story.work.title })).toBeVisible();
  await expect(steps(page)).toHaveText([/the first step/, /the second step/, /the third step/]);
  await expect(page.getByText(ELSEWHERE_STEP)).toHaveCount(0);
  await expect(page.getByText('the second step, retold'), 'a fork is not the trunk').toHaveCount(0);

  // Into the middle of the branch, in-app: a reload would drop the connection.
  await page.evaluate(() => {
    (window as unknown as Record<string, unknown>).__bocNoReload = true;
  });
  await page.locator('.work-node').nth(1).getByRole('link').click();
  await expect(page).toHaveURL(new RegExp(`/n/${story.b}$`));
  await expect(steps(page)).toHaveText([/the first step/, /the second step/]);
  await expect(page.locator('.work-node[aria-current="step"] .work-node-payload')).toHaveText(/the second step/);
  expect(
    await page.evaluate(() => (window as unknown as Record<string, unknown>).__bocNoReload === true),
    'no reload',
  ).toBe(true);

  // What crossed the wire: work-table queries were sent, and every one was filtered.
  const workQueries = queries.filter((q) => WORK_TABLE.test(q));
  expect(workQueries.length, 'the page subscribed to work tables at all').toBeGreaterThan(0);
  for (const query of workQueries) expect(query, query).toMatch(/\bWHERE\b/);
  expect(workQueries.some((q) => q.includes(`= ${story.work.workId}`)), 'filtered to this work').toBe(true);
});

test('a branch route shows that branch, back through the node it forked from', async ({ page }) => {
  await page.goto(`/w/${story.work.workId}/b/${story.forkId}`);
  await expect(steps(page)).toHaveText([/the first step/, /the second step, retold/]);
  await expect(page.getByText('the third step')).toHaveCount(0);

  await page.goto(`/n/${story.b2}`);
  await expect(page.getByRole('heading', { name: story.work.title })).toBeVisible();
  await expect(steps(page)).toHaveText([/the first step/, /the second step, retold/]);
});

test('a work, branch or step that is not there says so', async ({ page }) => {
  await page.goto('/w/987654321');
  await expect(page.getByText('That work does not exist, or you cannot see it.')).toBeVisible();

  await page.goto(`/w/${story.work.workId}/b/987654321`);
  await expect(page.getByText('That branch does not exist, or you cannot see it.')).toBeVisible();
  await page.goto(`/w/${elsewhere.workId}/b/${story.trunkId}`);
  await expect(
    page.getByText('That branch does not exist, or you cannot see it.'),
    'a branch of another work',
  ).toBeVisible();

  await page.goto('/n/01ARYZ6S41TSV4RRFFQ69G5FAV');
  await expect(page.getByText('That step does not exist, or you cannot see it.')).toBeVisible();

  // The control: the same screens find what is there.
  await page.goto(`/w/${elsewhere.workId}`);
  await expect(steps(page)).toHaveText([new RegExp(ELSEWHERE_STEP)]);
});
