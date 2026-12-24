import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { t } from '../../i18n';
import {
  CountdownBlock,
  FieldsBlock,
  GraphBlock,
  HeadingBlock,
  ImageBlock,
  ListBlock,
  TagsBlock,
  TextBlock,
  TrackBlock,
} from './Blocks';

// The graph block draws through the knowledge map, whose Mermaid needs layout jsdom
// does not have. The seam is the library, as in KnowledgeMap.test.tsx.
const mermaidMock = vi.hoisted(() => ({
  render: vi.fn<(id: string, source: string) => Promise<{ svg: string }>>(),
  initialize: vi.fn(),
}));
vi.mock('mermaid', () => ({ default: mermaidMock }));

const EMPTY = t('view.block.empty');
const UNREADABLE = t('view.block.unreadable');

describe('HeadingBlock', () => {
  it('shows its text as a heading', () => {
    render(<HeadingBlock value="Inventory" />);
    expect(screen.getByRole('heading', { name: 'Inventory' })).toBeInTheDocument();
  });

  it('says there is nothing rather than drawing an empty heading', () => {
    render(<HeadingBlock value={undefined} />);
    expect(screen.queryByRole('heading')).not.toBeInTheDocument();
    expect(screen.getByText(EMPTY)).toBeInTheDocument();
  });
});

describe('TextBlock', () => {
  it('shows a label and the text', () => {
    render(<TextBlock label="About" value="A quiet place." />);
    expect(screen.getByRole('heading', { name: 'About' })).toBeInTheDocument();
    expect(screen.getByText('A quiet place.')).toBeInTheDocument();
  });

  it('shows markup in the text as text, never as HTML', () => {
    const { container } = render(<TextBlock value="<b>bold</b><img src=x>" />);
    expect(screen.getByText('<b>bold</b><img src=x>')).toBeInTheDocument();
    expect(container.querySelector('b, img')).toBeNull();
  });

  it('shows a whole document as JSON', () => {
    render(<TextBlock value={{ hp: 3 }} />);
    expect(screen.getByText('{"hp":3}')).toBeInTheDocument();
  });

  it('draws no label when the manifest gave none', () => {
    render(<TextBlock value="x" />);
    expect(screen.queryByRole('heading')).not.toBeInTheDocument();
  });
});

describe('FieldsBlock', () => {
  it('pairs each label with its value, and marks a missing one', () => {
    render(
      <FieldsBlock
        label="Stats"
        items={[
          { label: 'Speed', value: 3 },
          { label: 'Name', value: 'Ada' },
          { label: 'Rank', value: undefined },
        ]}
      />,
    );
    const terms = screen.getAllByRole('term').map((el) => el.textContent);
    const values = screen.getAllByRole('definition').map((el) => el.textContent);
    expect(terms).toEqual(['Speed', 'Name', 'Rank']);
    expect(values).toEqual(['3', 'Ada', t('view.fields.noValue')]);
  });
});

describe('ListBlock', () => {
  it('shows one entry per item', () => {
    render(<ListBlock label="Items" value={['rope', 'lamp']} />);
    expect(screen.getAllByRole('listitem').map((el) => el.textContent)).toEqual([
      'rope',
      'lamp',
    ]);
  });

  it('says so when the list is empty', () => {
    render(<ListBlock value={[]} />);
    expect(screen.getByText(EMPTY)).toBeInTheDocument();
  });

  it('says the document does not fit when the field is not a list', () => {
    render(<ListBlock value="rope, lamp" />);
    expect(screen.getByText(UNREADABLE)).toBeInTheDocument();
    expect(screen.queryByRole('list')).not.toBeInTheDocument();
  });
});

describe('TagsBlock', () => {
  it('shows each tag', () => {
    render(<TagsBlock label="Tags" value={['brave', 'tired']} />);
    expect(screen.getAllByRole('listitem').map((el) => el.textContent)).toEqual([
      'brave',
      'tired',
    ]);
  });

  it('refuses a tag that is not text', () => {
    render(<TagsBlock value={[{ name: 'brave' }]} />);
    expect(screen.getByText(UNREADABLE)).toBeInTheDocument();
  });
});

