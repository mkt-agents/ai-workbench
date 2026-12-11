import assert from 'node:assert/strict';
import { apply } from '../src-tauri/src/channel_title_prefix.mjs';

async function decorate(label, title) {
  const source = { kind: 'provider', provider: 'fixture' };
  const data = { title, source, messageSeqs: [3, 7] };
  const events = [];
  const listeners = new Map();
  const session = { id: 's', append(type, next) { events.push({ type, data: next }); Object.assign(data, next); } };
  const ctx = {
    sessions: { get: id => id === session.id ? session : undefined, list: () => [session] },
    sessionTitle: { get: () => data },
    on: (name, listener) => listeners.set(name, listener),
  };
  apply(ctx, { label, legacyLabels: label === '微信' ? ['企业微信'] : [] });
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(data.source, source, 'automatic title source remains automatic');
  assert.deepEqual(data.messageSeqs, [3, 7], 'title still references the same messages');
  const updates = events.length;
  listeners.get('session/event')(session, { type: 'session/title' });
  await Promise.resolve();
  assert.equal(events.length, updates, 'replaying does not add prefixes again');
  return data.title;
}
assert.equal(await decorate('微信', '讲下商机'), '微信 · 讲下商机');
assert.equal(await decorate('微信', '企业微信 · 讲下商机'), '微信 · 讲下商机');
assert.equal(await decorate('微信', '企业微信 · 企业微信 · 讲下商机'), '微信 · 讲下商机');
assert.equal(await decorate('微信', '微信 · 企业微信 · 讲下商机'), '微信 · 讲下商机');
assert.equal(await decorate('微信', '微信 · 讲下商机'), '微信 · 讲下商机');
assert.equal(await decorate('企业微信', '讲下商机'), '企业微信 · 讲下商机');
assert.equal(await decorate('逆向工程', '工程文档'), '逆向工程 · 工程文档');
assert.equal(await decorate('微信', '企业微信接口说明'), '微信 · 企业微信接口说明', 'ordinary title content is retained');
console.log('Channel titles: WeChat, WeCom, reverse docs, restored legacy prefixes and idempotent source-preserving updates passed');
