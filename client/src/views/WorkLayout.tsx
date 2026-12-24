import { useMemo, type ReactNode } from 'react';
import { t } from '../i18n';
import { InterpretationView } from './DocumentView';
import { placeDocuments, type Placed, type PlacedDocument } from './layout';

/**
 * The app shell's layout for a work (M20.3): a main column, a side panel, and a composer
 * under the main column, each holding the documents whose views name it. The shell owns
 * the composer itself (M20.7), passed in as `composer`, and documents a view places in
 * the composer slot are drawn just above it.
 *
 * The side panel exists only when some document is placed in it, so a work with no
 * side documents gets the full width. On a narrow screen the slots stack: main, then
 * the composer, then the side panel.
 *
 * Nothing here knows what kind of work it lays out. The book screens do not use it.
 */
export function WorkLayout({
  documents,
  composer,
}: {
  readonly documents: readonly PlacedDocument[];
  readonly composer?: ReactNode;
}) {
  // Interpreting runs every schema check, so it reruns only for a new document list.
  const placement = useMemo(() => placeDocuments(documents), [documents]);
  const hasSide = placement.side.length > 0;
  const hasComposer = composer !== undefined || placement.composer.length > 0;

  return (
    <div className={hasSide ? 'work-layout work-layout-with-side' : 'work-layout'}>
      <section className="work-slot work-slot-main" aria-label={t('work.slot.main')}>
        <Slot placed={placement.main} />
      </section>
      {hasComposer && (
        <section
          className="work-slot work-slot-composer"
          aria-label={t('work.slot.composer')}
        >
          <Slot placed={placement.composer} />
          {composer}
        </section>
      )}
      {hasSide && (
        <aside className="work-slot work-slot-side" aria-label={t('work.slot.side')}>
          <Slot placed={placement.side} />
        </aside>
      )}
    </div>
  );
}

function Slot({ placed }: { readonly placed: readonly Placed[] }) {
  return (
    <>
      {placed.map((document) => (
        <InterpretationView
          key={document.key}
          schemaId={document.schemaId}
          result={document.result}
        />
      ))}
    </>
  );
}
