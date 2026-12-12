import React from 'react';
import { createRoot } from 'react-dom/client';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import DeepSeekHarness from '../../src/components/DeepSeekHarness';
import { ConfirmDialogProvider } from '../../src/components/ConfirmModal';
import { useGlobalStore } from '../../src/core/store';
import i18n from '../../src/i18n/config';
import '../../src/styles/index.css';

mockWindows('main');
mockIPC(() => null, { shouldMockEvents: true });
localStorage.clear();
localStorage.setItem('workbench-onboarding-dismissed', '1');
let finishStart: () => void;
let finishStop: () => void;
let running = false;
let waiting = false;
let embedded = false;
const instance = { pid: 42, port: 3080, auth_url: 'http://127.0.0.1:3080/fixture' };
const snapshot = () => waiting ? { pid: 42, port: 3080, waiting_for_login: true } : instance;
useGlobalStore.setState({
  dshNodejsInstalled: true,
  dshVersion: '0.3.0-rc.1',
  dshLatestVersion: '0.3.0-rc.1',
  dshHasUpdate: false,
  loadDshStatus: async () => {},
  refreshDshStatus: async () => {},
  invokeListDsh: async () => running ? [snapshot()] : [],
  invokeGetDshVersions: async () => ['0.3.0-rc.1'],
  invokeDshSetEmbed: async ({ visible, url }: {visible: boolean; url: string}) => { embedded = visible && url === instance.auth_url; },
  invokeStartDsh: () => new Promise(resolve => { finishStart = () => { running = true; resolve(snapshot()); }; }),
  invokeStopDsh: () => new Promise(resolve => { finishStop = () => { running = false; resolve('stopped'); }; }),
  invokeCheckDshHttp: async () => false,
} as any);

const delay = (ms = 50) => new Promise(resolve => setTimeout(resolve, ms));
const until = async (condition: () => unknown) => {
  for (let n = 0; n < 100; n++) { if (condition()) return; await delay(25); }
  throw new Error('Harness fixture state did not settle');
};
const stage = () => document.querySelector<HTMLElement>('.dsh-iframe-container [aria-busy="true"]')!;
const metrics = () => {
  const el = stage();
  if (!el) throw new Error('Harness loading stage missing');
  const img = el.querySelector('img')!;
  const hero = img.parentElement!.parentElement!.parentElement!;
  const bounds = el.getBoundingClientRect();
  const slot = el.parentElement!.getBoundingClientRect();
  const image = img.getBoundingClientRect();
  const heroRect = hero.getBoundingClientRect();
  const styles = [...el.querySelectorAll<HTMLElement>('span')].map(node => getComputedStyle(node));
  return {
    imageWidth: image.width, imageHeight: image.height,
    centered: Math.abs(image.x + image.width / 2 - (slot.x + slot.width / 2)) < 3,
    heroWidth: heroRect.width, heroHeight: heroRect.height,
    fillsSlot: Math.abs(bounds.width - slot.width) < 2 && Math.abs(bounds.height - slot.height) < 2,
    animationDirections: styles.filter(style => /spin/.test(style.animationName)).map(style => style.animationDirection),
    arcDirection: getComputedStyle(el.querySelector<HTMLElement>('[class*="orbit-arc"]')!).animationDirection,
    overflow: document.body.scrollWidth > innerWidth || el.scrollWidth > el.clientWidth,
    text: el.textContent,
  };
};

(window as any).harnessFixture = {
  metrics, i18n,
  testLateLogin: async () => {
    waiting = true;
    document.querySelector<HTMLButtonElement>('.dsh-toolbar .commit-icon-btn-primary')!.click();
    await until(() => stage());
    finishStart();
    await until(() => document.querySelector('.dsh-empty-state[role=status]'));
    if (embedded || document.querySelector('.dsh-iframe')) throw new Error('Unauthenticated page opened');
    waiting = false; // Only a later list response contains the URL; no user refresh.
    await until(() => embedded && !document.querySelector('.dsh-empty-state'));
  },
  finishStart: async () => { finishStart(); await until(() => !stage() && document.querySelector('.dsh-stop-btn')); },
  stop: async () => {
    document.querySelector<HTMLButtonElement>('.dsh-stop-btn')!.click();
    await until(() => document.querySelector('.confirm-modal .btn-danger'));
    document.querySelector<HTMLButtonElement>('.confirm-modal .btn-danger')!.click();
    await until(() => finishStop && stage());
  },
  finishStop: async () => { finishStop(); await until(() => !stage()); },
};

createRoot(document.getElementById('fixture')!).render(<ConfirmDialogProvider>
  <main style={{ height: '100vh', display: 'flex', flexDirection: 'column', padding: 12 }}><DeepSeekHarness /></main>
</ConfirmDialogProvider>);
void (async () => {
  await i18n.changeLanguage('zh-CN');
  await until(() => document.querySelector('.dsh-toolbar .commit-icon-btn-primary'));
  // Let the initial status probe finish before starting the service.
  await delay(300);
  document.querySelector<HTMLButtonElement>('.dsh-toolbar .commit-icon-btn-primary')!.click();
  await until(() => finishStart && stage());
  document.title = 'READY Harness loading fixture';
})().catch(error => { document.title = `FAIL ${error.message}`; });
