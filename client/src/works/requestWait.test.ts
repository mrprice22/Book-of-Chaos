import { Timestamp } from 'spacetimedb';
import { requestWait } from './requestWait';

const at = (seconds: number) => new Timestamp(BigInt(seconds) * 1_000_000n);
const NOW = at(1_000);
const queued = { status: { tag: 'Queued' as const } };

describe('requestWait', () => {
  it('a queued request with no worker ever online is waiting for one', () => {
    expect(requestWait(queued, undefined, NOW)).toBe('waitingForWorker');
  });

  it('a queued request is queued while a worker is online, and waiting once it lapses', () => {
    expect(requestWait(queued, { onlineUntil: at(1_001) }, NOW)).toBe('queued');
    expect(
      requestWait(queued, { onlineUntil: at(1_000) }, NOW),
      'online until exactly now has lapsed',
    ).toBe('waitingForWorker');
    expect(requestWait(queued, { onlineUntil: at(900) }, NOW)).toBe('waitingForWorker');
  });

  it('a claimed or answered request reads as such whoever is online', () => {
    for (const presence of [
      undefined,
      { onlineUntil: at(900) },
      { onlineUntil: at(2_000) },
    ]) {
      expect(requestWait({ status: { tag: 'Claimed' } }, presence, NOW)).toBe('claimed');
      expect(requestWait({ status: { tag: 'Done' } }, presence, NOW)).toBe('done');
    }
  });
});
