import { nodeQuery, WORK_TABLES, workQueries } from './subscriptions';

// Decision 0004: the client cache is shared per table, so one unfiltered subscription to
// a work table, anywhere in the client, pulls every work's rows. Two halves hold it:
// every query the work screens subscribe with carries a WHERE, and no other file names
// a work table to subscribe with it some other way.

describe('every work subscription carries a WHERE', () => {
  it.each(Object.entries(workQueries(42n)))(
    '%s is filtered to the work',
    (_name, query) => {
      const sql = query.toSql();
      expect(sql).toMatch(/\bWHERE\b/);
      expect(sql).toMatch(/"work_id" = 42\b/);
    },
  );

  it('the node query is filtered to the node', () => {
    const sql = nodeQuery('01ARZ3NDEKTSV4RRFFQ69G5FAV').toSql();
    expect(sql).toMatch(/\bWHERE\b/);
    expect(sql).toContain('01ARZ3NDEKTSV4RRFFQ69G5FAV');
  });
});

/** Source files (path → text) that name a work table. */
function namingWorkTables(sources: Readonly<Record<string, string>>): string[] {
  const pattern = new RegExp(`\\b(tables|db)\\s*\\.\\s*(${WORK_TABLES.join('|')})\\b`);
  return Object.entries(sources)
    .filter(([, text]) => pattern.test(text))
    .map(([path]) => path);
}

describe('no other file subscribes to a work table', () => {
  it('is caught when planted, so a quiet scan means something', () => {
    expect(
      namingWorkTables({
        '/src/a.tsx': 'const [n] = useTable(tables.visibleNodes);',
        '/src/b.ts': 'conn.db.visibleWorkSchemas.iter()',
        '/src/c.tsx': 'useTable(tables.visibleBooks)',
      }),
    ).toEqual(['/src/a.tsx', '/src/b.ts']);
  });

  it('holds for the client source', () => {
    // Vite keys a file in this directory as `./name.ts`, so that is how the one module
    // allowed to name a work table is left out. It is the only exemption.
    const sources = import.meta.glob<string>(
      [
        '../**/*.{ts,tsx}',
        '!../module_bindings/**',
        '!../**/*.test.{ts,tsx}',
        '!./subscriptions.ts',
      ],
      { query: '?raw', import: 'default', eager: true },
    );
    expect(Object.keys(sources).length).toBeGreaterThan(20);
    expect(Object.keys(sources)).not.toContain('./subscriptions.ts');
    expect(Object.keys(sources)).toContain('./WorkScreen.tsx');
    expect(namingWorkTables(sources)).toEqual([]);
  });
});
