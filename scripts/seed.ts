/**
 * Seed the demo book.
 *
 * Run it with the dev container's toolchain, from the client (whose node_modules and
 * generated bindings it uses):
 *
 *   ./scripts/dev.sh run 'cd client && npm run seed'
 *
 * The demo graph is the shape the product exists to show — a diamond, so two
 * branches must both complete before the join unlocks, plus an optional side branch
 * and a pinned appendix that is reachable regardless of its prerequisite:
 *
 *   Foundations ──┬─> Attractors ──┬─> Synthesis ──> Appendix (pinned)
 *                 └─> Bifurcation ─┘
 *                 └─> Aside (optional)
 *
 * Idempotent: it looks for the demo book by title and does nothing if it is already
 * there. Re-running after a `spacetime publish --clear-database` seeds again.
 *
 * It signs in, because since M15.3 a caller who is not signed in writes nothing.
 * `BOC_SEED_TOKEN`, if set, is the ID token it connects with: a real sign-in, which is
 * the only kind the hosted module accepts. Otherwise, against a local server, it mints
 * one from the mock issuer that `deploy.sh local` builds the module to trust, always
 * for the same subject. So the seed is one identity on every run, and owns the demo
 * book it made. Against any other server, with no token, it connects anonymously and
 * the first write is refused.
 */
import { DbConnection } from '../client/src/module_bindings';
import type { BlockType } from '../client/src/module_bindings/types';
import {
  createMinter,
  startIssuer,
  type MockIssuer,
} from '../client/e2e/support/mockIssuer';

const URI = process.env.SPACETIME_URI ?? 'ws://localhost:3000';
const DB_NAME = process.env.SPACETIME_DB_NAME ?? 'book-of-chaos';

const BOOK_TITLE = 'Chaos, Briefly';
/** Named because the idempotency check looks for it by title. */
const QUIZ_BLOCK_TITLE = 'Check yourself';

type QuizSpec = {
  passThreshold: number;
  questions: {
    promptHtml: string;
    options: { textHtml: string; isCorrect: boolean }[];
  }[];
};

type BlockSpec = {
  title: string;
  bodyHtml: string;
  blockType?: BlockType;
  url?: string;
  isOptional?: boolean;
  /** Only on a `Quiz` block: written with `set_quiz` after the block exists. */
  quiz?: QuizSpec;
};

type ChapterSpec = {
  key: string;
  title: string;
  description: string;
  isOptional?: boolean;
  isPinned?: boolean;
  /** Keys of the chapters this one waits on. */
  dependsOn?: string[];
  blocks: BlockSpec[];
};

