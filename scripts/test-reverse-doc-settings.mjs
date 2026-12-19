import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import ts from "typescript";

// Run the real component with a tiny hook/JSX host; no DOM or Tauri process needed.
const source = readFileSync(new URL("../src/components/reverseDoc/ReverseDocSettings.tsx", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX, target: ts.ScriptTarget.ES2022 },
}).outputText + "\nexports.testPayload = settingsPayload;";
// Exercise the production character cap, including its Unicode counting and truncation.
const channel = {};
const channelSource = readFileSync(new URL("../src/lib/wecomChannel.ts", import.meta.url), "utf8");
vm.runInNewContext(ts.transpileModule(channelSource, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText, { exports: channel, require: () => ({}) });
const scenes = ["baseline-atlas", "baseline", "incremental", "backfill"];
const defaults = {
  systemPrompt: "Built-in system", qualityPrompt: "Built-in quality",
  noticePrompt: "Type｜Feature｜Change｜Impact\nBackfill: list evidenced changes in the selected dates.\nOutput rules: list at most 10 items.",
  scenePrompts: Object.fromEntries(scenes.map(key => [key, `Built-in ${key}`])),
};
const initial = {
  id: "project", name: "Docs", repoPath: "D:/repo", docDir: "doc", sources: [{ path: "D:/repo", branch: "main" }],
  engine: "tianji", modelId: "", dshModel: "", dshEffort: "", systemPrompt: "", qualityPrompt: "",
  qualityCheck: false, scheduleEnabled: true, scheduleTime: "18:00", cron: "",
  webhooks: { wecom: "encrypted:existing", feishu: "", dingtalk: "" },
};

function harness({ allowDiscard = false } = {}) {
  const slots = [], effects = [], timers = new Map(), saves = [], encrypted = [], events = [], locations = [];
  let cursor = 0, timerId = 0, tree, saving, rejectSave, resolveSave, closed = 0, saved = 0;
  const react = {
    useState(value) {
      const index = cursor++;
      if (!(index in slots)) slots[index] = typeof value === "function" ? value() : value;
      return [slots[index], next => { slots[index] = typeof next === "function" ? next(slots[index]) : next; }];
    },
    useRef(value) { const index = cursor++; return slots[index] ??= { current: value }; },
    useId() { return `id-${cursor++}`; },
    useEffect(effect, deps) {
      const index = cursor++;
      if (!(index in slots)) { slots[index] = true; effects.push(effect); }
    },
  };
  const jsx = (type, props) => ({ type, props });
  const store = { aiModels: [], settings: { aiSceneModels: {} } };
  const mocks = {
    react, "react/jsx-runtime": { jsx, jsxs: jsx, Fragment: "fragment" },
    "react-dom": { createPortal: value => value },
    "react-i18next": { useTranslation: () => ({ t: key => key }) },
    "../../core/pathUtils": { normalizePath: value => value, projectNameFromPath: value => value.split("/").at(-1) },
    "../../core/store": { useGlobalStore: selector => selector(store) },
    "../../hooks/useInvokeError": { useInvokeErrorTranslator: () => error => error.message },
    "../../lib/aiSceneModels": { resolveSceneModel: () => null },
    "../../lib/capabilities/navigation": { openCapabilityCenter: location => locations.push({ ...location }) },
    "../../lib/wecomChannel": {
      DOCGEN_PROMPT_CHAR_CAP: channel.DOCGEN_PROMPT_CHAR_CAP, normalizeDocgenPrompt: channel.normalizeDocgenPrompt,
      protectSecret: async value => { encrypted.push(value); return `encrypted:${value}`; },
    },
    "../../lib/reverseDoc": {
      WEBHOOK_SERVICES: ["wecom", "feishu", "dingtalk"],
      REVERSE_DOC_SCENES: scenes,
      reverseDocSceneKey: key => `scene.${key}`,
      reverseDoc: {
        promptDefaults: async () => defaults,
        save: (config, expectedFingerprint) => {
          saves.push({ config, expectedFingerprint });
          return new Promise((resolve, reject) => { resolveSave = resolve; rejectSave = reject; });
        },
      },
    },
    "../ConfirmModal": { useConfirm: () => async () => { events.push("confirm"); return allowDiscard; } },
  };
  const module = { exports: {} };
  vm.runInNewContext(compiled, {
    exports: module.exports, module, require: name => mocks[name] ?? new Proxy({}, { get: (_, key) => key }),
    document: { body: {} },
    setTimeout: (callback, delay) => { const id = ++timerId; timers.set(id, { callback, delay }); return id; },
    clearTimeout: id => timers.delete(id),
  });
  function render(extra = {}) {
    cursor = 0;
    tree = module.exports.default({ initial, configFingerprint: "opened", initialSection: "schedule", busy: false,
      onClose: () => closed++, onSaving: value => { saving = value; }, onSaved: () => saved++, ...extra });
    return tree;
  }
  function nodes(node) {
    if (!node || typeof node !== "object") return [];
    if (Array.isArray(node)) return node.flatMap(nodes);
    return [node, ...nodes(node.props?.children)];
  }
  const find = predicate => nodes(tree).find(predicate);
  const saveButton = () => find(node => node.type === "button" && node.props.className === "btn btn-primary");
  const status = () => find(node => node.props?.className === "rd-settings-save-hint").props.children;
  const editCron = value => {
    const cron = () => find(node => node.type === "input" && node.props.placeholder === "0 18 * * 1-5");
    if (!cron()) {
      find(node => node.props?.children === "settings.customCron").props.onClick();
      render();
    }
    cron().props.onChange({ target: { value } });
  };
  return { render, effects, timers, saves, encrypted, events, locations, saveButton, status, editCron, find,
    payload: module.exports.testPayload,
    fail: () => rejectSave(new Error("save failed")), succeed: () => resolveSave({ config: initial }),
    state: () => ({ saving, saved, closed }),
  };
}

const flush = async () => { for (let i = 0; i < 8; i++) await Promise.resolve(); };
const app = harness();
const baseline = app.payload(initial, defaults, initial.scheduleTime);
const same = app.payload({ ...initial, name: " Docs ", docDir: " doc ", dshModel: "  ", dshEffort: " ",
  sources: [{ ...initial.sources[0], branch: " main " }], docSkill: "reverse-doc", mcpEnabled: true,
  gitTools: true, autoPush: false, scheduleTime: "" }, defaults, initial.scheduleTime,
  { systemPrompt: "  Built-in system  " }, { feishu: "  " });
assert.equal(JSON.stringify(same), JSON.stringify(baseline), "all normalized no-op edits match the baseline");
assert.equal(app.payload(initial, defaults, initial.scheduleTime, { systemPrompt: " custom " }).systemPrompt, "custom");
assert.equal(app.payload(initial, defaults, initial.scheduleTime, {}, { wecom: "" }).webhooks.wecom, "", "removing a saved webhook is a real edit");
assert.equal(app.payload(initial, defaults, initial.scheduleTime, {}, { feishu: " https://example.test/hook " }).webhooks.feishu,
  "https://example.test/hook", "replacement URLs are trimmed before encryption");
app.render();
assert.equal(app.saveButton().props.disabled, true, "unchanged draft disables save");
app.editCron("   "); app.render();
assert.equal(app.status(), "settings.unsaved", "an empty custom schedule cannot silently run daily");
app.find(node => node.props?.children === "settings.daily").props.onClick(); app.render();
assert.equal(app.saveButton().props.disabled, true, "restoring daily mode clears the invalid custom schedule");
app.editCron("0 18 * * 1-5"); app.render();
assert.equal(app.saveButton().props.disabled, false);
app.render({ initial: { ...initial, cron: "0 18 * * 1-5", webhooks: { ...initial.webhooks, wecom: "encrypted:rotated" } },
  configFingerprint: "polled" });
assert.equal(app.saveButton().props.disabled, false, "parent polling does not replace editor baseline");
// Invoke the same pre-render event twice to reproduce React's state-update gap.
const click = app.saveButton().props.onClick;
click(); click();
app.render();
assert.equal(app.saveButton().props["aria-busy"], true);
assert.ok(app.saveButton().props.children.includes("settings.saving"));
assert.equal(app.find(node => node.props?.role === "dialog").props["aria-busy"], true);
assert.equal(app.status(), "settings.unsaved", "slow hint does not flash immediately");
assert.equal([...app.timers.values()][0].delay, 800);
for (const timer of app.timers.values()) timer.callback();
app.render();
assert.equal(app.status(), "settings.savingHint");
await flush();
assert.equal(app.saves.length, 1, "double click issues one save");
assert.equal(app.saves[0].expectedFingerprint, "opened", "save checks the version from when the editor opened");
assert.equal(app.encrypted.length, 0, "untouched encrypted webhooks are preserved");
app.fail(); await flush(); app.render();
assert.equal(app.state().saved, 0);
assert.equal(app.state().closed, 0);
assert.equal(app.state().saving, false);
assert.equal(app.timers.size, 0);
assert.equal(app.saveButton().props.disabled, false, "failed save keeps draft retryable");
assert.ok(app.find(node => node.props?.role === "alert" && node.props.children === "save failed"));
app.saveButton().props.onClick(); await flush();
app.succeed(); await flush();
assert.equal(app.state().saved, 1, "success alone notifies parent");
assert.equal(app.timers.size, 0);

const closeApp = harness();
closeApp.render(); closeApp.editCron("changed"); closeApp.render();
await closeApp.find(node => node.type === "button" && node.props.children === "action.close").props.onClick();
await flush();
assert.deepEqual(closeApp.events, ["confirm"], "dirty close still requests confirmation");
assert.equal(closeApp.state().closed, 0);

const missingTime = harness();
missingTime.render();
missingTime.find(node => node.props?.type === "time").props.onChange({ target: { value: "" } });
missingTime.render();
assert.equal(missingTime.status(), "settings.unsaved", "clearing required time keeps a draft");
assert.equal(missingTime.saveButton().props.disabled, false);
missingTime.saveButton().props.onClick();
missingTime.render();
assert.ok(missingTime.find(node => node.props?.role === "alert" && node.props.children === "settings.scheduleRequired"));
assert.equal(missingTime.saves.length, 0);
missingTime.find(node => node.props?.children === "action.close").props.onClick();
await flush();
assert.deepEqual(missingTime.events, ["confirm"]);
assert.equal(missingTime.state().closed, 0);

const qualityApp = harness();
const qualityProps = { initialSection: "prompts", resume: true, initial: { ...initial, engine: "dsh", qualityCheck: true } };
qualityApp.render(qualityProps);
const qualityToggle = () => qualityApp.find(node => node.props?.label === "field.qualityCheck");
assert.equal(qualityToggle().props.checked, true, "opens with the project's saved setting");
qualityToggle().props.onChange(false);
qualityApp.render(qualityProps);
qualityApp.saveButton().props.onClick();
await flush();
assert.equal(qualityApp.saves[0].config.qualityCheck, false, "can save and resume with review off");
assert.equal(qualityApp.saves[0].config.scheduleEnabled, true, "schedule is independent of review");
assert.equal(qualityApp.saves[0].expectedFingerprint, "opened");
qualityApp.succeed();
await flush();
assert.equal(qualityApp.state().saved, 1);

const promptApp = harness();
const fullPrompt = "字".repeat(channel.DOCGEN_PROMPT_CHAR_CAP - 1) + "🌐";
promptApp.render({ initial: { ...initial, systemPrompt: fullPrompt }, initialSection: "prompts" });
for (const effect of promptApp.effects) effect();
await flush();
promptApp.render();
promptApp.find(node => node.props?.role === "tab" && node.props.children === "settings.commonPrompt").props.onClick();
promptApp.render();
assert.equal(promptApp.saveButton().props.disabled, true);
const systemPrompt = () => promptApp.find(node => node.type === "textarea" && node.props["aria-label"] === "field.systemPrompt");
assert.equal(systemPrompt().props.disabled, false);
systemPrompt().props.onChange({ target: { value: fullPrompt + "!" } });
promptApp.render();
assert.equal(promptApp.status(), "settings.unsaved", "appending beyond the cap keeps a draft");
assert.equal(promptApp.saveButton().props.disabled, false);
promptApp.saveButton().props.onClick();
promptApp.render();
assert.ok(promptApp.find(node => node.props?.role === "alert" && node.props.children === "settings.promptTooLong"));
assert.equal(promptApp.saves.length, 0);
promptApp.find(node => node.props?.children === "action.close").props.onClick();
await flush();
assert.deepEqual(promptApp.events, ["confirm"]);
assert.equal(promptApp.state().closed, 0);
systemPrompt().props.onChange({ target: { value: fullPrompt } });
promptApp.render();
assert.equal(promptApp.saveButton().props.disabled, true, "restoring the original clears the draft");

const sceneApp = harness();
const openScenes = { initialSection: "prompts", initialScene: "incremental",
  initial: { ...initial, scenePrompts: { incremental: "Saved delta" } } };
sceneApp.render(openScenes);
for (const effect of sceneApp.effects) effect();
await flush();
sceneApp.render(openScenes);
const sceneSelect = () => sceneApp.find(node => node.props?.["aria-label"] === "settings.sceneSelect");
const sceneEditor = () => sceneApp.find(node => node.type === "textarea");
const selectScene = key => { sceneSelect().props.onValueChange(key); sceneApp.render(openScenes); };
const editScene = value => { sceneEditor().props.onChange({ target: { value } }); sceneApp.render(openScenes); };
assert.equal(sceneSelect().props.value, "incremental");
assert.equal(sceneEditor().props.value, "Saved delta");
editScene("Draft delta");
selectScene("backfill");
assert.equal(sceneEditor().props.value, defaults.scenePrompts.backfill);
editScene("Draft history");
selectScene("incremental");
assert.equal(sceneEditor().props.value, "Draft delta");
sceneApp.find(node => node.type === "button" && node.props.className === "rd-model-action" &&
  [node.props.children].flat().includes("settings.promptRestore")).props.onClick();
sceneApp.render(openScenes);
assert.equal(sceneEditor().props.value, defaults.scenePrompts.incremental);
selectScene("backfill");
assert.equal(sceneEditor().props.value, "Draft history");
sceneApp.saveButton().props.onClick(); await flush();
assert.equal(sceneApp.saves[0].expectedFingerprint, "opened");
assert.deepEqual({ ...sceneApp.saves[0].config.scenePrompts }, { backfill: "Draft history" });
sceneApp.succeed(); await flush();

async function openNotice(config = initial) {
  const app = harness();
  const props = { initial: config, initialSection: "prompts" };
  const render = () => app.render(props);
  render();
  for (const effect of app.effects) effect();
  await flush();
  render();
  app.find(node => node.props?.role === "tab" && node.props.children === "field.noticePrompt").props.onClick();
  render();
  const editor = () => app.find(node => node.type === "textarea" && node.props["aria-label"] === "field.noticePrompt");
  return { app, render, editor };
}

const notice = await openNotice();
assert.equal(notice.editor().props.value, defaults.noticePrompt);
const customNotice = defaults.noticePrompt
  .replace("｜Impact", "｜Buyer impact")
  .replace("evidenced changes", "evidenced procurement changes")
  .replace("10 items", "5 items");
notice.editor().props.onChange({ target: { value: `  ${customNotice}  ` } });
notice.render();
notice.app.saveButton().props.onClick(); await flush();
const savedNotice = notice.app.saves[0].config;
assert.equal(savedNotice.noticePrompt, customNotice);
assert.equal(savedNotice.systemPrompt, "");
assert.equal(savedNotice.qualityPrompt, "");
assert.deepEqual({ ...savedNotice.scenePrompts }, {});
notice.app.succeed(); await flush();

const reopened = await openNotice(savedNotice);
assert.equal(reopened.editor().props.value, savedNotice.noticePrompt);
reopened.app.find(node => node.type === "button" && node.props.className === "rd-model-action" &&
  [node.props.children].flat().includes("settings.promptRestore")).props.onClick();
reopened.render();
assert.equal(reopened.editor().props.value, defaults.noticePrompt);
reopened.app.saveButton().props.onClick(); await flush();
assert.equal(reopened.app.saves[0].config.noticePrompt, "");
reopened.app.succeed(); await flush();

const oversizedNotice = await openNotice();
oversizedNotice.editor().props.onChange({ target: { value: fullPrompt + "!" } });
oversizedNotice.render();
oversizedNotice.app.find(node => node.props?.role === "tab" && node.props.children === "field.qualityPrompt").props.onClick();
oversizedNotice.render();
oversizedNotice.app.saveButton().props.onClick();
oversizedNotice.render();
assert.ok(oversizedNotice.editor(), "saving an oversized notice prompt returns to its editor");
assert.ok(oversizedNotice.app.find(node => node.props?.role === "alert" && node.props.children === "settings.promptTooLong"));
assert.equal(oversizedNotice.app.saves.length, 0);

const unmountApp = harness();
unmountApp.render(); unmountApp.editCron("changed"); unmountApp.render();
unmountApp.saveButton().props.onClick();
assert.equal(unmountApp.timers.size, 1);
// The first registered effect owns the delayed save hint's unmount cleanup.
unmountApp.effects[0]()();
assert.equal(unmountApp.timers.size, 0, "unmount clears delayed hint timer");
await flush(); unmountApp.fail(); await flush();

const repoApp = harness();
const repos = { initial: { ...initial, sources: [...initial.sources, { path: "D:/api", branch: "dev" }] },
  initialSection: "repositories", cursors: { "D:/api": "0123456789abcdef" } };
repoApp.render(repos);
for (const [key, value] of [["settings.filter", "API"], ["settings.batch", "release"]]) {
  repoApp.find(node => node.props?.["aria-label"] === key).props.onChange({ target: { value } });
  repoApp.render(repos);
}
repoApp.find(node => node.props?.children === "settings.applyBatch").props.onClick();
repoApp.render(repos);
assert.ok(repoApp.find(node => node.props?.children === "settings.resetCursor"));
repoApp.saveButton().props.onClick(); await flush();
assert.equal(repoApp.saves[0].config.sources[0].branch, "main", "bulk edits skip hidden sources");
assert.equal(repoApp.saves[0].config.sources[1].branch, "release");
repoApp.succeed(); await flush();

const agentApp = harness();
const existingAgentConfig = {initialSection: "agent", initial: { ...initial, docSkill: "saved-copy", mcpServerIds: ["existing"] }};
const guideButton = app => app.find(node => node.type === "button" && [node.props.children].flat().includes("settings.viewBuiltinTools"));
agentApp.render(existingAgentConfig);
const skillPicker = agentApp.find(node => node.props?.kind === "skill");
assert.equal(skillPicker.props.value[0], "saved-copy", "opening an existing project preserves its selected skill");
assert.equal(skillPicker.props.workspacePath, initial.repoPath);
assert.equal(skillPicker.props.returnTo, "reverse-docs?project=project&settings=agent");
assert.equal(agentApp.find(node => node.props?.kind === "mcp").props.value[0], "existing");
assert.equal(await skillPicker.props.onManage(), true, "clean draft allows direct management");
await guideButton(agentApp).props.onClick();
assert.deepEqual(agentApp.events, [], "a clean project opens the guide directly");
assert.deepEqual(agentApp.locations, [{ guide: "reverse-doc", workspacePath: initial.repoPath, returnTo: skillPicker.props.returnTo }]);
skillPicker.props.onChange(["new-copy"]);
agentApp.find(node => node.props?.kind === "mcp").props.onChange(["docs"]);
agentApp.find(node => node.props?.label === "settings.parallel").props.onChange(false);
agentApp.render(existingAgentConfig);
assert.equal(await agentApp.find(node => node.props?.kind === "skill").props.onManage(), false, "rejecting discard keeps a dirty draft in project settings");
agentApp.find(node => node.props?.label === "field.mcpEnabled").props.onChange(false);
agentApp.render(existingAgentConfig);
assert.equal(agentApp.find(node => node.props?.kind === "mcp"), undefined);
await guideButton(agentApp).props.onClick();
assert.deepEqual(agentApp.events, ["confirm", "confirm"], "leaving a dirty draft to view the guide requires the same confirmation");
assert.equal(agentApp.locations.length, 1, "canceling leaves the user in the draft");
agentApp.saveButton().props.onClick(); await flush();
assert.equal(agentApp.saves[0].config.docSkill, "new-copy");
assert.equal(agentApp.saves[0].config.mcpEnabled, false, "switching MCP off keeps the explicit binding for future use");
assert.deepEqual(agentApp.saves[0].config.mcpServerIds, ["docs"]);
assert.equal(agentApp.saves[0].config.parallelAnalysis, false);
assert.equal(agentApp.saves[0].config.autoRepair, true);
agentApp.succeed(); await flush();

const discardApp = harness({ allowDiscard: true });
const scopedAgentConfig = { initialSection: "agent", initial: { ...initial, id: "Docs & APIs", workspacePath: "D:/source workspace" } };
discardApp.render(scopedAgentConfig);
discardApp.find(node => node.props?.label === "settings.parallel").props.onChange(false);
discardApp.render(scopedAgentConfig);
await guideButton(discardApp).props.onClick();
assert.deepEqual(discardApp.events, ["confirm"]);
assert.equal(discardApp.saves.length, 0, "confirmed navigation discards the edit without saving it");
assert.deepEqual(discardApp.locations, [{ guide: "reverse-doc", workspacePath: "D:/source workspace", returnTo: "reverse-docs?project=Docs%20%26%20APIs&settings=agent" }]);

const page = readFileSync(new URL("../src/components/ReverseDocPage.tsx", import.meta.url), "utf8");
const onSaved = page.match(/onSaved=\{\(saved\) => \{([\s\S]*?)\}\}/)[1];
assert.ok(onSaved.includes("++activeFetch.current"), "save invalidates stale requests");
assert.ok(!onSaved.includes("refresh()"), "save result avoids redundant full refresh");
for (const language of ["zh-CN", "en-US"]) {
  const locale = JSON.parse(readFileSync(new URL(`../src/locales/${language}/reverseDoc.json`, import.meta.url), "utf8"));
  assert.ok(locale.settings.saving && locale.settings.savingHint);
  assert.ok(locale.settings.viewBuiltinTools);
  assert.ok(locale.field.noticePrompt && locale.settings.noticePromptHint);
  assert.ok(locale.status["review-pending"] && locale.status["delivery-pending"] && locale.review.qualityVerdict.skipped);
  for (const section of ["repositories", "engine", "agent", "prompts", "schedule", "delivery"]) {
    assert.ok(locale.settings.section[section]);
  }
}
// Parallel workspace events must keep independent counts and reset when a new run starts.
const progressApi = {};
const progressSource = readFileSync(new URL("../src/lib/reverseDoc.ts", import.meta.url), "utf8");
vm.runInNewContext(ts.transpileModule(progressSource, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText, { exports: progressApi, require: () => ({}) });
const progress = {};
const coverageDetail = "文档已保留，待继续修订。\r\n覆盖核验发现以下问题，请按原 topic 更新 research_findings。\r\n\r\n「任务边界」api、ui 待核实：缺少固定源码依据\r\n其他原因";
assert.equal(progressApi.reverseDocCoverageIssue({ errorKind: "coverage", detail: coverageDetail }), "「任务边界」api、ui 待核实：缺少固定源码依据");
assert.equal(progressApi.reverseDocCoverageIssue({ errorKind: "quality", detail: coverageDetail }), undefined);
assert.equal(progressApi.reverseDocCoverageIssue({ errorKind: "coverage", detail: "旧运行没有结构化原因" }), undefined);
function emit(projectId, detail, overrides = {}) {
  const event = { projectId, runId: "a", phase: "analyze", detail, done: 0, total: 0, ...overrides };
  progress[projectId] = progressApi.mergeRunProgress(progress[projectId], event, "12:00:00");
}
emit("one", "analyze", { done: 9, total: 28 });
emit("two", "collect", { done: 1, total: 2, phase: "collect" });
for (const detail of ["read", "read", "search", "history"]) emit("one", detail);
assert.equal(progress.one.done, 9);
assert.equal(progress.one.total, 28);
assert.equal(progress.two.done, 1);
assert.deepEqual(Array.from(progress.one.recent, item => item.detail), ["history", "search", "read"]);
emit("one", "writing", { phase: "generate" });
assert.equal(progress.one.total, 0);
emit("one", "another run", { runId: "b" });
assert.equal(progress.one.recent.length, 1);
assert.equal(progressApi.mergeRunProgress(undefined, progress.two, "12:00:05").recent.length, 1);
console.log("ReverseDocSettings: save, retry, confirmation, refresh guard, locales and interleaved progress passed.");
