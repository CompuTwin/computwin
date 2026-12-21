import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { capturePythonSource, parsePython } from '../../../packages/python-adapter/build/index.js';
const capture = (text, version = 1) => capturePythonSource({ uri: 'file:///test.py', text, buffer_origin: 'editor', document_version: version });

test('actual WASM node indices and columns use exact UTF16 with Unicode and CRLF', async () => {
  const fixture = await readFile(new URL('./fixtures/coordinates.py', import.meta.url), 'utf8');
  const source = capture(fixture), result = await parsePython(source);
  assert.equal(result.state, 'supported');
  try {
    const [comment, assignment] = result.session.root.namedChildren;
    assert.deepEqual(result.session.span(comment), { unit: 'utf16_code_units', start: 0, end: 8 });
    assert.equal(comment.endPosition.column, 8);
    assert.equal(assignment.startIndex, 9);
    assert.equal(fixture.slice(assignment.startIndex, assignment.endIndex), "x = 'é'");
    assert.deepEqual(source.pointAt(assignment.startIndex, 'utf16_code_units'), assignment.startPosition);
  } finally { result.session.dispose(); }
});

test('BOM, astral literal and empty EOF preserve exact source positions', async () => {
  const source = capture('\ufeffx = "😀"\r\n'), result = await parsePython(source);
  assert.equal(result.state, 'supported');
  try {
    const assignment = result.session.root.namedChildren.find(node => node.type === 'expression_statement');
    assert.equal(source.text.slice(assignment.startIndex, assignment.endIndex), 'x = "😀"');
    assert.equal(result.session.root.endIndex, source.text.length);
  } finally { result.session.dispose(); }
});

test('source edits, syntax failures, same-text versions and disposal never reuse old nodes', async () => {
  const first = await parsePython(capture('def f(x):\n    return x\n', 1));
  const node = first.session.root.firstNamedChild;
  const second = await parsePython(capture('def f(x):\n    return x\n', 2));
  assert.equal(first.session.source.source.sha256, second.session.source.source.sha256);
  assert.notEqual(first.session.source.source.document_version, second.session.source.source.document_version);
  assert.throws(() => second.session.span(node), /not owned/);
  first.session.dispose(); first.session.dispose(); assert.throws(() => first.session.root, /disposed/);
  second.session.dispose();
  const broken = await parsePython(capture('def f(:\n', 3));
  assert.equal(broken.state, 'parse_error'); broken.session.dispose();
  const fixed = await parsePython(capture('def fixed():\n    pass\n', 4));
  assert.equal(fixed.state, 'supported'); assert.match(fixed.session.root.toString(), /function_definition/); fixed.session.dispose();
});

test('cancelled parse has no published session', async () => {
  const controller = new AbortController(); controller.abort(new Error('cancelled'));
  await assert.rejects(parsePython(capture('x = 1'), { signal: controller.signal }), /cancelled/);
});
