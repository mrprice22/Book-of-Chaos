import { render, screen, within } from '@testing-library/react';
import { t } from '../i18n';
import type { PlacedDocument } from './layout';
import { WorkLayout } from './WorkLayout';

vi.mock('mermaid', () => ({ default: { render: vi.fn(), initialize: vi.fn() } }));

const doc = (key: string, slot: string | undefined, heading: string): PlacedDocument => ({
  key,
  schemaId: `demo.${key}.v1`,
  bodyJson: JSON.stringify({ heading }),
  schema: {
    jsonSchema: 'true',
    viewManifest:
      slot === undefined
        ? undefined
        : JSON.stringify({
            version: 1,
            slot,
            blocks: [{ block: 'heading', field: '/heading' }],
          }),
  },
});

const region = (key: 'work.slot.main' | 'work.slot.side' | 'work.slot.composer') =>
  screen.getByRole(key === 'work.slot.side' ? 'complementary' : 'region', {
    name: t(key),
  });

describe('WorkLayout', () => {
  it('draws each document in the slot its view names', () => {
    render(
      <WorkLayout
        documents={[
          doc('story', 'main', 'The story so far'),
          doc('sheet', 'side', 'Character'),
          doc('hint', 'composer', 'What next?'),
        ]}
      />,
    );
    expect(
      within(region('work.slot.main')).getByRole('heading', { name: 'The story so far' }),
    ).toBeInTheDocument();
    expect(
      within(region('work.slot.side')).getByRole('heading', { name: 'Character' }),
    ).toBeInTheDocument();
    expect(
      within(region('work.slot.composer')).getByRole('heading', { name: 'What next?' }),
    ).toBeInTheDocument();
  });

  it('has no side panel when nothing is placed in it', () => {
    const { container } = render(
      <WorkLayout documents={[doc('story', 'main', 'Story')]} />,
    );
    expect(screen.queryByRole('complementary')).not.toBeInTheDocument();
    expect(container.firstElementChild?.className).toBe('work-layout');
  });

  it('draws the shell composer in the composer slot, under the documents placed there', () => {
    render(
      <WorkLayout
        documents={[doc('hint', 'composer', 'What next?')]}
        composer={<textarea data-testid="composer" />}
      />,
    );
    const slot = region('work.slot.composer');
    const heading = within(slot).getByRole('heading', { name: 'What next?' });
    const composer = within(slot).getByTestId('composer');
    expect(
      heading.compareDocumentPosition(composer) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  it('has no composer slot when there is no composer and nothing placed there', () => {
    render(<WorkLayout documents={[doc('story', 'main', 'Story')]} />);
    expect(
      screen.queryByRole('region', { name: t('work.slot.composer') }),
    ).not.toBeInTheDocument();
  });

  it('shows a document with no view as JSON in the main column', () => {
    render(<WorkLayout documents={[doc('raw', undefined, 'unused')]} />);
    expect(
      within(region('work.slot.main')).getByText(
        t('view.json.noView', { schemaId: 'demo.raw.v1' }),
      ),
    ).toBeInTheDocument();
  });
});