const CHAPTERS: ChapterSpec[] = [
  {
    key: 'foundations',
    title: 'Foundations',
    description: 'What a dynamical system is, and why small differences matter.',
    blocks: [
      {
        title: 'State and evolution',
        bodyHtml:
          '<h2>State and evolution</h2><p>A <em>dynamical system</em> is a rule that says where a point goes next. Nothing more.</p><p>The rule can be simple and the behaviour it produces can be inexhaustible. That gap is the whole subject.</p>',
      },
      {
        title: 'Sensitive dependence',
        bodyHtml:
          '<h2>Sensitive dependence</h2><p>Two states that begin arbitrarily close together can end up arbitrarily far apart. Prediction fails not because the rule is unknown, but because your knowledge of the starting point is finite.</p><ul><li>The rule is deterministic.</li><li>The outcome is unforecastable.</li><li>Both statements are true at once.</li></ul>',
      },
      {
        // The gate the whole of v0.2 exists for: Foundations is the root of the
        // graph, so nothing downstream opens until this is passed. One
        // single-answer question and one multi-answer one, because those are two
        // different controls and only a browser proves both work.
        title: QUIZ_BLOCK_TITLE,
        bodyHtml:
          '<h2>Before you go on</h2><p>Both questions, both right. The grading happens on the server.</p>',
        blockType: { tag: 'Quiz' },
        quiz: {
          passThreshold: 100,
          questions: [
            {
              promptHtml: '<p>What makes a chaotic system unpredictable?</p>',
              options: [
                {
                  textHtml: 'Sensitive dependence on initial conditions',
                  isCorrect: true,
                },
                { textHtml: 'Randomness in the rule itself', isCorrect: false },
              ],
            },
            {
              promptHtml: '<p>Which of these are true of a strange attractor?</p>',
              options: [
                { textHtml: 'Trajectories stay inside it', isCorrect: true },
                { textHtml: 'Trajectories never repeat inside it', isCorrect: true },
                { textHtml: 'It is a single fixed point', isCorrect: false },
              ],
            },
          ],
        },
      },
    ],
  },
  {
    key: 'attractors',
    title: 'Attractors',
    description: 'Where trajectories end up when they do not settle down.',
    dependsOn: ['foundations'],
    blocks: [
      {
        title: 'Fixed points and cycles',
        bodyHtml:
          '<h2>Fixed points and cycles</h2><p>The tame outcomes: a system that stops moving, or one that repeats. Everything interesting is what happens when neither is available.</p>',
      },
      {
        title: 'Strange attractors',
        bodyHtml:
          '<h2>Strange attractors</h2><p>A bounded region that trajectories are drawn into and never leave, yet never repeat inside. Confined and non-repeating — that is what makes it strange.</p>',
      },
      {
        title: 'The Lorenz system',
        bodyHtml:
          '<p>Three equations, no closed-form solution, and a shape everyone recognises.</p>',
        blockType: { tag: 'ResourceLink' },
        url: 'https://en.wikipedia.org/wiki/Lorenz_system',
      },
    ],
  },
  {
    key: 'bifurcation',
    title: 'Bifurcation',
    description: 'How a system changes its mind as a parameter moves.',
    dependsOn: ['foundations'],
    blocks: [
      {
        title: 'Period doubling',
        bodyHtml:
          '<h2>Period doubling</h2><p>Turn one knob slowly. A stable point becomes a two-cycle, then a four-cycle, then eight — the intervals shrinking geometrically until periodicity gives out entirely.</p>',
      },
      {
        title: 'The route to chaos',
        bodyHtml:
          '<h2>The route to chaos</h2><p>Chaos here is not a sudden failure. It is the accumulation point of an infinite sequence of ordinary, well-behaved changes.</p>',
      },
    ],
  },
  {
    key: 'aside',
    title: 'Aside: Measuring Divergence',
    description: 'Lyapunov exponents, for the curious. Not required.',
    isOptional: true,
    dependsOn: ['foundations'],
    blocks: [
      {
        title: 'Lyapunov exponents',
        bodyHtml:
          '<h2>Lyapunov exponents</h2><p>The average rate at which nearby trajectories separate. Positive means chaotic. It is the closest thing the subject has to a single number.</p>',
      },
    ],
  },
  {
    key: 'synthesis',
    title: 'Synthesis',
    description: 'Putting attractors and bifurcations together.',
    dependsOn: ['attractors', 'bifurcation'],
    blocks: [
      {
        title: 'One picture',
        bodyHtml:
          '<h2>One picture</h2><p>Bifurcation says <em>when</em> a system becomes chaotic; the attractor says <em>what</em> it does afterwards. Neither half is much use alone — which is why this chapter waits for both.</p>',
      },
      {
        title: 'Where this shows up',
        bodyHtml:
          '<h2>Where this shows up</h2><p>Weather, heart rhythms, population ecology, fluid turbulence. The mathematics does not care which.</p>',
      },
    ],
  },
  {
    key: 'appendix',
    title: 'Appendix: Notation',
    description: 'Symbols used throughout. Readable at any time.',
    isPinned: true,
    dependsOn: ['synthesis'],
    blocks: [
      {
        title: 'Symbols',
        bodyHtml:
          '<h2>Symbols</h2><ul><li><code>x&#39;</code> — the next state</li><li><code>&#955;</code> — Lyapunov exponent</li><li><code>r</code> — the parameter being turned</li></ul>',
      },
    ],
  },
];

/** Must match `MOCK_ISSUER_CLIENT` in scripts/deploy.sh. */
const MOCK_ISSUER_PORT = 3200;
const MOCK_CLIENT_ID = 'boc-e2e';
const SEED_SUBJECT = 'demo-seed';

function isLocal(uri: string): boolean {
  const host = new URL(uri.replace(/^ws/, 'http')).hostname;
  return host === 'localhost' || host === '127.0.0.1';
}

/**
 * The token to connect with, and the mock issuer if this process had to serve it.
 *
 * SpacetimeDB fetches the issuer's keys when the token arrives, so the issuer must be
 * listening. If its port is taken, another process (an e2e stage) is already serving
 * it, with the same key (`mockIssuer.ts` keeps one per port), so minting is enough.
 */
