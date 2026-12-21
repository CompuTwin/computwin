import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {activate, deactivate} from '../../../packages/extension/build/extension.js';
import {host} from '../freshness/editor-host.mjs';

test('the extension exposes Open Machine Viewer without launching during activation', async () => {
  const manifest = JSON.parse(readFileSync(new URL('../../../packages/extension/package.json', import.meta.url)));
  assert.ok(manifest.contributes.commands.some(command => command.command === 'memdev.openMachineViewer'));
  const h = host();
  activate(h.vscode, h.context);
  try { assert.equal(typeof h.commands.get('memdev.openMachineViewer'), 'function'); }
  finally { await deactivate(); h.context.subscriptions.toReversed().forEach(item => item.dispose()); }
});
