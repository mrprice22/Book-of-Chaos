import { placeDocuments, type PlacedDocument } from './layout';

const view = (slot: string, field = '/name') =>
  JSON.stringify({ version: 1, slot, blocks: [{ block: 'heading', field }] });

const placed = (
  key: string,
  slot: string | undefined,
  body: unknown = { name: key },
): PlacedDocument => ({
  key,
  schemaId: `demo.${key}.v1`,
  bodyJson: JSON.stringify(body),
  schema: {
    jsonSchema: 'true',
    viewManifest: slot === undefined ? undefined : view(slot),
  },
});

const keys = (list: readonly { key: string }[]) => list.map((d) => d.key);

describe('placeDocuments', () => {
  it('puts each drawn document in the slot its view names, keeping their order', () => {
    const placement = placeDocuments([
      placed('story', 'main'),
      placed('sheet', 'side'),
      placed('hint', 'composer'),
      placed('more', 'main'),
      placed('map', 'side'),
    ]);
    expect(keys(placement.main)).toEqual(['story', 'more']);
    expect(keys(placement.side)).toEqual(['sheet', 'map']);
    expect(keys(placement.composer)).toEqual(['hint']);
  });

  it('puts a document shown as JSON in main, whatever its view would have said', () => {
    const failing: PlacedDocument = {
      key: 'bad',
      schemaId: 'demo.bad.v1',
      bodyJson: JSON.stringify({}),
      schema: {
        jsonSchema: JSON.stringify({ required: ['name'] }),
        viewManifest: view('side'),
      },
    };
    const placement = placeDocuments([placed('noview', undefined), failing]);
    expect(keys(placement.main)).toEqual(['noview', 'bad']);
    expect(placement.side).toEqual([]);
    expect(placement.main.map((d) => d.result.kind)).toEqual(['json', 'json']);
  });

  it('places nothing when there is nothing', () => {
    expect(placeDocuments([])).toEqual({ main: [], side: [], composer: [] });
  });
});
