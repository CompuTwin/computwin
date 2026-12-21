import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const env = { ...process.env, MEMDEV_M2_TRUST_TRANSITION: "1" };
for (const name of ["MEMDEV_M2_PERSISTENCE_PHASE", "MEMDEV_M2_PROVIDER_PROBE", "MEMDEV_M2_SCENARIO", "ELECTRON_RUN_AS_NODE", "VSCODE_IPC_HOOK_CLI"]) delete env[name];
const child = spawn(process.execPath, [join(root, "tests/acceptance/workspace/run.mjs")], { cwd: root, env, stdio: ["ignore", "pipe", "pipe"] });
const stdout = [], stderr = []; let output, socket, driverError, lastRevokeButtons;
child.stdout.on("data", bytes => { stdout.push(bytes); output ??= /Transition host evidence: (.+)/.exec(Buffer.concat(stdout).toString())?.[1]; });
child.stderr.on("data", bytes => stderr.push(bytes));
let terminal = false;
const result = new Promise((resolve, reject) => { child.once("error", reject); child.once("close", code => { terminal = true; resolve(code); }); });
const delay = ms => new Promise(done => setTimeout(done, ms));
async function wait(action) {
  for (let i = 0; i < 300; i++) {
    assert.equal(terminal, false, "Host runner ended before UI grant");
    try { const value = await action(); if (value) return value; } catch (error) { if (error.code !== "ENOENT" && error.cause?.code !== "ECONNREFUSED") throw error; }
    await delay(100);
  }
  throw new Error("Normal trust UI did not become available");
}
try {
  await wait(() => output);
  const launch = JSON.parse(await readFile(join(output, "transition-launch.json")));
  assert.ok(launch.args.includes("--remote-debugging-address=127.0.0.1")); assert.ok(!launch.args.includes("--no-sandbox"));
  await wait(async () => JSON.parse(await readFile(join(output, "report.json.ready.json"))));
  const port = Number((await wait(async () => await readFile(join(launch.userData, "DevToolsActivePort"), "utf8"))).split("\n")[0]);
  assert.ok(Number.isInteger(port) && port > 0 && port < 65536);
  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const target = targets.find(target => target.type === "page" && target.url.includes("workbench")); assert.ok(target);
  assert.ok(new URL(target.webSocketDebuggerUrl).hostname === "127.0.0.1" || new URL(target.webSocketDebuggerUrl).hostname === "localhost");
  socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.addEventListener("open", resolve, { once: true }); socket.addEventListener("error", reject, { once: true }); });
  const pending = new Map(); let nextId = 0;
  socket.addEventListener("message", event => { const response = JSON.parse(event.data); const call = pending.get(response.id); if (call) { pending.delete(response.id); clearTimeout(call.timer); response.error ? call.reject(new Error(JSON.stringify(response.error))) : call.resolve(response.result); } });
  const send = (method, params) => new Promise((resolve, reject) => {
    const id = ++nextId, timer = setTimeout(() => { pending.delete(id); reject(new Error("UI observation timed out")); }, 3000);
    pending.set(id, { resolve, reject, timer }); socket.send(JSON.stringify({ id, method, params }));
  });
  const evaluate = expression => send("Runtime.evaluate", { expression, returnByValue: true });
  const buttons = await wait(async () => {
    const result = await evaluate(`Array.from(document.querySelectorAll('.monaco-button')).map(button => ({text: button.textContent.trim(), visible: !!button.offsetParent})).filter(button => button.visible)`);
    const buttons = result.result.value; return buttons?.some(button => /^Trust(?: Workspace)?$/.test(button.text)) ? buttons : undefined;
  });
  const clicked = await evaluate(`(() => { const buttons = Array.from(document.querySelectorAll('.monaco-button')).filter(button => button.offsetParent && /^Trust(?: Workspace)?$/.test(button.textContent.trim())); if (buttons.length !== 1) return false; buttons[0].click(); return true; })()`);
  assert.equal(clicked.result.value, true);
  await writeFile(join(output, "trust-ui-grant.json"), JSON.stringify({ status: "clicked_normal_trust_button", port, target: { id: target.id, type: target.type, url: target.url }, visibleButtons: buttons, no_direct_trust_state_edit: true }, null, 2) + "\n");
  if (process.env.MEMDEV_M2_TRUST_REVOKE === "1") {
    await wait(async () => JSON.parse(await readFile(join(output, "report.json.revoke-ready.json"))));
    const expectedFolder = JSON.parse(await readFile(join(output, "report.json.before.json"))).folders[0];
    const row = await evaluate(`(() => { const rows = Array.from(document.querySelectorAll('.trusted-uris-table .monaco-list-row')).filter(row => row.querySelector('.path-label')?.textContent === ${JSON.stringify(expectedFolder)}); if (rows.length !== 1) return null; rows[0].scrollIntoView({block: "center", inline: "nearest"}); const bounds = rows[0].getBoundingClientRect(); return {x: bounds.x + bounds.width - 35, y: bounds.y + bounds.height / 2}; })()`);
    assert.ok(row.result.value, "Exact temporary trusted-folder row must exist");
    await send("Input.dispatchMouseEvent", { type: "mouseMoved", ...row.result.value });
    const table = await evaluate(`(() => { const table = document.querySelector('.trusted-uris-table'); return {html: table?.outerHTML, labels: Array.from(document.querySelectorAll('[aria-label],[title]')).map(element => ({aria: element.getAttribute('aria-label'), title: element.getAttribute('title'), class: element.className}))}; })()`);
    await writeFile(join(output, 'trust-ui-table.json'), JSON.stringify(table.result.value, null, 2) + '\n');
    const buttons = await wait(async () => {
      // Recompute after layout/scrolling so the hover remains on this exact
      // temporary folder rather than a previously visible row.
      const position = await evaluate(`(() => { const row = Array.from(document.querySelectorAll('.trusted-uris-table .monaco-list-row')).find(row => row.querySelector('.path-label')?.textContent === ${JSON.stringify(expectedFolder)}); if (!row) return null; row.scrollIntoView({block: "center", inline: "nearest"}); const b = row.getBoundingClientRect(); return {x: b.x + b.width / 2, y: b.y + b.height / 2}; })()`);
      if (position.result.value) await send("Input.dispatchMouseEvent", { type: "mouseMoved", ...position.result.value });
      const result = await evaluate(`Array.from(document.querySelectorAll('.trusted-uris-table .codicon-workspace-trust-editor-remove-folder')).filter(button => button.offsetParent).map(button => ({text: button.textContent.trim(), aria: button.getAttribute('aria-label'), title: button.getAttribute('title'), row: button.closest('.monaco-list-row')?.textContent, rowLabels: Array.from(button.closest('.monaco-list-row')?.querySelectorAll('[title],[aria-label]') ?? []).map(element => element.getAttribute('title') ?? element.getAttribute('aria-label'))}))`);
      lastRevokeButtons = result.result.value;
      return lastRevokeButtons?.length ? lastRevokeButtons : undefined;
    });
    const revoked = await evaluate(`(() => { const expected = ${JSON.stringify(expectedFolder)}; const buttons = Array.from(document.querySelectorAll('.trusted-uris-table .codicon-workspace-trust-editor-remove-folder')).filter(button => button.offsetParent); const matching = buttons.filter(button => { const row = button.closest('.monaco-list-row'); return row && [row.textContent, ...Array.from(row.querySelectorAll('[title],[aria-label]')).map(element => element.getAttribute('title') ?? element.getAttribute('aria-label'))].some(value => value?.includes(expected)); }); if (matching.length !== 1) return false; matching[0].click(); return true; })()`);
    assert.equal(revoked.result.value, true);
    await writeFile(join(output, "trust-ui-revoke.json"), JSON.stringify({ status: "removed_private_folder_trust_through_normal_ui", expectedFolder, visibleButtons: buttons, no_direct_trust_state_edit: true }, null, 2) + "\n");
  }
} catch (error) { driverError = error; }
finally { socket?.close(); }
const code = await result;
process.stdout.write(Buffer.concat(stdout)); process.stderr.write(Buffer.concat(stderr));
if (output) await writeFile(join(output, "trust-ui-driver.json"), JSON.stringify({ code, lastRevokeButtons, error: driverError ? String(driverError.stack) : null }, null, 2) + "\n");
if (driverError) throw driverError;
assert.equal(code, 0);
console.log("PASS: normal Trust UI grants isolated workspace and production coding context activates", output);
