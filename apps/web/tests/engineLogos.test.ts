import assert from 'node:assert/strict';
import test from 'node:test';
import { engineLogo } from '../src/lib/engineLogos.ts';

test('finds the logo whatever way the engine is written', () => {
  for (const [engine, label] of [
    ['nextjs', 'Next.js'],
    ['next.js 15', 'Next.js'],
    ['node', 'Node.js'],
    ['node.js', 'Node.js'],
    ['vue.js', 'Vue'],
    ['spring boot', 'Spring'],
    ['c++', 'C++'],
    ['.net 9', '.NET'],
    ['cargo', 'Rust'],
  ]) {
    assert.equal(engineLogo(engine)?.label, label, engine);
  }
});

test('an unknown engine has no logo, so its name is shown', () => {
  for (const engine of ['zig', 'constructor', 'js', '']) assert.equal(engineLogo(engine), null, engine);
});
