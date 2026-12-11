import assert from 'node:assert/strict';
import { buildSync } from 'esbuild';
const registered = new Set();
const calls = [];
const shortcutPlugin = {
  register: async (key) => { calls.push(['register',key]); if(key==='Ctrl+Alt+B')throw Error('occupied'); registered.add(key); },
  unregister: async (key) => { calls.push(['unregister',key]); registered.delete(key); },
  isRegistered: async (key) => registered.has(key),
};
const { outputFiles } = buildSync({ entryPoints:['src/lib/aiHubShortcut.ts'], bundle:true, platform:'node', format:'cjs', write:false, external:['@tauri-apps/plugin-global-shortcut','@tauri-apps/api/core'] });
const module={exports:{}};
new Function('module','exports','require',outputFiles[0].text)(module,module.exports,(name)=>name==='@tauri-apps/plugin-global-shortcut'?shortcutPlugin:{invoke:async()=>{}});
const {registerAiHubShortcut,unregisterAiHubShortcut,normalizeShortcut}=module.exports;
assert.equal((await registerAiHubShortcut('Ctrl+Alt+A')).ok,true);
assert.equal((await registerAiHubShortcut('Ctrl+Alt+B')).ok,false);
assert.ok(registered.has('Ctrl+Alt+A'),'failed replacement must keep working previous shortcut');
assert.equal((await registerAiHubShortcut('Ctrl+Alt+C')).ok,true);
assert.deepEqual([...registered],['Ctrl+Alt+C']);
const cCalls=calls.length;assert.equal((await registerAiHubShortcut('Ctrl+Alt+C')).ok,true);assert.equal(calls.length,cCalls);
await unregisterAiHubShortcut();assert.equal(registered.size,0);
assert.equal(normalizeShortcut('  '),'Ctrl+Alt+K');
console.log('Shortcut regression: failed replacement preserves previous binding; successful replacement retires old binding; unchanged binding and default passed');
