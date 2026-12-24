import { branchPath, chapterPath, nodePath, parseRoute, workPath } from './route';

describe('parseRoute', () => {
  it.each([
    ['/', 'home'],
    ['', 'home'],
    ['/chapter', 'home'],
    ['/chapter/', 'home'],
    ['/chapter/abc', 'home'],
    ['/chapter/-1', 'home'],
    ['/chapter/1/extra', 'home'],
    ['/books/1', 'home'],
  ])('reads %j as the %s route', (path, name) => {
    expect(parseRoute(path).name).toBe(name);
  });

  it('reads a chapter id', () => {
    expect(parseRoute('/chapter/42')).toEqual({ name: 'chapter', chapterId: 42n });
  });

  it('tolerates a trailing slash on a chapter', () => {
    expect(parseRoute('/chapter/42/')).toEqual({ name: 'chapter', chapterId: 42n });
  });

  it('handles an id beyond Number.MAX_SAFE_INTEGER, since chapter_id is u64', () => {
    const big = 9007199254740993n;
    expect(parseRoute(`/chapter/${big}`)).toEqual({ name: 'chapter', chapterId: big });
  });

  it('round-trips through chapterPath', () => {
    expect(parseRoute(chapterPath(7n))).toEqual({ name: 'chapter', chapterId: 7n });
  });
});

describe('work routes (M20.4)', () => {
  const NODE = '01ARZ3NDEKTSV4RRFFQ69G5FAV';

  it.each([
    ['/w/3', { name: 'work', workId: 3n }],
    ['/w/3/', { name: 'work', workId: 3n }],
    ['/w/3/b/9', { name: 'branch', workId: 3n, branchId: 9n }],
    ['/w/3/b/9/', { name: 'branch', workId: 3n, branchId: 9n }],
    [`/n/${NODE}`, { name: 'node', nodeId: NODE }],
    ['/w/9007199254740993', { name: 'work', workId: 9007199254740993n }],
  ])('reads %j', (path, route) => {
    expect(parseRoute(path)).toEqual(route);
  });

  it.each([
    ['/w'],
    ['/w/abc'],
    ['/w/-1'],
    ['/w/3/b'],
    ['/w/3/b/x'],
    ['/w/3/b/9/n'],
    ['/n/short'],
    ['/n/01arz3ndektsv4rrffq69g5fav'],
    ['/n/01ARZ3NDEKTSV4RRFFQ69G5FAI'],
    [`/n/${NODE}0`],
  ])('reads %j as home', (path) => {
    expect(parseRoute(path).name).toBe('home');
  });

  it('round-trips through the path helpers', () => {
    expect(parseRoute(workPath(4n))).toEqual({ name: 'work', workId: 4n });
    expect(parseRoute(branchPath(4n, 5n))).toEqual({
      name: 'branch',
      workId: 4n,
      branchId: 5n,
    });
    expect(parseRoute(nodePath(NODE))).toEqual({ name: 'node', nodeId: NODE });
  });
});
