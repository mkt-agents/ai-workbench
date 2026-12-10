import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const require = createRequire(import.meta.url);
let locale = 'zh-CN';
const translate = (key, values = {}) => {
  const resource = JSON.parse(readFileSync(new URL(`../src/locales/${locale}/aihub.json`, import.meta.url), 'utf8'));
  const text = key.split('.').reduce((value, part) => value?.[part], resource) ?? values.defaultValue ?? key;
  return String(text).replace(/\{\{(\w+)\}\}/g, (_, name) => String(values[name] ?? ''));
};
function loadSource(name) {
  const { code } = transformSync(readFileSync(new URL(`../src/components/aiHub/${name}.tsx`, import.meta.url), 'utf8'), { loader: 'tsx', format: 'cjs', jsx: 'automatic' });
  const module = { exports: {} };
  new Function('module', 'exports', 'require', code)(module, module.exports, (id) => {
    if (id === 'react-i18next') return { useTranslation: () => ({ t: translate }) };
    if (id.startsWith('react') || id === 'lucide-react') return require(id);
    if (id === './RetryStepSummary') return loadSource('RetryStepSummary');
    return {};
  });
  return module.exports;
}
const { AgentLiveSteps } = loadSource('AgentActivity');
const render = (steps) => renderToStaticMarkup(React.createElement(AgentLiveSteps, { steps })).replace(/<[^>]+>/g, '');
const legacyHttp = { tool: 'retry', status: 'info', summary: '模型服务返回 503，0.4 秒后自动重试（第 1 次）' };
const legacyFallback = { tool: 'retry', status: 'info', summary: 'Primary 没能回答，改用备用模型 Backup 重试' };
assert.match(render([legacyHttp]), /HTTP 503|模型服务返回 503/, 'Historical retries must show their real failure reason');
assert.match(render([legacyFallback]), /Primary.*Backup/, 'Historical fallback must name both models');
const http = { ...legacyHttp, retry: { kind: 'http', model: 'Primary', status: 503, attempt: 1, maxRetries: 1, waitMs: 400 } };
const switched = { ...legacyFallback, retry: { kind: 'fallback', model: 'Primary', nextModel: 'Backup' } };
assert.match(render([http]), /Primary.*HTTP 503.*0\.4.*1\/1/);
assert.match(render([switched]), /Primary.*已切换.*Backup/);
locale = 'en-US';
assert.match(render([http]), /Primary.*HTTP 503.*Retry 1\/1 in 0\.4s/);
assert.match(render([switched]), /Primary.*Switched to backup model Backup/);
assert.match(render([{ tool: 'retry', status: 'info', summary: '流式读取中断', retry: { kind: 'stream', model: 'Primary' } }]), /Primary.*Stream interrupted/);
assert.match(render([{ tool: 'retry', status: 'info', summary: 'empty', retry: { kind: 'empty', model: 'Backup' } }]), /Backup.*Empty response/);
assert.match(render([{ tool: 'retry', status: 'info', summary: 'reasoning', retry: { kind: 'reasoning', model: 'Primary', outputTokens: 8192 } }]), /8192 tokens/);
assert.match(render([{ tool: 'retry', status: 'info', summary: 'network', retry: { kind: 'connection', model: 'Primary', attempt: 2, maxRetries: 3, waitMs: 700 } }]), /Connection failed.*Retry 2\/3 in 0\.7s/);
console.log('Retry display: historical HTTP errors and fallback model names preserved.');
