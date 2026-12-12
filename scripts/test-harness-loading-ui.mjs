// Real Harness start/stop UI, mocked service IPC and isolated Edge profile.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { mkdir, writeFile, access } from 'node:fs/promises';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { randomUUID } from 'node:crypto';

const root = resolve(import.meta.dirname, '..');
const scratch = resolve(root, '.build-tmp', `harness-loading-${randomUUID()}`);
const edgePath = process.env.EDGE_PATH || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
await access(edgePath);
await mkdir(scratch, { recursive: true });
const freePort = () => new Promise((resolve, reject) => {
  const server = createServer();
  server.once('error', reject);
  server.listen(0, '127.0.0.1', () => { const port = server.address().port; server.close(() => resolve(port)); });
});
const port = await freePort(), cdpPort = await freePort();
const html = resolve(scratch, 'index.html');
await writeFile(html, '<!doctype html><html data-theme="dark"><head><title>Harness loading fixture</title></head><body><div id="fixture"></div><script type="module" src="/scripts/fixtures/harness-loading-ui.tsx"></script></body></html>');
let logs = '';
const vite = spawn(process.execPath, [resolve(root, 'node_modules/vite/bin/vite.js'), '--host', '127.0.0.1', '--port', String(port), '--strictPort'], { cwd: root, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
vite.stdout.on('data', data => { logs += data; });
vite.stderr.on('data', data => { logs += data; });
let edge, socket, command;
try {
  const url = `http://127.0.0.1:${port}/${html.slice(root.length + 1).replaceAll('\\', '/')}`;
  let ready = false;
  for (const deadline = Date.now() + 20000; Date.now() < deadline;) {
    try { ready = (await fetch(url)).ok; } catch {}
    if (ready) break;
    if (vite.exitCode != null) throw new Error(logs);
    await delay(200);
  }
  assert(ready, `Vite did not start: ${logs}`);
  edge = spawn(edgePath, ['--headless=new', '--window-size=1600,1000', '--disable-gpu', '--no-first-run', `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${resolve(scratch, 'edge')}`, url], { windowsHide: true, stdio: 'ignore' });
  let target;
  for (const deadline = Date.now() + 30000; Date.now() < deadline;) {
    try { target = (await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json()).find(tab => tab.url === url); } catch {}
    if (/^(READY|FAIL)/.test(target?.title || '')) break;
    await delay(200);
  }
  assert(target?.title.startsWith('READY'), target?.title || `Harness fixture failed: ${logs}`);
  socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
  let seq = 0;
  const pending = new Map();
  socket.onmessage = ({ data }) => {
    const response = JSON.parse(data), item = pending.get(response.id);
    if (item) { pending.delete(response.id); clearTimeout(item.timer); response.error ? item.reject(new Error(JSON.stringify(response.error))) : item.resolve(response.result); }
  };
  command = (method, params = {}) => new Promise((resolve, reject) => {
    const id = ++seq;
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`${method} timed out`)); }, 10000);
    pending.set(id, { resolve, reject, timer });
    socket.send(JSON.stringify({ id, method, params }));
  });
  const evaluate = async expression => {
    const response = await command('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (response.exceptionDetails) throw new Error(JSON.stringify(response.exceptionDetails));
    return response.result.value;
  };
  const screenshot = async name => {
    const shot = await command('Page.captureScreenshot', { format: 'png' });
    await writeFile(resolve(scratch, `${name}.png`), Buffer.from(shot.data, 'base64'));
  };
  for (const phase of ['starting', 'stopping']) {
    if (phase === 'stopping') await evaluate('harnessFixture.finishStart().then(() => harnessFixture.stop())');
    for (const [width, height] of [[1600, 1000], [800, 560]]) {
      await command('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
      for (const theme of ['dark', 'light', 'glass', 'ice', 'silver']) {
        await evaluate(`document.documentElement.dataset.theme='${theme}'`);
        await delay(550);
        const state = await evaluate('harnessFixture.metrics()');
        assert(state.imageWidth > 30 && state.imageWidth < 60 && state.imageHeight < 60, `${phase}: logo stays icon-sized: ${JSON.stringify(state)}`);
        assert(state.heroWidth <= 180 && state.heroHeight <= 180 && state.centered && state.fillsSlot && !state.overflow, `${phase}: stage fits its slot: ${JSON.stringify(state)}`);
        assert(state.animationDirections.length >= 3, `${phase}: orbital animations are present`);
        assert.equal(state.arcDirection, phase === 'starting' ? 'normal' : 'reverse', `${phase}: orbit direction matches the lifecycle`);
        if (width === 1600 && theme === 'dark') await screenshot(phase);
      }
    }
    await command('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
    assert.equal((await evaluate('harnessFixture.metrics()')).animationDirections.length, 0, 'reduced motion disables orbital animation');
    await command('Emulation.setEmulatedMedia', { features: [] });
  }
  await evaluate('harnessFixture.finishStop()');
  assert(await evaluate('!!document.querySelector(".dsh-empty-state") && !document.querySelector(".dsh-iframe-container [aria-busy=true]")'), 'completed stop restores idle UI');
  await evaluate('harnessFixture.testLateLogin()');
  console.log('Harness late login: no unauthenticated iframe while waiting, late URL opened in embedded view without clicking refresh');
  console.log('Harness loading: real start/stop flow, bounded logo, orbital animation, five themes, two viewport sizes and reduced motion passed');
  console.log(`Screenshots: ${scratch}`);
} catch (error) {
  if (command) {
    const shot = await command('Page.captureScreenshot', { format: 'png' }).catch(() => null);
    if (shot) await writeFile(resolve(scratch, 'failure.png'), Buffer.from(shot.data, 'base64'));
  }
  console.error(`Harness fixture artifacts: ${scratch}`);
  throw error;
} finally {
  socket?.close();
  edge?.kill();
  vite.kill();
}