async function seedToken(): Promise<{ token?: string; issuer?: MockIssuer }> {
  const given = process.env.BOC_SEED_TOKEN;
  if (given) return { token: given };
  if (!isLocal(URI)) return {};
  const token = createMinter(MOCK_ISSUER_PORT)({
    sub: SEED_SUBJECT,
    aud: MOCK_CLIENT_ID,
    emailVerified: true,
  });
  try {
    return { token, issuer: await startIssuer(MOCK_ISSUER_PORT) };
  } catch {
    return { token };
  }
}

function connect(token: string | undefined): Promise<DbConnection> {
  return new Promise((resolve, reject) => {
    DbConnection.builder()
      .withUri(URI)
      .withDatabaseName(DB_NAME)
      .withToken(token)
      .onConnect((conn) => resolve(conn))
      .onConnectError((_ctx, error) => reject(error))
      .build();
    setTimeout(
      () => reject(new Error(`Timed out connecting to ${URI}/${DB_NAME}`)),
      15_000,
    );
  });
}

/**
 * Reducer calls resolve when the server accepts them, but the caller's own view of
 * the tables catches up on the next subscription update. Everything here reads back
 * an auto-incremented id, so each step waits for the row to appear rather than
 * assuming it has.
 */
async function waitFor<T>(find: () => T | undefined, what: string): Promise<T> {
  for (let attempt = 0; attempt < 100; attempt++) {
    const found = find();
    if (found !== undefined) return found;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`Gave up waiting for ${what}`);
}

/** Create one block, and write its quiz if it has one. */
async function addBlock(
  conn: DbConnection,
  chapterId: bigint,
  block: BlockSpec,
): Promise<void> {
  await conn.reducers.createBlock({
    chapterId,
    title: block.title,
    blockType: block.blockType ?? { tag: 'Reading' },
    bodyHtml: block.bodyHtml,
    url: block.url,
    isOptional: block.isOptional ?? false,
  });
  const created = await waitFor(
    () =>
      [...conn.db.visibleBlocks.iter()].find(
        (b) => b.chapterId === chapterId && b.title === block.title,
      ),
    `block "${block.title}"`,
  );
  console.log(`    block: ${block.title}`);

  if (!block.quiz) return;
  // A separate reducer because the answer key cannot travel on `create_block`:
  // correctness is written into a non-public table, which only `set_quiz` touches.
  await conn.reducers.setQuiz({ blockId: created.blockId, ...block.quiz });
  await waitFor(() => {
    const written = [...conn.db.visibleQuizQuestions.iter()].filter(
      (q) => q.blockId === created.blockId,
    );
    return written.length === block.quiz?.questions.length ? written : undefined;
  }, `the quiz on "${block.title}"`);
  console.log(`      quiz: ${String(block.quiz.questions.length)} questions`);
}

/**
 * Refuse to run against a demo book that predates the quiz.
 *
 * The book seeded before v0.2 has no `Check yourself` block, so the smoke test's
 * fail-then-pass path would fail on a control that is not there — a red gate whose
 * cause is nowhere in the failure. Adding the missing block in place is not an
 * option: a seed from before M15.3 connected anonymously, with a fresh identity every
 * run, so this one does not own the book it created, and `create_block` answers
 * "Only the owner of this book can change it."
 *
 * CI never meets this, because it starts with an empty database. A developer's
 * machine does, because `.devhome/spacetime-data-local` persists by design (M9.6).
 */
function requireCurrentSeed(conn: DbConnection, bookId: bigint): void {
  const foundations = [...conn.db.visibleChapters.iter()].find(
    (c) => c.bookId === bookId && c.title === 'Foundations',
  );
  const hasQuiz =
    foundations !== undefined &&
    [...conn.db.visibleBlocks.iter()].some(
      (b) => b.chapterId === foundations.chapterId && b.title === QUIZ_BLOCK_TITLE,
    );
  if (hasQuiz) return;

  throw new Error(
    `"${BOOK_TITLE}" (book ${String(bookId)}) was seeded before the quiz block existed, ` +
      'and this script cannot add it: an earlier, anonymous seed owns that book. ' +
      'Re-seed with:\n\n  ./scripts/deploy.sh local --clear\n',
  );
}

/**
 * The demo book is the one anonymous visitors can read (M15.3), so the seed turns
 * anonymous access on. A demo book seeded before that setting existed was made by an
 * anonymous identity, so this one cannot change it.
 */
