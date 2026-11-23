// Run against the invented fixtures/demo ledger only, with Chromium's CDP on 9227.
// Screenshots remain in ignored target/. No browser dependencies are needed.
import assert from 'node:assert/strict';
import { writeFile } from 'node:fs/promises';
// A fresh tab gives history assertions a stable starting point on repeated runs.
const debuggerUrl = 'http://127.0.0.1:9227';
const target = await (await fetch(debuggerUrl + '/json/new?about:blank', {method: 'PUT'})).json();
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; });
let id = 0;
const pending = new Map(), errors = [];
ws.onmessage = event => {
  const message = JSON.parse(event.data);
  if (message.id) { const p = pending.get(message.id); if (!p) return; pending.delete(message.id); message.error ? p.reject(new Error(message.error.message)) : p.resolve(message.result); }
  if (message.method === 'Runtime.exceptionThrown') errors.push(message.params.exceptionDetails.text);
  if (message.method === 'Log.entryAdded' && message.params.entry.level === 'error') errors.push(message.params.entry.text);
};
function call(method, params = {}) { const request = ++id; return new Promise((resolve, reject) => { pending.set(request, {resolve, reject}); ws.send(JSON.stringify({id:request, method, params})); }); }
async function js(expression) { const r = await call('Runtime.evaluate', {expression, returnByValue:true, awaitPromise:true}); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text); return r.result.value; }
async function until(expression) { const deadline = Date.now()+10000; while (Date.now()<deadline) { if (await js(expression)) return; await new Promise(r=>setTimeout(r,100)); } throw new Error(`Timed out: ${expression}`); }
async function shot(name) { const r = await call('Page.captureScreenshot', {format:'png'}); await writeFile(`target/${name}.png`, Buffer.from(r.data,'base64')); }
async function key(key, code, virtualKey) {
  await call('Input.dispatchKeyEvent',{type:'keyDown',key,code,windowsVirtualKeyCode:virtualKey,...(key==='Enter'?{text:'\r'}:{})});
  await call('Input.dispatchKeyEvent',{type:'keyUp',key,code,windowsVirtualKeyCode:virtualKey});
}
async function verifyBrowser() {
  await call('Page.enable'); await call('Runtime.enable'); await call('Log.clear'); await call('Log.enable');
  await call('Page.bringToFront'); await call('Emulation.setFocusEmulationEnabled',{enabled:true});
  await call('Emulation.setDeviceMetricsOverride',{width:1440,height:1080,deviceScaleFactor:1,mobile:false});
  await call('Page.navigate',{url:'http://127.0.0.1:3017/?as_of=2025-09-30&from=2025-01-01'});
  await until('document.getElementById("balance-units")?.textContent.includes("USD")');
  assert.equal(await js('document.getElementById("ledger-title").textContent'), 'Juniper Studio');
  assert.equal(await js('state.report.periods.length'), 0);
  assert.equal(await js('document.querySelectorAll("#worth-chart svg, #income-chart svg").length'), 0);
  assert.equal(await js('performance.getEntriesByType("resource").some(r=>r.name.endsWith("/api/uploads"))'), false);
  const initialHistoryLength = await js('history.length');
  await js('document.querySelector("[data-view=net-worth]").click()');
  await until('state.view === "net-worth" && !document.getElementById("net-worth").hasAttribute("aria-busy")');
  await js('document.querySelector("[data-view=journal]").click()');
  await until('state.view === "journal" && !document.getElementById("journal").hasAttribute("aria-busy")');
  await js('document.querySelector("[data-view=journal]").click()');
  assert.equal(await js('history.length'), initialHistoryLength + 2);
  for (const [direction, view] of [['back','net-worth'], ['back','balance-sheet'], ['forward','net-worth'], ['forward','journal']]) {
    await js('history.' + direction + '()');
    await until('state.view === ' + JSON.stringify(view) + ' && !document.getElementById(' + JSON.stringify(view) + ').hasAttribute("aria-busy")');
    assert.equal(await js('location.hash'), '#' + view);
    assert.equal(await js('document.querySelector(".tab.active").dataset.view'), view);
    assert.equal(await js('document.getElementById(state.view).hidden'), false);
  }
  await js('document.querySelector(".brand").click()');
  await until('state.view === "balance-sheet" && !document.getElementById("balance-sheet").hasAttribute("aria-busy")');
  assert.equal(await js('history.length'), initialHistoryLength + 3);
  await js('history.back()');
  await until('state.view === "journal"');
  await js('history.forward()');
  await until('state.view === "balance-sheet"');
  await js('globalThis.historyReloadProbe = true');
  await call('Page.reload');
  await until('!globalThis.historyReloadProbe && document.getElementById("balance-units")?.textContent.includes("USD")');
  assert.equal(await js('history.length'), initialHistoryLength + 3);

  assert.equal(await js('document.querySelector(".metrics") === null && !document.getElementById("balance-sheet").hidden'), true);
  assert.equal(await js('money("123456789012345678901.125", "USD")'), '123,456,789,012,345,678,901.13 USD');
  assert.equal(await js('money("1E+5", "USD")'), '100,000.00 USD');
  assert.equal(await js('money("-1234.565", "USD")'), '(1,234.57) USD');
  assert.equal(await js('document.getElementById("balance-units").textContent'), 'Amounts in USD');
  assert.equal(await js('document.getElementById("net-worth-value").textContent'), '11,877.90');
  assert.equal(await js('document.getElementById("display-scale")'), null);
  assert.equal(await js('document.getElementById("as-of").checkVisibility()'), false);
  await js('document.querySelector("#view-options > summary").focus()');
  await key('Enter','Enter',13);
  assert.equal(await js('document.getElementById("as-of").checkVisibility()'), true);
  await key('Enter','Enter',13);
  assert.equal(await js('document.getElementById("as-of").checkVisibility()'), false);
  assert.equal(await js('document.querySelector("#asset-rows .misc-row .collapse").getAttribute("aria-expanded")'), 'false');
  const unscaled = await js('state.report.balance_sheet.assets.total.amount');
  await js('document.querySelector("#asset-rows .misc-row .account-link").focus()');
  await key('Enter','Enter',13);
  assert.equal(await js('document.querySelector("#asset-rows .misc-row .collapse").getAttribute("aria-expanded")'), 'true');
  assert.equal(await js('[...document.querySelectorAll("#asset-rows .account-link")].some(e=>e.textContent==="PettyCash" && e.getClientRects().length)'), true);
  assert.equal(await js('state.report.balance_sheet.assets.total.amount'), unscaled);
  await js('document.querySelector("#asset-rows .misc-row .account-link").click()');
  assert.equal(await js('document.getElementById("assets-total").textContent === money(state.report.balance_sheet.assets.total.amount, "")'), true);
  await shot('balance-sheet');
  await js('document.querySelector("[data-view=net-worth]").click()');
  await until('!document.getElementById("net-worth").hidden && document.querySelectorAll("#worth-periods tr").length === 9 && !document.getElementById("net-worth").hasAttribute("aria-busy")');
  assert.equal(await js('!document.getElementById("worth-chart").innerHTML.includes("NaN")'), true);
  await js('document.querySelector("#worth-chart svg").focus()');
  await key('Home','Home',36);
  assert.equal(await js('state.selected'), '2025-01');
  await key('End','End',35);
  assert.equal(await js('state.selected'), '2025-09');
  await shot('net-worth-history');
  await js('document.querySelector("[data-view=income]").click()');
  await until('!document.getElementById("income").hidden && !document.getElementById("income").hasAttribute("aria-busy")');
  await js('document.querySelector("#view-options > summary").click()');
  await js('document.querySelector("[data-interval=quarter]").click()');
  await until('document.querySelectorAll("#pnl-periods [data-period-index]").length === 3 && !document.getElementById("income").hasAttribute("aria-busy")');
  assert.equal(await js('Number(state.report.periods[2].net_income.amount) < 0'), true);
  assert.equal(await js('document.querySelector("#pnl-body [data-total=net] td:last-child").textContent.startsWith("(")'), true);
  assert.equal(await js('document.querySelector("#pnl-body .misc-row .collapse").getAttribute("aria-expanded")'), 'false');
  assert.deepEqual(await js('[...document.querySelectorAll("#pnl-periods .period-heading")].map(e=>e.textContent)'), ['2025 Q1','2025 Q2','2025 Q3']);
  assert.equal(await js('[...document.querySelectorAll("#pnl-body [data-total=net] td")].every((cell,i)=>cell.textContent===valueText(state.report.periods[i].net_income))'), true);
  await js('document.querySelector("#pnl-body .misc-row .account-link").focus()');
  await key('Enter','Enter',13);
  assert.equal(await js(`document.querySelector('#pnl-body [data-account="Expenses:Postage"]').hidden`), false);
  assert.equal(await js(`document.querySelector('#pnl-body [data-account="Expenses:Postage"]').children.length`), 4);
  await key('Enter','Enter',13);
  await shot('quarterly-income');
  await js('document.getElementById("income-trends").open = true');
  await shot('income-comparison');
  await js('document.querySelector("#pnl-periods .period-heading").click()');
  assert.equal(await js('state.selected'), '2025 Q1');
  assert.equal(await js('document.querySelector("#pnl-periods .period-heading").getAttribute("aria-pressed")'), 'true');
  await js('document.querySelector("[data-interval=month]").click()');
  await until('document.querySelectorAll("#pnl-periods [data-period-index]").length === 9 && !document.getElementById("income").hasAttribute("aria-busy")');
  await js('document.getElementById("income-trends").open = false');
  assert.equal(await js('document.getElementById("income-units").textContent'), 'Amounts in USD');
  assert.equal(await js('document.querySelector("#pnl-body [data-total=expenses] td:last-child").textContent'), '631.90');
  assert.equal(await js(`document.querySelector('#pnl-body [data-account="Income:Investments"] td:nth-child(3)').textContent`), '0.00');
  assert.equal(await js('[...document.querySelectorAll("#pnl-body [data-total=net] td")].every((cell,i)=>cell.textContent===valueText(state.report.periods[i].net_income))'), true);
  await shot('monthly-income');
  await js(`document.querySelector('#pnl-body [data-account="Income:Projects"] td[data-period-index="2"] button').click()`);
  await until('!document.getElementById("journal").hidden && !document.getElementById("journal").hasAttribute("aria-busy")');
  assert.equal(await js('document.getElementById("account").value'), 'Income:Projects');
  assert.equal(await js('document.getElementById("journal-from").value'), '2025-03-01');
  assert.equal(await js('document.getElementById("journal-through").value'), '2025-03-31');
  assert.equal(await js('document.getElementById("search").checkVisibility()'), false);
  assert.equal(await js('document.getElementById("journal-filter-summary").textContent.includes("Income:Projects")'), true);
  await js('document.querySelector("#journal-options > summary").focus()');
  await key('Enter','Enter',13);
  assert.equal(await js('document.getElementById("search").checkVisibility()'), true);
  await key('Enter','Enter',13);
  await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
  await js('document.querySelector("[data-view=balance-sheet]").click()');
  await until('!document.getElementById("balance-sheet").hasAttribute("aria-busy")');
  assert.equal(await js('document.documentElement.scrollWidth <= window.innerWidth'), true);
  assert.equal(await js('getComputedStyle(document.querySelector(".tab")).writingMode'), 'horizontal-tb');
  assert.equal(await js('document.querySelector(".navigation").getBoundingClientRect().bottom <= document.querySelector("main").getBoundingClientRect().top + 1'), true);
  assert.equal(await js('[...document.querySelectorAll(".tab")].every(tab => tab.getBoundingClientRect().width >= 44)'), true);
  assert.equal(await js('getComputedStyle(document.querySelector(".navigation")).position'), 'static');
  await js('window.scrollTo(0, 220)');
  assert.equal(await js('document.querySelector(".navigation").getBoundingClientRect().bottom < 0'), true);
  await js('window.scrollTo(0, 0)');
  await shot('balance-sheet-mobile');
  await js('document.querySelector("[data-view=income]").click()');
  await until('!document.getElementById("income").hasAttribute("aria-busy")');
  assert.equal(await js('document.documentElement.scrollWidth <= window.innerWidth'), true);
  assert.equal(await js('document.getElementById("pnl-scroll").scrollWidth > document.getElementById("pnl-scroll").clientWidth'), true);
  const stickyLeft = await js('document.querySelector("#pnl-periods th").getBoundingClientRect().left');
  await js('document.getElementById("pnl-scroll").scrollLeft=0');
  assert.equal(await js('document.querySelector("#pnl-periods th").getBoundingClientRect().left'), stickyLeft);
  await shot('income-mobile');
  await js('document.getElementById("as-of").value="2025-09-15"; document.getElementById("as-of").dispatchEvent(new Event("change"))');
  await until('state.report.as_of === "2025-09-15" && !document.getElementById("income").hasAttribute("aria-busy")');
  assert.equal(await js('document.querySelector("#pnl-periods th:last-child .partial").textContent'), 'Partial');
  await call('Emulation.setDeviceMetricsOverride',{width:320,height:690,deviceScaleFactor:1,mobile:true});
  for (const view of ['journal','documents','diagnostics','income','net-worth','balance-sheet']) {
    await js('document.querySelector("[data-view=' + view + ']").click()');
    await until('!document.querySelector(".view[aria-busy]")');
    assert.equal(await js('document.documentElement.scrollWidth <= innerWidth'), true);
    assert.equal(await js('[...document.querySelectorAll(".tab")].every(b=>{const r=b.getBoundingClientRect();return r.left>=0 && r.right<=innerWidth && r.height>=44;})'), true);
  }
  await js('document.querySelector(".skip-link").focus()');
  await key('Enter','Enter',13);
  assert.equal(await js('document.activeElement.id'), 'main-content');
  assert.equal(await js('location.hash'), '#balance-sheet');
  assert.deepEqual(errors, []);
  console.log(JSON.stringify({balance_sheet:true, net_worth_chart:true, monthly_comparison:true, quarterly_comparison:true, partial_period:true, accounting_negatives:true, full_currency_amounts:true, misc_disclosure:true, keyboard_controls:true, tab_history:true, period_drilldown:true, mobile_sticky_column:true, browser_errors:errors.length}));
}

