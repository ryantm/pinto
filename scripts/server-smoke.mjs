// End-to-end HTTP, live file watching, and shutdown using only invented data.
// Accept a binary path, never a ledger path; this always creates its own fixture.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {mkdtemp, mkdir, writeFile, rename, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';

async function within(promise, ms = 10000) {
  let timer;
  try {
    return await Promise.race([promise, new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error('Timed out')), ms);
    })]);
  } finally { clearTimeout(timer); }
}

const root = await mkdtemp(join(tmpdir(), 'pinto-server-test-'));
const opening = '2024-01-01 open Assets:Cash\n2024-01-01 open Equity:Start\n';
const transaction = '2024-01-02 * "Invented entry"\n  Assets:Cash 7.25 USD\n  Equity:Start\n';
let child;
const abort = new AbortController();
try {
  await mkdir(join(root, 'parts'));
  await writeFile(join(root, 'main.bean'), opening + 'include "parts/*.bean"\n');
  child = spawn(resolve(process.argv[2] || 'target/debug/pinto'), [
    'serve', join(root, 'main.bean'), '--bind', '127.0.0.1:0', '--poll-ms', '100',
  ], {stdio: ['ignore', 'ignore', 'pipe']});
  const exited = once(child, 'exit');
  const base = await within(new Promise((resolve, reject) => {
    let stderr = '';
    child.on('error', reject);
    child.on('exit', () => reject(new Error('Server exited before listening')));
    child.stderr.on('data', data => {
      stderr += data;
      const match = stderr.match(/Pinto listening on (http:\/\/127\.0\.0\.1:\d+)/);
      if (match) resolve(match[1]);
    });
  }));
  const get = async path => {
    const response = await fetch(base + path, {signal: AbortSignal.timeout(5000)});
    assert.equal(response.status, 200);
    return response.json();
  };
  for (const path of ['/', '/app.js', '/api/summary', '/api/events']) {
    const response = await fetch(base + path, {method: 'HEAD', signal: AbortSignal.timeout(5000)});
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('cache-control'), 'no-store');
    assert.equal(await response.text(), '');
  }
  const asset = await fetch(base + '/app.js', {headers: {'Accept-Encoding':'gzip'}});
  assert.equal(asset.headers.get('content-encoding'), 'gzip');
  assert.match(await asset.text(), /renderReport/);
  const stream = await fetch(base + '/api/events', {signal: abort.signal});
  assert.equal(stream.status, 200);
  assert.equal(stream.headers.get('content-type'), 'text/event-stream');
  assert.equal(stream.headers.get('content-encoding'), null);
  const reader = stream.body.getReader();
  const decoder = new TextDecoder();
  let pending = '';
  async function revision() {
    for (;;) {
      const boundary = pending.indexOf('\n\n');
      if (boundary >= 0) {
        const frame = pending.slice(0, boundary);
        pending = pending.slice(boundary + 2);
        if (!frame.includes('event: revision')) continue;
        return JSON.parse(frame.split('\n').find(line => line.startsWith('data:')).slice(5));
      }
      const {value, done} = await within(reader.read());
      assert.equal(done, false);
      pending += decoder.decode(value, {stream: true}).replaceAll('\r\n', '\n');
    }
  }
  const initial = await revision();
  assert.equal(initial.valid, true);
  assert.equal((await get('/api/summary')).transactions, 0);
  let previous = initial.revision;
  async function updated(valid) {
    const event = await revision();
    assert.notEqual(event.revision, previous);
    assert.equal(event.valid, valid);
    previous = event.revision;
  }
  await writeFile(join(root, 'parts', 'entry.bean'), transaction);
  await updated(true);
  assert.equal((await get('/api/summary')).transactions, 1);
  assert.equal((await get('/api/balances'))['Assets:Cash'].USD, '7.25');
  await writeFile(join(root, 'parts', 'entry.bean'), transaction.replace('7.25', '8.25'));
  await updated(true);
  assert.equal((await get('/api/balances'))['Assets:Cash'].USD, '8.25');
  await rename(join(root, 'parts', 'entry.bean'), join(root, 'parts', 'renamed.bean'));
  await updated(true);
  assert.equal((await get('/api/summary')).transactions, 1);
  await writeFile(join(root, 'parts', 'renamed.bean'), '2024-01-02 *\n  Assets:Missing 1 USD\n');
  await updated(false);
  assert.equal((await fetch(base + '/api/reports')).status, 422);
  await rm(join(root, 'parts', 'renamed.bean'));
  await updated(true);
  assert.equal((await get('/api/summary')).transactions, 0);
  // Keep SSE open: SIGTERM must still finish within the configured five-second drain.
  child.kill('SIGTERM');
  const [code, signal] = await within(exited, 8000);
  assert.equal(code, 0);
  assert.equal(signal, null);
  console.log(JSON.stringify({head: true, sse: true, create: true, edit: true, rename: true, invalid: true, delete: true, sigterm: true}));
} finally {
  abort.abort();
  if (child && child.exitCode === null && child.signalCode === null) {
    const exited = once(child, 'exit');
    child.kill('SIGKILL');
    await within(exited).catch(() => {});
  }
  await rm(root, {recursive: true, force: true});
}