async function openToAnonymousReaders(conn: DbConnection, bookId: bigint): Promise<void> {
  const book = [...conn.db.visibleBooks.iter()].find((b) => b.bookId === bookId);
  if (book?.anonymousAccess) return;
  if (book?.owner.toHexString() !== conn.identity?.toHexString()) {
    throw new Error(
      `"${BOOK_TITLE}" (book ${String(bookId)}) is closed to anonymous readers, and this ` +
        'script cannot open it: an earlier, anonymous seed owns it.' +
        (isLocal(URI)
          ? ' Re-seed with:\n\n  ./scripts/deploy.sh local --clear\n'
          : ' Signed-in readers still see it; anonymous visitors do not.'),
    );
  }
  await conn.reducers.setAnonymousAccess({ bookId, enabled: true });
  await waitFor(
    () =>
      [...conn.db.visibleBooks.iter()].find(
        (b) => b.bookId === bookId && b.anonymousAccess,
      ),
    'the book to be open to anonymous readers',
  );
  console.log(`opened "${BOOK_TITLE}" to anonymous readers`);
}

async function main() {
  const { token, issuer } = await seedToken();
  try {
    await seed(token);
  } finally {
    await issuer?.close();
  }
}

async function seed(token: string | undefined) {
  const conn = await connect(token);
  await conn.subscriptionBuilder().subscribeToAllTables();
  await new Promise((resolve) => setTimeout(resolve, 500));

  const existing = [...conn.db.visibleBooks.iter()].find((b) => b.title === BOOK_TITLE);
  if (existing) {
    requireCurrentSeed(conn, existing.bookId);
    await openToAnonymousReaders(conn, existing.bookId);
    console.log(
      `"${BOOK_TITLE}" is already seeded (book ${existing.bookId}). Nothing to do.`,
    );
    conn.disconnect();
    return;
  }

  await conn.reducers.createBook({
    title: BOOK_TITLE,
    description:
      'A short tour of dynamical systems, arranged as a dependency graph rather than a reading order.',
  });
  const book = await waitFor(
    () => [...conn.db.visibleBooks.iter()].find((b) => b.title === BOOK_TITLE),
    'the book',
  );
  console.log(`book ${book.bookId}: ${book.title}`);

  const chapterIds = new Map<string, bigint>();

  for (const spec of CHAPTERS) {
    await conn.reducers.createChapter({
      bookId: book.bookId,
      title: spec.title,
      description: spec.description,
      isOptional: spec.isOptional ?? false,
      isPinned: spec.isPinned ?? false,
    });
    const chapter = await waitFor(
      () =>
        [...conn.db.visibleChapters.iter()].find(
          (c) => c.bookId === book.bookId && c.title === spec.title,
        ),
      `chapter "${spec.title}"`,
    );
    chapterIds.set(spec.key, chapter.chapterId);
    console.log(`  chapter ${chapter.chapterId}: ${chapter.title}`);

    for (const block of spec.blocks) {
      await addBlock(conn, chapter.chapterId, block);
    }
  }

  // Edges go in after every chapter exists: set_chapter_deps rejects an unknown
  // prerequisite, and a forward reference is unknown until its chapter is created.
  for (const spec of CHAPTERS) {
    if (!spec.dependsOn?.length) continue;
    const chapterId = chapterIds.get(spec.key);
    if (chapterId === undefined) throw new Error(`no chapter for ${spec.key}`);

    const dependsOnChapterIds = spec.dependsOn.map((key) => {
      const id = chapterIds.get(key);
      if (id === undefined) throw new Error(`"${spec.key}" depends on unknown "${key}"`);
      return id;
    });

    await conn.reducers.setChapterDeps({ chapterId, dependsOnChapterIds });
    console.log(`  ${spec.title} depends on ${spec.dependsOn.join(', ')}`);
  }

  await conn.reducers.publishBook({ bookId: book.bookId });
  await waitFor(
    () =>
      [...conn.db.visibleBooks.iter()].find(
        (b) => b.bookId === book.bookId && b.status.tag === 'Published',
      ),
    'the book to be published',
  );
  console.log(`published "${BOOK_TITLE}"`);
  await openToAnonymousReaders(conn, book.bookId);

  conn.disconnect();
}

main().catch((error: unknown) => {
  console.error(error instanceof Error ? error.message : error);
  process.exit(1);
});
