import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {existsSync} from 'node:fs';
import {copyFile, mkdir, mkdtemp, readdir, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import {openWiki, startWikiServer} from '../../../scripts/wiki_browser.mjs';

async function temporaryDirectory(t) {
  const directory = await mkdtemp(join(tmpdir(), 'racktwin-wiki-test-'));
  t.after(() => rm(directory, {recursive: true, force: true}));
  return directory;
}

test('preview serves JavaScript modules with a browser-compatible media type', async t => {
  const root = await temporaryDirectory(t);
  await writeFile(join(root, 'module.mjs'), 'export const value = 1;');
  const {server, base} = await startWikiServer(root);
  t.after(async () => {
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  });
  const response = await fetch(base + '/module.mjs');
  assert.equal(response.status, 200);
  assert.equal(response.headers.get('content-type'), 'text/javascript');
});

test('video preview serves byte ranges and HEAD metadata for chapter seeking', async t => {
  const root = await temporaryDirectory(t);
  await writeFile(join(root, 'video.mp4'), '0123456789');
  const {server, base} = await startWikiServer(root);
  t.after(async () => {
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  });
  for (const [range, expected, contentRange] of [
    ['bytes=2-5', '2345', 'bytes 2-5/10'],
    ['bytes=7-', '789', 'bytes 7-9/10'],
    ['bytes=-2', '89', 'bytes 8-9/10'],
  ]) {
    const response = await fetch(base + '/video.mp4', {headers: {Range: range}});
    assert.equal(response.status, 206);
    assert.equal(response.headers.get('content-range'), contentRange);
    assert.equal(await response.text(), expected);
  }
  const head = await fetch(base + '/video.mp4', {method: 'HEAD'});
  assert.equal(head.headers.get('content-length'), '10');
  assert.equal(await head.text(), '');
  const unavailable = await fetch(base + '/video.mp4', {headers: {Range: 'bytes=10-'}});
  assert.equal(unavailable.status, 416);
  assert.equal(unavailable.headers.get('content-range'), 'bytes */10');
});

const chrome = process.env.CHROME_BIN ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const browserUnavailable = !existsSync(chrome) && !process.env.CHROME_BIN
  ? 'Set CHROME_BIN to run the real browser regression' : false;
test('Verilog reader journeys render on desktop and mobile without page overflow', {
  skip: browserUnavailable,
  timeout: 30000,
}, async t => {
  const output = await temporaryDirectory(t);
  const root = fileURLToPath(new URL('../../../docs/wiki/', import.meta.url));
  const browser = await openWiki({root, output, chrome});
  try {
    for (const width of [1440, 390]) {
      await browser.client.send('Emulation.setDeviceMetricsOverride', {
        width, height: 1000, deviceScaleFactor: 1, mobile: width < 600,
      });
      for (const page of ['index.html', 'design-language.html', 'rack-to-chip.html',
        'getting-started.html', 'learning-path.html', 'how-it-works.html', 'status.html', 'contributing.html', 'vscode-project.html', 'datacenter.html', 'model-validation.html', 'case-rack-aggregation.html']) {
        await browser.client.send('Page.navigate', {url: `${browser.base}/${page}`});
        await browser.client.evaluate(`new Promise(resolve => {
          if (document.readyState === 'complete') resolve();
          else window.addEventListener('load', resolve, {once: true});
        })`);
        const result = await browser.client.evaluate(`({
          heading: document.querySelector('main h1')?.textContent,
          designLink: !!document.querySelector('a[href="design-language.html"]'),
          overflow: document.documentElement.scrollWidth > window.innerWidth + 1,
        })`);
        assert.ok(result.heading, `${page} at ${width}: missing heading`);
        assert.ok(result.designLink, `${page} at ${width}: missing design navigation`);
        assert.equal(result.overflow, false, `${page} at ${width}: horizontal overflow`);
      }
    }
  } finally {
    await browser.close();
  }
});
async function loaded(browser, url) {
  await browser.client.send('Page.navigate', {url});
  await browser.client.evaluate(`new Promise(resolve => {
    if (document.readyState === 'complete') resolve();
    else window.addEventListener('load', resolve, {once: true});
  })`);
}

test('walkthrough admits the v1 demonstration and rejects any other or missing format', {
  skip: browserUnavailable,
  timeout: 15000,
}, async t => {
  const root = await temporaryDirectory(t);
  const source = fileURLToPath(new URL('../../../docs/wiki/', import.meta.url));
  await mkdir(join(root, 'assets'));
  for (const name of ['walkthrough-player.html', 'walkthrough.css', 'walkthrough.js']) {
    await copyFile(join(source, name), join(root, name));
  }
  const recorded = JSON.parse(await readFile(join(source, 'assets/demonstration.json'), 'utf8'));
  const browser = await openWiki({root, output: root, chrome});
  try {
    await browser.client.send('Page.addScriptToEvaluateOnNewDocument', {source: `
      window.addEventListener('error', event => { window.__demoError = event.message; });
      window.addEventListener('unhandledrejection', event => { window.__demoError = String(event.reason); });
    `});
    for (const format of ['computwin-wiki-demonstration-v1', 'computwin-wiki-demonstration-v2', undefined]) {
      const value = {...recorded, format};
      await writeFile(join(root, 'assets/demonstration.json'), JSON.stringify(value));
      await loaded(browser, `${browser.base}/walkthrough-player.html?format=${String(format)}`);
      const state = await browser.client.evaluate(`new Promise((resolve, reject) => {
        const deadline = Date.now() + 3000;
        const check = () => {
          if (window.__demoReady || window.__demoError) return resolve({ready: window.__demoReady === true, error: window.__demoError});
          if (Date.now() >= deadline) return reject(new Error('Walkthrough did not finish loading'));
          setTimeout(check, 20);
        };
        check();
      })`);
      if (format === 'computwin-wiki-demonstration-v1') {
        assert.equal(state.ready, true);
        assert.equal(state.error, undefined);
      } else {
        assert.equal(state.ready, false, `${String(format)} must not publish a usable walkthrough`);
        assert.match(state.error, new RegExp(`unsupported wiki demonstration format: found ${String(format)}, accepted computwin-wiki-demonstration-v1`));
      }
    }
  } finally {
    await browser.close();
  }
});

// Every same-origin href must be served (HTTP 200) and every fragment must name an
// element id (or legacy a[name]) in the rendered target document. External links
// are outside the served wiki and are not fetched.
async function danglingWikiLinks(browser, pages) {
  const targets = new Map();
  const failures = [];
  for (const page of pages) {
    await loaded(browser, `${browser.base}/${page}`);
    const hrefs = await browser.client.evaluate(`[...document.querySelectorAll('a[href]')].map(a => a.href)`);
    for (const href of new Set(hrefs)) {
      const target = new URL(href);
      if (target.origin !== new URL(browser.base).origin) continue;
      const document = target.origin + target.pathname;
      const {status} = await fetch(document, {method: 'HEAD'});
      if (status !== 200) {
        failures.push(`${page}: ${href} is HTTP ${status}`);
        continue;
      }
      if (!target.hash) continue;
      if (!targets.has(document)) {
        await loaded(browser, document);
        targets.set(document, new Set(await browser.client.evaluate(
          `[...document.querySelectorAll('[id], a[name]')].map(e => e.id || e.getAttribute('name'))`)));
      }
      const id = decodeURIComponent(target.hash.slice(1));
      if (!targets.get(document).has(id)) failures.push(`${page}: ${href} has no element #${id}`);
    }
  }
  return failures;
}

test('every wiki href resolves to a served page, asset or existing fragment id', {
  skip: browserUnavailable,
  timeout: 120000,
}, async t => {
  const output = await temporaryDirectory(t);
  const root = fileURLToPath(new URL('../../../docs/wiki/', import.meta.url));
  const pages = (await readdir(root)).filter(name => name.endsWith('.html')).sort();
  assert.ok(pages.length > 0);
  const browser = await openWiki({root, output, chrome});
  try {
    assert.deepEqual(await danglingWikiLinks(browser, pages), []);
  } finally {
    await browser.close();
  }
  // Negative control: a dangling fragment, a missing page and a same-page fragment
  // without a target are each reported; a valid fragment is not.
  const site = await temporaryDirectory(t);
  await writeFile(join(site, 'index.html'), '<h1 id="top">Index</h1><a href="other.html#present">ok</a>'
    + '<a href="other.html#absent">dangling</a><a href="missing.html">missing</a><a href="#nowhere">self</a>');
  await writeFile(join(site, 'other.html'), '<h2 id="present">Other</h2>');
  const control = await openWiki({root: site, output: site, chrome});
  try {
    const failures = await danglingWikiLinks(control, ['index.html']);
    assert.equal(failures.length, 3, failures.join('\n'));
    assert.match(failures.join('\n'), /#absent/);
    assert.match(failures.join('\n'), /missing\.html is HTTP 404/);
    assert.match(failures.join('\n'), /#nowhere/);
  } finally {
    await control.close();
  }
});

test('repeated browser sessions own separate profiles and fail promptly after close', {
  skip: browserUnavailable,
  timeout: 15000,
}, async t => {
  const output = await temporaryDirectory(t);
  await writeFile(join(output, 'index.html'), '<title>Repeat preview</title>');
  for (let attempt = 0; attempt < 2; attempt++) {
    const browser = await openWiki({root: output, output, chrome});
    try {
      assert.equal(await browser.client.evaluate('6 * 7'), 42);
    } finally {
      await browser.close();
    }
    await assert.rejects(browser.client.evaluate('1 + 1'), /closed|open/i);
  }
});

test('a missing Chrome executable is reported and its preview server is closed', {timeout: 5000}, async t => {
  const output = await temporaryDirectory(t);
  await assert.rejects(openWiki({root: output, output, chrome: join(output, 'missing-chrome')}), /ENOENT/);
});

test('missing ffmpeg records failure and shuts down the renderer browser', {
  skip: browserUnavailable,
  timeout: 30000,
}, async t => {
  const output = await temporaryDirectory(t);
  const renderer = fileURLToPath(new URL('../../../scripts/render_wiki_walkthrough.mjs', import.meta.url));
  const site = fileURLToPath(new URL('../../../docs/wiki', import.meta.url));
  await assert.rejects(promisify(execFile)(process.execPath, [renderer, '--site', site, '--out', output], {
    env: {...process.env, CHROME_BIN: chrome, PATH: join(output, 'no-tools')},
  }), error => error.code === 1 && /ffmpeg.*ENOENT/.test(error.stderr));
  assert.equal(JSON.parse(await readFile(join(output, 'checkpoint.json'), 'utf8')).status, 'failed');
  assert.match(await readFile(join(output, 'ffmpeg.stderr.log'), 'utf8'), /ENOENT/);
  const profile = (await readdir(output)).find(name => name.startsWith('browser-profile-'));
  const port = Number((await readFile(join(output, profile, 'DevToolsActivePort'), 'utf8')).split('\n')[0]);
  await assert.rejects(fetch(`http://127.0.0.1:${port}/json/version`));
});
