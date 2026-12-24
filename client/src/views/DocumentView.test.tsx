import { render, screen } from '@testing-library/react';
import { t } from '../i18n';
import { DocumentView } from './DocumentView';

// GraphBlock draws through mermaid, which jsdom cannot lay out; no test here draws a
// graph, but the import must not try to.
vi.mock('mermaid', () => ({ default: { render: vi.fn(), initialize: vi.fn() } }));

const SCHEMA = JSON.stringify({
  type: 'object',
  required: ['name'],
  properties: { name: { type: 'string' }, tags: { type: 'array' } },
});
const VIEW = JSON.stringify({
  version: 1,
  slot: 'side',
  blocks: [
    { block: 'heading', field: '/name' },
    { block: 'tags', label: 'Mood', field: '/tags' },
  ],
});

const document = (body: unknown) => ({
  schemaId: 'demo.sheet.v1',
  bodyJson: JSON.stringify(body),
});

describe('DocumentView', () => {
  it('draws a matching document with the blocks its view names', () => {
    render(
      <DocumentView
        document={document({ name: 'Ada', tags: ['calm'] })}
        schema={{ jsonSchema: SCHEMA, viewManifest: VIEW }}
      />,
    );
    expect(screen.getByRole('heading', { name: 'Ada' })).toBeInTheDocument();
    // The label is the integration's own words, shown as given.
    expect(screen.getByRole('heading', { name: 'Mood' })).toBeInTheDocument();
    expect(screen.getByText('calm')).toBeInTheDocument();
  });

  it('shows a document that fails its schema as read-only JSON, and says why', () => {
    const { container } = render(
      <DocumentView
        document={document({ tags: ['calm'] })}
        schema={{ jsonSchema: SCHEMA, viewManifest: VIEW }}
      />,
    );
    expect(
      screen.getByText(t('view.json.failsSchema', { schemaId: 'demo.sheet.v1' })),
    ).toBeInTheDocument();
    expect(container.querySelector('pre')?.textContent).toBe(
      JSON.stringify({ tags: ['calm'] }, null, 2),
    );
    expect(container.querySelector('input, textarea, button')).toBeNull();
  });

  it('shows a document with no view as JSON', () => {
    render(
      <DocumentView
        document={document({ name: 'Ada' })}
        schema={{ jsonSchema: SCHEMA, viewManifest: undefined }}
      />,
    );
    expect(
      screen.getByText(t('view.json.noView', { schemaId: 'demo.sheet.v1' })),
    ).toBeInTheDocument();
    expect(screen.queryByRole('heading')).not.toBeInTheDocument();
  });

  it('shows markup inside a JSON document as text', () => {
    const { container } = render(
      <DocumentView document={document({ name: '<img src=x>' })} schema={undefined} />,
    );
    expect(container.querySelector('img')).toBeNull();
    expect(container.querySelector('pre')?.textContent).toContain('<img src=x>');
  });

  it('redraws when its document changes', () => {
    const schema = { jsonSchema: SCHEMA, viewManifest: VIEW };
    const { rerender } = render(
      <DocumentView document={document({ name: 'Ada' })} schema={schema} />,
    );
    rerender(<DocumentView document={document({ name: 'Grace' })} schema={schema} />);
    expect(screen.getByRole('heading', { name: 'Grace' })).toBeInTheDocument();
  });
});
