import { describe, expect, it } from 'vitest';
import { ACCEPT, finished, isSupported, runQueue, type Progress, type Sender } from './upload';

const file = (name: string, size = 10) => new File([new Uint8Array(size)], name);

describe('isSupported', () => {
  it('accepts the formats kerpic reads, in any case', () => {
    expect(isSupported('IMG_1.JPG')).toBe(true);
    expect(isSupported('IMG_1.heic')).toBe(true);
    expect(isSupported('PXL_1.dng')).toBe(true);
    expect(isSupported('VID_1.mp4')).toBe(true);
    expect(isSupported('notes.txt')).toBe(false);
    expect(isSupported('jpg')).toBe(false);
    expect(isSupported('.jpg')).toBe(false);
  });

  it('lists HEIC explicitly for iOS pickers', () => {
    expect(ACCEPT.split(',')).toContain('image/heic');
  });
});

describe('runQueue', () => {
  it('sends everything, at most n at a time, and counts outcomes', async () => {
    let active = 0;
    let peak = 0;
    const send: Sender = async (f, onProgress) => {
      active += 1;
      peak = Math.max(peak, active);
      onProgress(f.size / 2);
      await new Promise((r) => setTimeout(r, 1));
      onProgress(f.size);
      active -= 1;
      if (f.name.startsWith('bad')) throw new Error('500 boom');
      return { status: f.name.startsWith('dup') ? 'duplicate' : 'added', path: `inbox/${f.name}` };
    };
    const files = [file('a.jpg'), file('dup.jpg'), file('bad.jpg'), file('b.jpg'), file('c.jpg')];
    const seen: Progress[] = [];
    const p = await runQueue(files, send, {
      concurrency: 2,
      signal: new AbortController().signal,
      onProgress: (x) => seen.push(x),
    });
    expect(peak).toBe(2);
    expect([p.added, p.duplicate, p.failed]).toEqual([3, 1, 1]);
    expect(p.errors).toEqual([{ name: 'bad.jpg', error: '500 boom' }]);
    expect(finished(p)).toBe(5);
    expect(p.bytesSent).toBe(p.bytesTotal);
    // Byte progress never goes backwards.
    const sent = seen.map((x) => x.bytesSent);
    expect(sent).toEqual([...sent].sort((a, b) => a - b));
  });

  it('stops on abort without counting failures', async () => {
    const ctrl = new AbortController();
    const send: Sender = (_f, _p, signal) =>
      new Promise((_resolve, reject) => {
        signal.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')));
      });
    const run = runQueue([file('a.jpg'), file('b.jpg'), file('c.jpg')], send, {
      concurrency: 2,
      signal: ctrl.signal,
      onProgress: () => {},
    });
    ctrl.abort();
    const p = await run;
    expect([p.added, p.failed, p.bytesSent]).toEqual([0, 0, 0]);
  });
});