describe('TrackBlock', () => {
  it('draws one box per entry, marked as the document says, and reads as one sentence', () => {
    const { container } = render(
      <TrackBlock label="Boxes" value={[true, true, false, false]} />,
    );
    expect(
      screen.getByRole('img', { name: t('view.track.summary', { marked: 2, total: 4 }) }),
    ).toBeInTheDocument();
    expect(container.querySelectorAll('.view-track-box')).toHaveLength(4);
    expect(container.querySelectorAll('.view-track-box-marked')).toHaveLength(2);
  });

  it('refuses numbers where booleans belong', () => {
    render(<TrackBlock value={[1, 0]} />);
    expect(screen.getByText(UNREADABLE)).toBeInTheDocument();
    expect(screen.queryByRole('img')).not.toBeInTheDocument();
  });
});

describe('CountdownBlock', () => {
  it('shows a bare number', () => {
    render(<CountdownBlock label="Clock" value={4} />);
    expect(screen.getByText('4')).toBeInTheDocument();
  });

  it('shows a current value against its max, with a meter', () => {
    const { container } = render(<CountdownBlock value={{ current: 2, max: 6 }} />);
    expect(
      screen.getByText(t('view.countdown.ofMax', { current: 2, max: 6 })),
    ).toBeInTheDocument();
    const meter = container.querySelector('meter');
    expect(meter?.getAttribute('value')).toBe('2');
    expect(meter?.getAttribute('max')).toBe('6');
  });

  it('refuses a countdown with no current value', () => {
    render(<CountdownBlock value={{ max: 6 }} />);
    expect(screen.getByText(UNREADABLE)).toBeInTheDocument();
  });
});

describe('GraphBlock', () => {
  beforeEach(() => {
    mermaidMock.render.mockReset();
    mermaidMock.render.mockResolvedValue({ svg: '<svg data-testid="graph"></svg>' });
  });

  it('draws the graph through the knowledge map', async () => {
    render(
      <GraphBlock label="Map" nodes={['a', 'b']} edges={[{ from: 'a', to: 'b' }]} />,
    );
    await waitFor(() => expect(screen.getByTestId('graph')).toBeInTheDocument());
    expect(mermaidMock.render).toHaveBeenCalledWith(
      expect.any(String),
      'flowchart TD\n  n0["a"]\n  n1["b"]\n  n0 --> n1',
    );
  });

  it('draws nothing, and says why, when the nodes are not a list', () => {
    render(<GraphBlock nodes="a" edges={[]} />);
    expect(screen.getByText(UNREADABLE)).toBeInTheDocument();
    expect(mermaidMock.render).not.toHaveBeenCalled();
  });
});

describe('ImageBlock', () => {
  const SRC = 'https://example.com/door.png';

  it('shows an allowed picture with the document alt text, sending no referrer', () => {
    render(<ImageBlock label="Portrait" value={{ src: SRC, alt: 'A red door' }} />);
    const img = screen.getByRole('img', { name: 'A red door' });
    expect(img.getAttribute('src')).toBe(SRC);
    expect(img.getAttribute('referrerpolicy')).toBe('no-referrer');
  });

  it('falls back to the label for alt text', () => {
    render(<ImageBlock label="Portrait" value={SRC} />);
    expect(screen.getByRole('img', { name: 'Portrait' })).toBeInTheDocument();
  });

  it('marks a picture with neither alt nor label as decorative', () => {
    const { container } = render(<ImageBlock value={SRC} />);
    expect(container.querySelector('img')?.getAttribute('alt')).toBe('');
  });

  it('never puts a refused source in the page', () => {
    const { container } = render(<ImageBlock value="javascript:alert(1)" />);
    expect(container.querySelector('img')).toBeNull();
    expect(screen.getByText(UNREADABLE)).toBeInTheDocument();
  });

  it('says so when the picture fails to load, rather than showing a broken one', () => {
    const { container, rerender } = render(<ImageBlock label="Portrait" value={SRC} />);
    const img = container.querySelector('img');
    expect(img).not.toBeNull();
    if (img) fireEvent.error(img);
    expect(screen.getByText(t('view.image.failed'))).toBeInTheDocument();
    expect(container.querySelector('img')).toBeNull();

    // A new source gets its own chance to load.
    rerender(<ImageBlock label="Portrait" value="https://example.com/other.png" />);
    expect(container.querySelector('img')).not.toBeNull();
  });

  it('says there is nothing when the field is absent', () => {
    render(<ImageBlock value={undefined} />);
    expect(screen.getByText(EMPTY)).toBeInTheDocument();
  });
});
