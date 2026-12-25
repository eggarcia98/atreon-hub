import assert from 'node:assert/strict';
import test from 'node:test';
import { PROFILES, fitsMessage, frameOf, hexColor, hostOf, isDark, webAddress, type Device } from '../src/lib/deviceFrame.ts';

const device: Device = {
  id: 0, profile: 'iphone', standalone: false, w: 393, h: 659, rt: 0, rb: 0,
  under: false, color: null, bg: null, url: 'https://example.com/a', popup: false,
};
const space = { width: 440, height: 700 };

test('the panel draws a browser phone with its bars and never enlarges it', () => {
  const view = frameOf(device, PROFILES, false, space);
  assert.deepEqual([view.framed, view.top, view.bottom, view.height], [true, 59, 134, 852]);
  assert.equal(view.scale, (700 - 36) / 852);
  assert.equal(frameOf(device, PROFILES, false, { width: 2000, height: 2000 }).scale, 1);
});

test('an installed app keeps only what the system reserves', () => {
  const view = frameOf({ ...device, standalone: true, h: 759, rt: 59, rb: 34 }, PROFILES, false, space);
  assert.deepEqual([view.app, view.top, view.bottom, view.height], [true, 59, 34, 852]);
});

test('a phone shows the device without a frame, also before the profiles arrive', () => {
  const view = frameOf({ ...device, profile: 'screen', w: 390, h: 780 }, {}, true, { width: 390, height: 780 });
  assert.deepEqual([view.framed, view.height, view.scale], [false, 780, 1]);
  assert.equal(frameOf(device, {}, false, space).top, 59);
});

test('colours and addresses', () => {
  assert.equal(hexColor([0, 16, 255]), '#0010ff');
  assert.equal(isDark([20, 40, 200]), true);
  assert.equal(isDark(null), false);
  assert.equal(hostOf('http://localhost:3000/x'), 'localhost:3000');
  assert.equal(hostOf('about:blank'), '');
});

test('a second device is opened only at a web address', () => {
  assert.equal(webAddress('http://localhost:3000/x'), 'http://localhost:3000/x');
  assert.equal(webAddress('HTTPS://example.com/'), 'HTTPS://example.com/');
  for (const url of ['about:blank', 'chrome-error://chromewebdata/', 'data:text/html,x', '']) {
    assert.equal(webAddress(url), '');
  }
});

test('a message is measured in the bytes it is sent as', () => {
  const message = (text: string) => ({ id: 0, t: 'text', text });
  const room = 128 * 1024 - JSON.stringify(message('')).length;
  assert.equal(fitsMessage(message('a'.repeat(room))), true);
  assert.equal(fitsMessage(message('a'.repeat(room + 1))), false);
  assert.equal(fitsMessage(message('ñ'.repeat(room / 2 + 1))), false);
  assert.equal(fitsMessage(message('\n'.repeat(room / 2 + 1))), false);
});
