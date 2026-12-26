import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { transformSync } from 'esbuild';

const require = createRequire(import.meta.url);
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
function load(file) {
  const full = resolve(root, file);
  const module = { exports: {} };
  const { code } = transformSync(readFileSync(full, 'utf8'), { loader: 'ts', format: 'cjs', target: 'es2020' });
  new Function('module', 'exports', 'require', code)(module, module.exports,
    name => name.startsWith('.') ? load(resolve(dirname(full), `${name}.ts`)) : require(name));
  return module.exports;
}

let migration;
try { migration = load('src/lib/im/migration.ts'); }
catch (error) { assert.fail(`IM migration is unavailable: ${error.message}`); }
const legacy = {
  currentGitRepo: 'D:/work', wecomActiveBotId: 'a', wecomEngine: 'dsh',
  wecomPermission: 'workspace', wecomRepoPath: 'D:/legacy', wecomAnswerMode: 'linked',
  wecomBots: [
    { id: 'a', botId: 'botA', botSecret: 'enc:v1:a', enabled: true, remark: '生产', engine: 'dsh', skywalkingAddr: 'https://oap', skywalkingHeader: 'Auth: secret', corpId: 'corpA', corpSecret: 'enc:v1:corp', maxJobs: 12 },
    { id: 'b', botId: 'botB', botSecret: 'enc:v1:b', enabled: false, engine: 'tianji' },
  ],
  weixinBotId: 'wx', weixinBotToken: 'enc:v1:wx', weixinUserId: 'user', weixinEnabled: true,
};
const model = { id: 'model', isDefault: true };
const workspace = migration.migrateImWorkspace(legacy, [{ id: 'mcp', enabled: true }], [model]);
assert.equal(workspace.accounts.length, 3);
assert.equal(workspace.profiles.length, 3);
assert.equal(new Set(workspace.profiles.map(p => p.id)).size, 3);
assert.equal(workspace.accounts[0].id, 'a');
assert.equal(workspace.accounts[0].credentials.botSecret, 'enc:v1:a');
assert.equal(workspace.accounts[1].enabled, false);
const weixin = workspace.accounts.find(a => a.channel === 'weixin');
const wxProfile = workspace.profiles.find(p => p.id === weixin.profileId);
assert.equal(wxProfile.config.engine, 'tianji', 'legacy Weixin actually used Tianji even when active WeCom used DSH');
assert.equal(wxProfile.config.tianjiModel, 'model');
assert.equal(wxProfile.config.permission, 'workspace');
assert.equal(wxProfile.config.repoPath, 'D:/legacy');
assert.equal(wxProfile.config.answerMode, 'linked');
assert.deepEqual(wxProfile.mcpServerIds, ['mcp']);
assert.deepEqual(wxProfile.connectorIds, [], 'Weixin must not inherit unrelated business/log credentials');
assert.equal(workspace.connectors.filter(c => c.kind === 'wecom-business').length, 1);
assert.equal(workspace.connectors.filter(c => c.kind === 'skywalking').length, 1);
assert.deepEqual(migration.migrateImWorkspace(legacy, [{ id: 'mcp', enabled: true }], [model]), workspace, 'migration is deterministic');
assert.equal(migration.migrateImWorkspace({ wecomBots: [] }, [], []).accounts.length, 0);
const oldFlat = migration.migrateImWorkspace({ wecomBotId: 'old', wecomBotSecret: 'secret', wecomEnabled: true }, [], []);
assert.equal(oldFlat.accounts.length, 1);
assert.equal(oldFlat.accounts[0].credentials.botId, 'old');
assert.equal(oldFlat.accounts[0].createdAt, 0, 'legacy imports must not manufacture migration-time identities');
const fallbackSky=migration.migrateImWorkspace({wecomBots:[{id:'fallback',skywalkingProfiles:{},skywalkingAddr:'https://flat-oap',skywalkingEnv:'prod'}]},[],[]);
assert.equal(fallbackSky.connectors[0]?.config.addr,'https://flat-oap','an absent selected environment retains effective flat log source');
const migratedDraft = { ...weixin, access: { ...weixin.access, allowUsers: [] } };
assert.deepEqual(migration.accessAfterWeixinBinding(migratedDraft, 'new-user').allowUsers, ['new-user']);
assert.deepEqual(migration.accessAfterWeixinBinding({ ...migratedDraft, access: { ...migratedDraft.access, dmPolicy: 'disabled' } }, 'new-user').dmPolicy, 'disabled');
const profileConfig = migration.effectiveProfileConfig(workspace, workspace.profiles[0]);
assert.equal(profileConfig.corpId, 'corpA');
assert.equal(profileConfig.skywalkingAddr, 'https://oap', 'a single migrated source remains available to legacy plans');
assert.equal(profileConfig.skywalkingHeader, 'Auth: secret');
const managedLog = structuredClone(workspace);
managedLog.skillPackages = [{ id: 'managed-log', name: 'pmys-skywalking-logs', version: 'v1', enabled: true }];
managedLog.profiles[0].skillPackageBindings = [{ skillId: 'managed-log', version: 'v1', entryIds: [] }];
assert.equal(migration.effectiveProfileConfig(managedLog, managedLog.profiles[0]).skywalkingAddr, undefined, 'managed logs must use the host route');
managedLog.skillPackages[0].enabled = false;
managedLog.skillPackages[0].version = 'v2';
assert.equal(migration.effectiveProfileConfig(managedLog, managedLog.profiles[0]).skywalkingAddr, undefined, 'disabled or stale package bindings must not re-enable flat logs');
const multiSky = structuredClone(workspace);
multiSky.connectors.push({ id: 'second-production', kind: 'skywalking', config: { addr: 'https://other-oap.invalid', env: 'prod' } });
multiSky.profiles[0].connectorIds.push('second-production');
multiSky.profiles[0].config.skywalkingEnv = 'test';
multiSky.profiles[0].config.skywalkingTimezoneOffsetMinutes = 600;
const multiConfig = migration.effectiveProfileConfig(multiSky, multiSky.profiles[0]);
assert.equal(multiConfig.skywalkingAddr, undefined, 'multiple labeled sources must never fall back to the first');
assert.equal(multiConfig.skywalkingEnv, undefined, 'stale flat environment does not bleed into the host route');
assert.equal(multiConfig.skywalkingTimezoneOffsetMinutes, undefined);
multiSky.connectors.push({ id: 'unlabeled', kind: 'skywalking', config: { addr: 'https://legacy-oap.invalid', header: 'legacy-header' } });
multiSky.profiles[0].connectorIds.push('unlabeled');
assert.equal(migration.effectiveProfileConfig(multiSky, multiSky.profiles[0]).skywalkingAddr, undefined, 'a mixed profile cannot fall back to the legacy source');
multiSky.profiles[0].connectorIds = ['unlabeled'];
assert.equal(migration.effectiveProfileConfig(multiSky, multiSky.profiles[0]).skywalkingAddr, 'https://legacy-oap.invalid');
multiSky.connectors.at(-1).enabled = false;
assert.equal(migration.effectiveProfileConfig(multiSky, multiSky.profiles[0]).skywalkingAddr, undefined);
assert.deepEqual(migration.affectedAccounts(workspace, workspace.profiles[0].id).map(a => a.id), ['a']);
assert.equal(migration.effectiveProfileConfig(workspace, wxProfile).skywalkingAddr, undefined);
const saved = {...workspace.profiles[0], config:{...workspace.profiles[0].config, engine:'codex', permission:'full', codexModel:'cli-model', codexEffort:'cli-effort'}};
const effective = migration.effectiveProfileConfig(workspace, saved);
assert.equal(effective.corpSecret, profileConfig.corpSecret, 'Codex resolves the explicitly bound business connector');
assert.equal(effective.skywalkingHeader, profileConfig.skywalkingHeader);
const { buildBotApplyPayload } = load('src/lib/wecomChannel.ts');
const payload = await buildBotApplyPayload({bot:{id:'a',...effective,repoPath:''}, settings:{currentGitRepo:'D:/other'}, models:[model], mcpServers:[{enabled:true,name:'unused',command:'unused',args:''}]});
assert.deepEqual([payload.engine, payload.permission, payload.codexModel, payload.codexEffort], ['codex', 'full', 'cli-model', 'cli-effort']);
assert.deepEqual([payload.workspace, payload.agent, payload.mcpEnabled, payload.mcp], ['', null, false, []], 'Codex has no ambient workspace or forwarded agent resources');
assert.equal(saved.config.permission, 'full', 'other engines keep their saved permission');
assert.deepEqual(migration.mergeSkillCatalog([{name:'a',source:'project',enabled:false,body:'a'}],[{name:'b',source:'global',enabled:true,body:'b'}]).map(s=>[s.name,s.enabled]),[['a',false],['b',true]]);
console.log('IM migration: independent accounts/profiles, Weixin snapshot, connector scope and deterministic legacy import passed');
