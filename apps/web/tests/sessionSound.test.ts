import assert from 'node:assert/strict';
import test from 'node:test';
import { isAgentExitForReview, sessionChime, trackAttention } from '../src/lib/sessionSound.ts';

const working = { activity: 'working', bells: 0 } as const;
const waiting = { activity: 'waiting', bells: 0 } as const;

test('enabling sounds unlocks audio in the same interaction', (t) => {
  const handlers = new Map<string, EventListener>();
  const calls = { resume: 0, close: 0 };
  Object.defineProperty(globalThis, 'window', {
    configurable: true,
    value: {
      addEventListener: (event: string, handler: EventListener) => handlers.set(event, handler),
      removeEventListener: (event: string) => handlers.delete(event),
    },
  });
  Object.defineProperty(globalThis, 'AudioContext', {
    configurable: true,
    value: class {
      state = 'suspended';
      async resume() { calls.resume++; this.state = 'running'; }
      async close() { calls.close++; }
    },
  });
  t.after(() => {
    Reflect.deleteProperty(globalThis, 'window');
    Reflect.deleteProperty(globalThis, 'AudioContext');
  });
  let enabled = false;
  const chime = sessionChime(() => enabled);
  const interaction = { isTrusted: true } as Event;
  handlers.get('click')?.(interaction);
  assert.equal(calls.resume, 0);
  enabled = true;
  handlers.get('change')?.(interaction);
  assert.equal(calls.resume, 1);
  chime.stop();
  assert.equal(calls.close, 1);
  assert.equal(handlers.size, 0);
});

test('the first activity snapshot stays silent', () => {
  assert.deepEqual(trackAttention().update({ background: { ...waiting, bells: 3 } }), {
    notify: false,
    ended: [],
  });
});

test('a new Review anywhere triggers a chime once per snapshot', () => {
  const tracker = trackAttention();
  const current = { focused: waiting, old: waiting, otherRoom: waiting };
  tracker.update({ focused: working, old: waiting });
  assert.equal(tracker.update(current).notify, true);
  assert.equal(tracker.update(current).notify, false);
  tracker.update({ focused: { activity: 'idle', bells: 0 } });
  assert.equal(tracker.update({ focused: waiting }).notify, true);
});

test('terminal bells work during output and coalesce with Review for the same event', () => {
  const tracker = trackAttention();
  tracker.update({ otherRoom: working });
  assert.equal(tracker.update({ otherRoom: { ...working, bells: 1 } }).notify, true);
  assert.equal(tracker.update({ otherRoom: { ...working, bells: 1 } }).notify, false);
  assert.equal(tracker.update({ otherRoom: { ...waiting, bells: 1 } }).notify, false);
  tracker.update({ otherRoom: { ...working, bells: 1 } });
  assert.equal(tracker.update({ otherRoom: { ...waiting, bells: 1 } }).notify, true);
  assert.equal(tracker.update({ otherRoom: { ...waiting, bells: 2 } }).notify, false);
  assert.equal(tracker.update({ otherRoom: { ...waiting, bells: 3 } }).notify, true);
});

test('polling recovery establishes a silent baseline', () => {
  const tracker = trackAttention();
  tracker.update({ focused: working });
  tracker.reset();
  assert.equal(tracker.update({ focused: { ...waiting, bells: 1 } }).notify, false);
});

test('a disappearing run requires a confirmed agent exit', () => {
  const tracker = trackAttention();
  tracker.update({ exited: working });
  assert.deepEqual(tracker.update({}), {
    notify: false,
    ended: ['exited'],
  });
  assert.equal(isAgentExitForReview({ console: false, state: 'succeeded' }), true);
  assert.equal(isAgentExitForReview({ console: false, state: 'failed' }), true);
  assert.equal(isAgentExitForReview({ console: false, state: 'stopped' }), false);
  assert.equal(isAgentExitForReview({ console: false, state: 'interrupted' }), false);
  assert.equal(isAgentExitForReview({ console: true, state: 'succeeded' }), false);
});
