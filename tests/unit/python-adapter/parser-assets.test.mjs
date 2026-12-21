import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { loadPythonParserAssets, parserAssetIdentity, capturePythonSource, parsePython } from '../../../packages/python-adapter/build/index.js';

test('published matched Python assets load independently of installed VS Code', async () => {
  assert.equal(parserAssetIdentity.version, '0.3.1');
  const { runtime, language } = await loadPythonParserAssets();
  assert.equal(language.abiVersion, 15);
  const parser = new runtime.Parser();
  try {
    parser.setLanguage(language);
    const tree = parser.parse('def function(x):\n    return x\n');
    try { assert.equal(tree.rootNode.hasError, false); assert.equal(tree.rootNode.firstNamedChild.type, 'function_definition'); }
    finally { tree.delete(); }
  } finally { parser.delete(); }
});

test('missing and corrupt grammar remain unavailable, never supported', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'memdev-parser-'));
  try {
    await writeFile(join(dir, 'corrupt.wasm'), 'not wasm');
    const source = capturePythonSource({ uri: 'file:///test.py', text: 'x = 1\n', buffer_origin: 'disk', document_version: null });
    await writeFile(join(dir, 'wrong-version.wasm'), Uint8Array.from([0,97,115,109,2,0,0,0]));
    for (const file of ['missing.wasm', 'corrupt.wasm', 'wrong-version.wasm']) {
      const result = await parsePython(source, { grammarPath: join(dir, file) });
      assert.equal(result.state, 'unavailable'); assert.ok(result.reason); assert.equal(result.session, undefined);
    }
    const recovered = await parsePython(source);
    assert.equal(recovered.state, 'supported'); recovered.session.dispose();
  } finally { await rm(dir, { recursive: true }); }
});
