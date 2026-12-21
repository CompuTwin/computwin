import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {createHash} from 'node:crypto';
import {cp, mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {isAbsolute, join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import test from 'node:test';
import {activate, deactivate} from '../../../packages/extension/build/extension.js';
import {host, Uri} from '../../unit/freshness/editor-host.mjs';

const exec = promisify(execFile);
const root = fileURLToPath(new URL('../../../', import.meta.url));
const sha = value => createHash('sha256').update(value).digest('hex');
const json = async path => JSON.parse(await readFile(path, 'utf8'));

test('wiki NUMA journey builds models, then captures and resolves without HDL inputs', {timeout: 240000}, async () => {
  const config = {};
  for (const name of ['COMPUTWIN_BINARY']) {
    assert.ok(process.env[name] && isAbsolute(process.env[name]), `${name} must be an explicit absolute path`);
    config[name] = await realpath(process.env[name]);
  }
  const page = await readFile(join(root, 'docs/wiki/vscode-project.html'), 'utf8');
  const blocks = Object.fromEntries([...page.matchAll(/<pre id="([^"]+)"><code>([\s\S]*?)<\/code><\/pre>/g)]
    .map(([, id, body]) => [id, body.replaceAll('&amp;', '&').replaceAll('&lt;', '<').replaceAll('&gt;', '>')]));
  const temporary = await realpath(await mkdtemp(join(tmpdir(), 'racktwin wiki model ')));
  const project = join(temporary, 'project'), toolkit = join(temporary, 'toolkit');
  const report = {status: 'running', scope: 'source-checkout-production-binaries-and-editor-api-host',
    installed_toolkit: false, actual_vscode_ui: false, wiki_sha256: sha(page), config, commands: [], models: {}};
  let targets, h, failure;
  const env = {...process.env, HPC_PROJECT: project, COMPUTWIN_TOOLKIT: toolkit, COMPUTWIN_CLI: join(toolkit, "producer/bin/computwin"),
    PYTHONPATH: join(root, 'python/computwin_topology/src')};
  async function command(label, file, args, overrides = {}) {
    try {
      const result = await exec(file, args, {cwd: project, env: {...env, ...overrides}, timeout: 90000, maxBuffer: 8 * 1024 * 1024});
      report.commands.push({label, file, args, exit_code: 0, stdout: result.stdout, stderr: result.stderr});
      return result.stdout;
    } catch (error) {
      report.commands.push({label, file, args, exit_code: error.code, stdout: error.stdout, stderr: error.stderr});
      throw error;
    }
  }
  try {
    for (const path of ['machines', 'build', 'examples', '.vscode']) await mkdir(join(project, path), {recursive: true, mode: 0o700});
    await mkdir(join(toolkit, 'producer/bin'), {recursive: true});
    await symlink(config.COMPUTWIN_BINARY, join(toolkit, 'producer/bin/computwin'));
    await symlink(join(root, 'scripts/capture_machine.mjs'), join(toolkit, 'capture_machine.mjs'));
    for (const name of ['numa', 'numa-interleaved']) {
      await cp(join(root, 'examples/designs', name), join(project, 'machines', name), {recursive: true});
    }
    await cp(join(root, 'examples/workloads'), join(project, 'examples/workloads'), {recursive: true});
    await cp(join(root, 'examples/__init__.py'), join(project, 'examples/__init__.py'));
    await writeFile(join(project, 'main.py'), blocks.program);
    await writeFile(join(project, 'memdev.json'), blocks.manifest);
    await command('wiki-build', 'bash', ['-eu', '-c', blocks.build]);
    const manifest = JSON.parse(blocks.manifest);
    for (const [profile, {machine}] of Object.entries(manifest.profiles)) {
      assert.ok(machine.endsWith('/model.sqlite'), 'client profiles must consume engine output');
      const bytes = await readFile(join(project, machine));
      report.models[profile] = {path: machine, sha256: sha(bytes)};
    }
    // The built artifact must stand alone. Its source references remain useful
    // evidence, but no downstream resolver may reopen the original HDL inputs.
    for (const name of ['numa', 'numa-interleaved']) await rm(join(project, 'machines', name), {recursive: true});
    const noHdl = {COMPUTWIN_YOSYS: join(temporary, 'unavailable-yosys')};
    await command('wiki-capture-initial-source-free', 'bash', ['-eu', '-c', blocks['capture-initial']], noHdl);
    for (const [name, baseline] of [['numa', 37440], ['numa-interleaved', 5184]]) {
      const facts = await json(join(project, 'machines', name + '.json'));
      const expected = await json(join(root, 'examples/portable-stencil/machines', name + '.json'));
      // Explicit migration identity map: the display-only rack hierarchy was
      // removed; reusable HDL composition adds the hardware instance prefix.
      // Domain/socket membership comes independently from the original fixture.
      const domains = expected.domains.map(domain => ({...domain, owner: 'host',
        cpus: domain.cpus.map(id => 'hardware/' + id), memory: domain.memory.map(id => 'hardware/' + id)}));
      assert.deepEqual(facts.domains, domains, `${name}: independent original NUMA membership`);
      assert.equal(facts.runtime_observed, false);
      assert.ok(facts.source_uri.endsWith(`/build/${name}.graph/model.sqlite`));
      const result = JSON.parse(await command('wiki-program-' + name, process.env.PYTHON ?? 'python3',
        ['main.py', 'machines/' + name + '.json'], noHdl));
      assert.equal(result.status, 'passed');
      assert.equal(result.all_outputs_equal, true);
      assert.equal(result.baseline_cross_socket_bytes, baseline);
      assert.equal(result.optimized_cross_socket_bytes, 5184);
    }

    await command('wiki-editor-settings', 'bash', ['-eu', '-c', blocks.settings]);
    const settings = await json(join(project, '.vscode/settings.json'));
    // The editor host delivers VS Code actions to the actual CLI-backed extension.
    const folder = {uri: Uri.file(project), name: 'wiki-project', index: 0};
    h = host([folder]);
    targets = activate(h.vscode, h.context);
    h.settings(folder, {executable: settings['memdev.computwin.executable'], args: [], environment: noHdl});
    const request = {workspaceUri: folder.uri.toString()};
    for (const profile of ['numa', 'interleaved']) {
      await h.commands.get('memdev.selectTarget')({...request, profile});
      const resolved = await h.commands.get('memdev.resolveMachine')(request);
      assert.equal(resolved.machine.source.sha256, 'sha256:' + report.models[profile].sha256);
      assert.equal(resolved.machine.authority.evidence_level, 'diagnostic_only');
    }
    // Removing the integrity sidecar must never leave an apparently current
    // model in the editor, even though the database itself is still readable.
    const seal = join(project, 'build/numa-interleaved.graph/trust/model.sqlite.json');
    const sealBytes = await readFile(seal);
    assert.ok(h.watchers.some(w => !w.disposed && w.pattern.baseUri.fsPath === join(project, 'build/numa-interleaved.graph/trust')),
      'the actual editor installs a watcher for the captured integrity sidecar');
    await rm(seal);
    h.file('remove', seal);
    await targets.settled();
    await assert.rejects(h.commands.get('memdev.resolveMachine')(request), error => {
      report.missing_seal_error = {code: error.code, message: error.message};
      assert.match(error.message, /SOURCE_NOT_FOUND/);
      return true;
    });
    await writeFile(seal, sealBytes);
    h.file('create', seal);
    await targets.settled();
    const recovered = await h.commands.get('memdev.resolveMachine')(request);
    assert.equal(recovered.machine.source.sha256, 'sha256:' + report.models.interleaved.sha256);
    // Execute the documented edit/build/capture/program chain too. Selecting
    // the other declared membership is a real semantic edit, not a whitespace
    // change manufactured just to obtain a different artifact hash.
    await cp(join(root, 'examples/designs/numa'), join(project, 'machines/numa'), {recursive: true});
    const design = join(project, 'machines/numa/design.v');
    await writeFile(design, (await readFile(design, 'utf8')).replace('configured.numa.contiguous.v1', 'configured.numa.interleaved.v1'));
    await mkdir(join(project, '.venv/bin'), {recursive: true});
    const python = (await exec(process.env.PYTHON ?? 'python3', ['-c', 'import sys; print(sys.executable)'])).stdout.trim();
    await symlink(python, join(project, '.venv/bin/python'));
    await command('wiki-edit-rebuild-capture-program', 'bash', ['-eu', '-c', blocks.capture]);
    const rebuiltFacts = await json(join(project, 'machines/numa.json'));
    assert.deepEqual(rebuiltFacts.domains, (await json(join(project, 'machines/numa-interleaved.json'))).domains);
    const rebuiltSha = sha(await readFile(join(project, manifest.profiles.numa.machine)));
    assert.notEqual(rebuiltSha, report.models.numa.sha256);
    await h.commands.get('memdev.selectTarget')({...request, profile: 'numa'});
    const rebuilt = await h.commands.get('memdev.resolveMachine')(request);
    assert.equal(rebuilt.machine.source.sha256, 'sha256:' + rebuiltSha);
    report.rebuilt_numa_sha256 = rebuiltSha;
    // The installation guide has its own allowed-root and relative-path choices.
    // Execute that exact build/capture/workload block as well; wheel installation
    // and packaged relocation remain separate from this source-code qualification.
    const installGuide = await readFile(join(root, 'docs/install.md'), 'utf8');
    const installCapture = [...installGuide.matchAll(/```sh\n([\s\S]*?)```/g)]
      .map(match => match[1]).filter(block => block.includes('node capture_machine.mjs'));
    assert.equal(installCapture.length, 1);
    await mkdir(join(project, 'examples/designs'), {recursive: true});
    await cp(join(root, 'examples/designs/numa'), join(project, 'examples/designs/numa'), {recursive: true});
    await symlink(join(root, 'scripts/capture_machine.mjs'), join(project, 'capture_machine.mjs'));
    await mkdir(join(project, 'producer/bin'), {recursive: true});
    await symlink(config.COMPUTWIN_BINARY, join(project, 'producer/bin/computwin'));
    await command('install-guide-build-capture-workload', 'bash', ['-eu', '-c', installCapture[0]]);
    assert.deepEqual((await json(join(project, 'build/numa-facts.json'))).domains,
      (await json(join(root, 'examples/portable-stencil/machines/numa.json'))).domains.map(domain => ({...domain,
        owner: 'host', cpus: domain.cpus.map(id => 'hardware/' + id), memory: domain.memory.map(id => 'hardware/' + id)})));
    report.install_guide_sha256 = sha(installGuide);
    report.source_free_capture = true;
    report.editor_profiles_resolved = ['numa', 'interleaved'];
    report.missing_seal_rejected_and_recovered = true;
    report.status = 'passed';
  } catch (error) {
    failure = error;
    report.status = 'failed';
    report.error = error.stack;
  } finally {
    await deactivate();
    if (h) for (const subscription of h.context.subscriptions.toReversed()) subscription.dispose();
    await targets?.settled();
    for (const name of ['COMPUTWIN_BINARY']) {
      report[name + '_sha256'] = sha(await readFile(config[name]));
    }
    if (process.env.COMPUTWIN_WIKI_EVIDENCE) {
      assert.ok(isAbsolute(process.env.COMPUTWIN_WIKI_EVIDENCE));
      await writeFile(process.env.COMPUTWIN_WIKI_EVIDENCE, JSON.stringify(report, null, 2) + '\n');
    }
    await rm(temporary, {recursive: true, force: true});
  }
  if (failure) throw failure;
});
