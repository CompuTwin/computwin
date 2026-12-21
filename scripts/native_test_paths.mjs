// Native products used by real surface acceptance tests. Cargo runs from root.
import { resolve } from 'node:path';

export function nativeTestPaths(root, env = process.env) {
  const output = resolve(root, env.CARGO_TARGET_DIR || 'target', 'debug');
  return {
    binary: resolve(root, env.COMPUTWIN_BINARY || resolve(output, 'computwin')),
  };
}
