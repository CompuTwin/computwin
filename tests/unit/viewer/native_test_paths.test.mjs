import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import test from 'node:test';
import { nativeTestPaths } from '../../../scripts/native_test_paths.mjs';

const root = resolve('/tmp/native surface project');
for (const [name, env, output] of [
  ['default', {}, resolve(root, 'target/debug')],
  ['absolute Cargo output', {CARGO_TARGET_DIR:'/tmp/shared cargo'}, '/tmp/shared cargo/debug'],
  ['relative Cargo output', {CARGO_TARGET_DIR:'../cargo-cache'}, resolve(root, '../cargo-cache/debug')],
]) {
  test(name, () => assert.deepEqual(nativeTestPaths(root, env), {
    binary:resolve(output, 'computwin'),
  }));
}
test('each explicit product override takes precedence over Cargo output', () => {
  assert.deepEqual(nativeTestPaths(root, {
    CARGO_TARGET_DIR:'/tmp/unused', COMPUTWIN_BINARY:'/tmp/cli',
  }), {binary:'/tmp/cli'});
});