async function measureMobileLoad() {
  await call('Page.enable');
  await call('Network.enable');
  await call('Network.setCacheDisabled', {cacheDisabled: true});
  await call('Emulation.setDeviceMetricsOverride', {width: 390, height: 844, deviceScaleFactor: 1, mobile: true});
  await call('Emulation.setCPUThrottlingRate', {rate: 4});
  await call('Network.emulateNetworkConditions', {
    offline: false, latency: 80, downloadThroughput: 200000, uploadThroughput: 100000,
  });
  const {identifier} = await call('Page.addScriptToEvaluateOnNewDocument', {source: `
    const probe = new MutationObserver(() => {
      if (document.getElementById('balance-units')?.textContent.includes('USD')) {
        probe.disconnect();
        requestAnimationFrame(() => requestAnimationFrame(() => { window.balanceReady = performance.now(); }));
      }
    });
    probe.observe(document, {subtree: true, childList: true});
  `});
  const samples = [];
  try {
    for (let i = 0; i < 6; i++) {
      await call('Page.navigate', {url: 'about:blank'});
      await until("location.href === 'about:blank'");
      await call('Page.navigate', {url: 'http://127.0.0.1:3017/?as_of=2025-09-30&from=2025-01-01'});
      await until('window.balanceReady');
      assert.ok(await js('document.getElementById("ledger-title").textContent === "Juniper Studio"'));
      if (i === 0) continue;
      samples.push(await js(`({
        ready_ms: balanceReady,
        encoded_body_bytes: [...performance.getEntriesByType('navigation'), ...performance.getEntriesByType('resource')]
          .reduce((n, entry) => n + entry.encodedBodySize, 0),
        report_requests: performance.getEntriesByType('resource').filter(r => r.name.includes('/api/reports')).length
      })`));
    }
    console.log(JSON.stringify(samples));
  } finally {
    await call('Page.removeScriptToEvaluateOnNewDocument', {identifier});
    await call('Network.emulateNetworkConditions', {offline: false, latency: 0, downloadThroughput: -1, uploadThroughput: -1});
    await call('Network.setCacheDisabled', {cacheDisabled: false});
    await call('Emulation.setCPUThrottlingRate', {rate: 1});
  }
}

try {
  if (process.argv.includes('--measure-load')) await measureMobileLoad();
  else await verifyBrowser();
} finally {
  ws.close();
  await fetch(debuggerUrl + '/json/close/' + target.id);
}
