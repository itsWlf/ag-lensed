#!/usr/bin/env node
// Loads the app page headlessly, collects every control with host/web/docs/collect.js, and checks each against the documentation text (host/web/docs/index.js).
// Usage: node tools/doccheck.mjs [--write] [--url <page url>] [--list]
// Fails on a control without a doc key, a doc key without text, and text that breaks the text rules (docProblems).
// --write saves the collected labels, kinds, ranges, options, and places to host/web/docs/controls.json, which the reference page reads.
// --url checks a running page (for example serve.py with its sidecar) in place of the static server of tools/parity.mjs.
// --list prints every control without a doc key.

import { writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { ROOT, findBrowser, sleep, startStaticServer, sweepOrphans, launchBrowser, openTab, CdpClient, evaluate } from './parity.mjs';
import { DOCS, docProblems, tip } from '../host/web/docs/index.js';

const START_TIMEOUT_MS = 60000;
const SETTLE_MS = 4000;
const POLL_MS = 250;

function arg(name) {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : null;
}

async function collectFrom(pageUrl, devtoolsPort) {
  const target = await openTab(devtoolsPort, 'about:blank');
  const client = new CdpClient(target.webSocketDebuggerUrl);
  await client.ready();
  await client.send('Runtime.enable');
  await client.send('Page.enable');
  await client.send('Page.navigate', { url: pageUrl });
  const deadline = Date.now() + START_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const started = await evaluate(client, "typeof window.lensed === 'object' && window.lensed !== null").catch(() => false);
    if (started) break;
    await sleep(POLL_MS);
  }
  await sleep(SETTLE_MS);
  const reply = await client.send('Runtime.evaluate', { expression: "import('/host/web/docs/collect.js').then((m) => m.collect()).then((r) => JSON.stringify(r))", returnByValue: true, awaitPromise: true });
  if (reply.exceptionDetails) throw new Error(`collect failed: ${reply.exceptionDetails.exception?.description || reply.exceptionDetails.text}`);
  const json = reply.result.value;
  client.close();
  return JSON.parse(json);
}

async function main() {
  const url = arg('--url');
  let site = null;
  let browser = null;
  let result;
  try {
    const executable = findBrowser();
    if (!executable) throw new Error('No browser found. Set LENSED_BROWSER to a Chromium based browser executable.');
    await sweepOrphans().catch(() => {});
    if (!url) site = await startStaticServer(ROOT);
    browser = await launchBrowser(executable);
    result = await collectFrom(url || `http://127.0.0.1:${site.port}/index.html`, browser.port);
  } finally {
    if (browser) await browser.kill();
    if (site) await site.close();
  }

  const problems = [];
  const keys = Object.keys(result.controls);
  for (const key of keys) if (!tip(key)) problems.push(`${key}: no text`);
  for (const [key, text] of Object.entries(DOCS)) problems.push(...docProblems(key, text));
  const unused = Object.keys(DOCS).filter((k) => !keys.includes(k));

  console.log(`controls with a doc key: ${keys.length}`);
  console.log(`controls without a doc key: ${result.missing.length}`);
  if (process.argv.includes('--list')) for (const m of result.missing) console.log(`  missing: ${m}`);
  for (const p of problems) console.log(`  problem: ${p}`);
  if (unused.length) console.log(`entries not seen on the page (built only in other states, or stale): ${unused.join(', ')}`);

  if (process.argv.includes('--write')) {
    const sorted = Object.fromEntries(keys.map((k) => [k, result.controls[k]]));
    await writeFile(join(ROOT, 'host/web/docs/controls.json'), JSON.stringify(sorted, null, 1) + '\n');
    console.log('wrote host/web/docs/controls.json');
  }
  process.exitCode = result.missing.length || problems.length ? 1 : 0;
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) main().catch((err) => { console.error(err); process.exitCode = 1; });
