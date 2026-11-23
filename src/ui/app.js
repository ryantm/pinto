'use strict';
const $ = id => document.getElementById(id);
const views = ['balance-sheet', 'net-worth', 'income', 'journal', 'diagnostics', 'documents'];
const descriptions = {
  'balance-sheet': ['Balance sheet', 'What you own, what you owe, and the difference.'],
  'net-worth': ['Net worth', 'Follow the value of your assets and liabilities over time.'],
  income: ['Profit & loss', 'Income, expenses, and the operating result.'],
  journal: ['Journal', 'Explore the entries behind your reports.'],
  documents: ['Documents', 'Save a photo or file to your document inbox.'],
  diagnostics: ['Ledger issues', 'Validation details from the current files.'],
};
function viewFromLocation() {
  const name = location.hash.slice(1);
  return views.includes(name) ? name : 'balance-sheet';
}
const initial = new URLSearchParams(location.search);
const state = { view: viewFromLocation(), interval: 'month', report: null, selected: null, offset: 0, limit: 50, next: null, request: 0, controller: null, revision: null, collapsed: new Set(), initialized: new Set(), account: '' };
function node(tag, text, className) { const e = document.createElement(tag); if (text !== undefined) e.textContent = text; if (className) e.className = className; return e; }
function localDate(d) { return `${d.getFullYear()}-${String(d.getMonth()+1).padStart(2,'0')}-${String(d.getDate()).padStart(2,'0')}`; }
function money(value, currency = state.report?.currency || '') {
  return PintoStatement.format(value, currency);
}
function valueText(value, withCurrency = false) { return money(value?.amount, withCurrency ? state.report?.currency : ''); }
function displayValue(id, value) {
  const element = $(id);
  element.textContent = valueText(value);
  element.title = money(value.amount);
  element.setAttribute('aria-label', money(value.amount));
  signed(element, value.amount);
}
function amount(a) { return a && a.number !== null ? `${a.number} ${a.currency || ''}` : 'Inferred'; }
function signed(e, value) { e.classList.toggle('negative', value !== null && String(value).startsWith('-')); e.classList.toggle('incomplete', value === null); }
const compactNavigation = matchMedia('(max-width:760px)');
function revealPageTab() {
  if (!compactNavigation.matches) return;
  const navigation = document.querySelector('.navigation');
  const active = navigation.querySelector('.tab.active');
  const tab = active.getBoundingClientRect(), strip = navigation.getBoundingClientRect();
  if (tab.left < strip.left) navigation.scrollLeft += tab.left - strip.left;
  else if (tab.right > strip.right) navigation.scrollLeft += tab.right - strip.right;
}
compactNavigation.addEventListener('change', revealPageTab);
function showView(name, fetchData = true, replaceHistory = false) {
  if (!views.includes(name)) return;
  state.view = name;
  for (const v of views) $(v).hidden = v !== name;
  document.querySelectorAll('.tab').forEach(b => { const active = b.dataset.view === name; b.classList.toggle('active', active); b.setAttribute('aria-pressed', String(active)); });

  $('page-title').textContent = descriptions[name][0]; $('page-description').textContent = descriptions[name][1];
  document.querySelector('.page-heading').classList.toggle('sr-only', ['balance-sheet','income','journal','documents'].includes(name));
  const financial = !['journal','diagnostics','documents'].includes(name);
  $('view-options').hidden = !financial;
  $('report-controls').hidden = !financial; $('valuation-note').hidden = !financial;
  $('basis-control').hidden = name === 'income';
  $('group-control').hidden = name === 'net-worth';
  document.querySelectorAll('.history-control').forEach(e => { e.hidden = !['net-worth','income'].includes(name); });
  document.title = `Pinto · ${descriptions[name][0]}`;
  if (location.hash !== `#${name}`) {
    if (replaceHistory) history.replaceState(null, '', `#${name}`);
    else history.pushState(null, '', `#${name}`);
  }
  if (fetchData) {
    refresh();
    if (name === 'documents') loadUploadSettings();
  }
  revealPageTab();
  window.scrollTo({top: 0, behavior: 'instant'});
}
function syncLabel(revision) {
  if (state.revision !== revision) { $('updated').textContent = `Updated ${new Date().toLocaleTimeString()}`; state.revision = revision; }
}
function goAccount(account, period = null) {
  state.account = account; state.offset = 0;
  $('journal-from').value = period?.start || '';
  $('journal-through').value = period?.end || $('as-of').value;
  $('search').value = ''; $('kind').value = 'transaction';
  showView('journal');
}
function renderRows(id, section, period = null) {
  const model = PintoStatement.group(section, $('group-small').checked);
  let sequence = 0;
  function render(item, depth) {
    const key = `${id}|${item.key || item.account}`;
    const children = item.children.length > 0;
    if (children && !state.initialized.has(key)) {
      if (item.misc || depth >= 1) state.collapsed.add(key);
      state.initialized.add(key);
    }
    const branch = node('div', undefined, 'account-branch');
    const row = node('div', undefined, `account-row depth-${Math.min(depth,5)}${children ? ' group' : ''}${item.misc ? ' misc-row' : ''}`);
    if (item.account) row.dataset.account = item.account;
    const content = node('div', undefined, 'branch-children'); content.id = `${id}-branch-${++sequence}`;
    content.hidden = state.collapsed.has(key);
    let toggle;
    const populateChildren = () => {
      if (!content.hasChildNodes()) content.append(...item.children.map(child => render(child, depth + 1)));
    };
    const toggleGroup = () => {
      content.hidden = !content.hidden;
      if (!content.hidden) populateChildren();
      if (content.hidden) state.collapsed.add(key); else state.collapsed.delete(key);
      toggle.textContent = content.hidden ? '▸' : '▾';
      toggle.setAttribute('aria-expanded', String(!content.hidden));
      toggle.setAttribute('aria-label', `${content.hidden ? 'Expand' : 'Collapse'} ${item.label}`);
      if (item.misc) link.setAttribute('aria-expanded', String(!content.hidden));
    };
    if (children) {
      toggle = node('button', content.hidden ? '▸' : '▾', 'collapse');
      toggle.setAttribute('aria-label', `${content.hidden ? 'Expand' : 'Collapse'} ${item.label}`);
      toggle.setAttribute('aria-expanded', String(!content.hidden));
      toggle.setAttribute('aria-controls', content.id); toggle.onclick = toggleGroup; row.append(toggle);
    } else row.append(node('span', '', 'collapse-space'));
    const link = node('button', item.label, 'account-link');
    if (item.misc) {
      link.append(node('span', `${item.children.length} items`, 'row-note'));
      link.setAttribute('aria-expanded', String(!content.hidden)); link.setAttribute('aria-controls', content.id); link.onclick = toggleGroup;
    } else { link.title = item.account; link.onclick = () => goAccount(item.account, period); }
    const value = node('span', valueText(item.value), 'amount'); signed(value, item.value.amount);
    const notes = [money(item.value.amount)];
    if (item.value.amount === null) notes.push(`Missing conversion: ${Object.keys(item.value.unpriced).join(', ')}. Known portion: ${money(item.value.known)}`);
    if (item.value.cost_fallback.length) notes.push(`Cost used for ${item.value.cost_fallback.join(', ')}; no market price is available.`);
    value.title = notes.join(' · '); value.setAttribute('aria-label', notes.join(' · '));
    row.append(link, value); branch.append(row);
    if (children) {
      if (!content.hidden) populateChildren();
      branch.append(content);
    }
    return branch;
  }
  $(id).replaceChildren(...(model.roots.length ? model.roots.map(item => render(item, 0)) : [node('div', 'No balance in this period.', 'empty')]));
  return model.groups;
}
function statementFootnote(id, groups) {
  $(id).textContent = `Amounts shown in full, rounded to two decimal places; totals use unrounded values. Parentheses indicate negative amounts.${groups ? ' Misc groups small items below 1% of gross section value, up to 5% per group. Expand to see every account.' : ''}`;
}
function renderIncomeComparison(report) {
  const periods = report.periods, header = node('th','Account'); header.scope = 'col';
  $('breakdown-title').textContent = `${report.from} – ${report.as_of}`;
  $('income-period-count').textContent = `${periods.length} ${report.interval === 'month' ? 'months' : 'quarters'} · oldest to newest`;
  $('pnl-periods').replaceChildren(header,...periods.map((period,index) => {
    const cell = node('th'), button = node('button',period.label,'period-heading');
    cell.scope = 'col'; cell.dataset.periodIndex = index;
    button.title = `${period.start} – ${period.end}`; button.onclick = () => selectPeriod(index);
    cell.append(button); if (period.partial) cell.append(node('span','Partial','partial'));
    return cell;
  }));
  const rows = [], branches = [];
  let sequence = 0, groups = 0;
  function amountCell(value, index, account = null) {
    const cell = node('td'); cell.dataset.periodIndex = index;
    const amount = node(account ? 'button' : 'span',valueText(value),`amount${account ? ' amount-link' : ''}`);
    signed(amount,value.amount);
    const notes = [`${periods[index].label}: ${money(value.amount)}`];
    if (value.amount === null) notes.push(`Missing conversion: ${Object.keys(value.unpriced).join(', ')}. Known portion: ${money(value.known)}`);
    if (value.cost_fallback.length) notes.push(`Cost used for ${value.cost_fallback.join(', ')}`);
    amount.title = notes.join(' · '); amount.setAttribute('aria-label',`${account ? `${account} · ` : ''}${notes.join(' · ')}`);
    if (account) amount.onclick = () => goAccount(account,periods[index]);
    cell.append(amount); return cell;
  }
  function updateBranches() {
    for (const branch of branches) {
      branch.row.hidden = branch.parents.some(key => state.collapsed.has(key));
      if (!branch.toggle) continue;
      const open = !state.collapsed.has(branch.key);
      branch.toggle.textContent = open ? '▾' : '▸';
      branch.toggle.setAttribute('aria-expanded',String(open));
      branch.toggle.setAttribute('aria-label',`${open ? 'Collapse' : 'Expand'} ${branch.item.label}`);
      if (branch.item.misc) branch.link.setAttribute('aria-expanded',String(open));
    }
  }
  function accountRow(item, section, depth, parents) {
    const key = `comparison|${section}|${item.key}`, children = item.children.length > 0;
    if (children && !state.initialized.has(key)) {
      if (item.misc || depth >= 1) state.collapsed.add(key);
      state.initialized.add(key);
    }
    const row = node('tr',undefined,`comparison-account${children ? ' group' : ''}${item.misc ? ' misc-row' : ''}`);
    row.id = `pnl-row-${++sequence}`;
    if (item.account) row.dataset.account = item.account;
    const label = node('th'), inner = node('div',undefined,`comparison-label depth-${Math.min(depth,5)}`); label.scope = 'row';
    const branch = {row,key,parents,item}; branches.push(branch);
    const toggle = () => { if (state.collapsed.has(key)) state.collapsed.delete(key); else state.collapsed.add(key); updateBranches(); };
    if (children) { branch.toggle = node('button','','collapse'); branch.toggle.onclick = toggle; inner.append(branch.toggle); }
    else inner.append(node('span','','collapse-space'));
    branch.link = node('button',item.label,'account-link');
    if (item.misc) { branch.link.append(node('span',`${item.children.length} items`,'row-note')); branch.link.onclick = toggle; }
    else { branch.link.title = item.account; branch.link.onclick = () => goAccount(item.account,{start:report.from,end:report.as_of}); }
    inner.append(branch.link); label.append(inner); row.append(label,...item.values.map((value,index) => amountCell(value,index,item.account)));
    rows.push(row);
    const childIds = item.children.map(child => accountRow(child,section,depth+1,[...parents,key]));
    if (children) {
      branch.toggle.setAttribute('aria-controls',childIds.join(' '));
      if (item.misc) branch.link.setAttribute('aria-controls',childIds.join(' '));
    }
    return row.id;
  }
  for (const [section,title] of [['income','Income'],['expenses','Expenses']]) {
    const heading = node('tr',undefined,'comparison-section'), label = node('th',title); label.scope = 'row';
    const filler = node('td'); filler.colSpan = periods.length; heading.append(label,filler); rows.push(heading);
    const model = PintoStatement.comparison(periods.map(period => period[section]),$('group-small').checked);
    groups += model.groups; model.roots.forEach(item => accountRow(item,section,0,[]));
    const total = node('tr',undefined,'comparison-total'); total.dataset.total = section;
    const totalLabel = node('th',`Total ${title.toLowerCase()}`); totalLabel.scope = 'row';
    total.append(totalLabel,...periods.map((period,index) => amountCell(period[section].total,index))); rows.push(total);
  }
  const result = node('tr',undefined,'comparison-result'); result.dataset.total = 'net';
  const label = node('th','Net income / (loss)'); label.scope = 'row';
  result.append(label,...periods.map((period,index) => amountCell(period.net_income,index))); rows.push(result);
  $('pnl-body').replaceChildren(...rows); updateBranches();
  statementFootnote('income-footnote',groups);
  if (groups) $('income-footnote').append(' Misc contains the same accounts in every column; an account must be small in every period to be grouped.');
}
function reportNotes(report) {
  const sheet = report.balance_sheet;
  const values = state.view === 'income' ? report.periods.flatMap(p => [p.income.total,p.expenses.total]) : [sheet.assets.total,sheet.liabilities.total, ...report.periods.map(p => p.net_worth)];
  const missing = [...new Set(values.flatMap(v => Object.keys(v.unpriced)))];
  const fallback = [...new Set(values.flatMap(v => v.cost_fallback))];
  const notes = [];
  if (missing.length) notes.push(`Some values cannot be converted to ${report.currency}: ${missing.join(', ')}. Incomplete totals are marked “Unpriced” and are omitted from the chart.`);
  if (fallback.length) notes.push(`Using cost for ${fallback.join(', ')} where a market price is unavailable.`);
  $('valuation-note').textContent = notes.join(' '); $('valuation-note').hidden = !notes.length;
}
function renderReport(report) {
  state.report = report;
  $('ledger-title').textContent = report.title; syncLabel(report.revision);
  $('invalid-banner').hidden = true; $('issue-count').hidden = true;
  const options = report.currencies.map(c => { const o = node('option',c); o.value=c; return o; });
  $('currency').replaceChildren(...options); $('currency').value = report.currency;
  $('as-of').value = report.as_of; $('from').value = report.from;
  document.querySelectorAll('.statement .document-entity').forEach(element => { element.textContent = report.title; });
  const sheet = report.balance_sheet;
  if (state.view === 'balance-sheet') {
    $('balance-units').textContent = `Amounts in ${report.currency}`;
    displayValue('net-worth-value', sheet.net_worth);
    displayValue('assets-total', sheet.assets.total);
    displayValue('liabilities-total', sheet.liabilities.total);
    $('balance-equation').textContent = `As at ${report.as_of}`;
    $('balance-basis').textContent = report.basis === 'market' ? 'Market value' : 'At cost';
    const groups = renderRows('asset-rows', sheet.assets) + renderRows('liability-rows', sheet.liabilities);
    statementFootnote('balance-footnote', groups);
  } else {
    let selected = report.periods.findIndex(p => p.label === state.selected);
    if (selected < 0) selected = report.periods.length - 1;
    if (state.view === 'income') {
      $('income-units').textContent = `Amounts in ${report.currency}`;
      $('income-chart-title').textContent = `${report.interval === 'month' ? 'Monthly' : 'Quarterly'} income & loss`;
      renderIncomeComparison(report);
      if ($('income-trends').open) drawChart('income-chart', report.periods, true, selected);
    } else {
      $('history-units').textContent = `Period-end values · ${report.currency}`;
      displayValue('history-current', sheet.net_worth);
      renderPeriodTables(report);
      drawChart('worth-chart', report.periods, false, selected);
    }
    selectPeriod(selected);
  }
  reportNotes(report);
  $(state.view).hidden = false;
}
$('income-trends').addEventListener('toggle', () => {
  if (state.view === 'income' && $('income-trends').open && state.report?.periods.length) {
    const selected = state.report.periods.findIndex(p => p.label === state.selected);
    drawChart('income-chart', state.report.periods, true, Math.max(0, selected));
  }
});
function renderPeriodTables(report) {
  const worth = [];
  report.periods.forEach(p => {
    const w = node('tr'); w.append(node('td',p.end));
    for (const v of [p.assets,p.liabilities,p.net_worth]) { const cell=node('td',valueText(v)); cell.title=money(v.amount); signed(cell,v.amount); w.append(cell); }
    worth.unshift(w);
  });
  $('worth-periods').replaceChildren(...worth);
  $('worth-periods').closest('table').querySelector('caption').textContent = `Net worth by period · ${report.currency}`;
}
function selectPeriod(index) {
  const period = state.report.periods[index]; if (!period) return;
  state.selected = period.label;
  if (state.view === 'income') {
    $('pnl-table').querySelectorAll('[data-period-index]').forEach(cell => {
      const selected = Number(cell.dataset.periodIndex) === index;
      cell.classList.toggle('selected-period',selected);
      cell.querySelector('.period-heading')?.setAttribute('aria-pressed',String(selected));
    });
    requestAnimationFrame(() => {
      if (state.view !== 'income') return;
      const viewport = $('pnl-scroll'), cell = $('pnl-periods').children[index+1]; if (!cell) return;
      const bounds = viewport.getBoundingClientRect(), target = cell.getBoundingClientRect();
      const left = bounds.left + $('pnl-periods').firstElementChild.getBoundingClientRect().width;
      if (target.left < left) viewport.scrollLeft += target.left - left;
      else if (target.right > bounds.right) viewport.scrollLeft += target.right - bounds.right;
    });
  }
  if (state.view === 'net-worth') $('worth-chart').selectPoint?.(index);
  if (state.view === 'income' && $('income-trends').open) $('income-chart').selectPoint?.(index);
}
function svgNode(tag, attrs = {}, text) { const e=document.createElementNS('http://www.w3.org/2000/svg',tag); for (const [k,v] of Object.entries(attrs)) e.setAttribute(k,String(v)); if (text !== undefined) e.textContent=text; return e; }
function chartWidth(container) {
  return Math.max(260, Math.min(1120, container.clientWidth));
}
const chartResize = new ResizeObserver(entries => {
  for (const {target} of entries) {
    const svg = target.firstElementChild;
    if (!target.clientWidth || !svg || !state.report?.periods.length || state.controller) continue;
    if (chartWidth(target) !== svg.viewBox.baseVal.width) {
      const selected = state.report.periods.findIndex(p => p.label === state.selected);
      drawChart(target.id, state.report.periods, target.id === 'income-chart', Math.max(0, selected));
    }
  }
});
for (const id of ['worth-chart', 'income-chart']) chartResize.observe($(id));
function drawChart(id, periods, isIncome, initialIndex) {
  const container = $(id), width = chartWidth(container);
  const height = width < 500 ? 230 : 290, right=30, top=20, bottom=42, plotHeight=height-top-bottom;
  const values=periods.flatMap(p=>isIncome?[p.income.total.amount,p.expenses.total.amount]:[p.net_worth.amount]).filter(v=>v!==null).map(Number).filter(Number.isFinite);
  const min=Math.min(0,...values), max=Math.max(0,...values), spread=max-min || 1;
  const lo=min < 0 ? min-spread*.08 : 0, hi=max+spread*.12;
  const ticks=Array.from({length:5},(_,i)=>lo+(hi-lo)*i/4);
  const labels=ticks.map(value=>money(String(value),''));
  const left = Math.max(60, ...labels.map(label => label.length*7+16));
  const plotWidth = Math.max(1, width-left-right);
  const y=v=>top+(hi-v)/(hi-lo)*plotHeight;
  const step=plotWidth/Math.max(1,periods.length), x=i=>left+step*(i+.5);
  const svg=svgNode('svg',{viewBox:`0 0 ${width} ${height}`,role:'img',tabindex:0,'aria-label':`${isIncome?'Income and expenses':'Net worth'} in ${state.report.currency}. Use arrow keys to explore periods; values are also in the table below.`});
  for (let i=0;i<=4;i++) {
    const axisY=y(ticks[i]);
    svg.append(svgNode('line',{x1:left,x2:width-right,y1:axisY,y2:axisY,class:'grid'}));
    svg.append(svgNode('text',{x:left-12,y:axisY+4,'text-anchor':'end'},labels[i]));
  }
  svg.append(svgNode('line',{x1:left,x2:width-right,y1:y(0),y2:y(0),class:'zero'}));
  if (isIncome) {
    periods.forEach((p,i)=>[p.income.total,p.expenses.total].forEach((v,j)=>{
      if(v.amount===null || !Number.isFinite(Number(v.amount))) return;
      const value=Number(v.amount), barWidth=Math.max(.5,Math.min(34,step*.3));
      const bar=svgNode('rect',{x:x(i)+(j===0?-barWidth-2:2),y:Math.min(y(value),y(0)),width:barWidth,height:Math.max(.5,Math.abs(y(value)-y(0))),rx:2,class:j===0?'income-bar':'expense-bar'});
      bar.append(svgNode('title',{},`${p.label}: ${j===0?'Income':'Expenses'} ${money(v.amount)}`)); svg.append(bar);
    }));
  } else {
    let segment=[];
    function flush() {
      if (!segment.length) return;
      const points=segment.map(([px,py])=>`${px},${py}`).join(' ');
      svg.append(svgNode('polygon',{points:`${segment[0][0]},${y(0)} ${points} ${segment.at(-1)[0]},${y(0)}`,class:'area'}));
      svg.append(svgNode('polyline',{points,class:'worth-line'}));
      if(segment.length===1) svg.append(svgNode('circle',{cx:segment[0][0],cy:segment[0][1],r:3,class:'chart-dot'}));
      segment=[];
    }
    periods.forEach((p,i)=>{ if(p.net_worth.amount===null || !Number.isFinite(Number(p.net_worth.amount))) {flush();svg.append(svgNode('text',{x:x(i),y:height-bottom+16,'text-anchor':'middle',class:'missing-point'},'×'));} else segment.push([x(i),y(Number(p.net_worth.amount))]); }); flush();
  }
  const labelEvery=Math.max(1,Math.ceil(periods.length / Math.max(1, Math.min(8, Math.floor(plotWidth / 65)))));
  periods.forEach((p,i)=>{ if(i%labelEvery===0 || i===periods.length-1 && periods.length%labelEvery>1) svg.append(svgNode('text',{x:x(i),y:height-12,'text-anchor':'middle'},p.label)); });
  const marker=svgNode('line',{y1:top,y2:height-bottom,class:'marker'}); svg.append(marker);
  let current=initialIndex;
  function select(index) {
    current=index; const p=periods[index]; if(!p) return;
    marker.setAttribute('x1',x(index)); marker.setAttribute('x2',x(index));
    $(isIncome?'income-selection':'worth-selection').textContent=isIncome ? `${p.label}${p.partial?' (partial)':''} · Income ${valueText(p.income.total)} · Expenses ${valueText(p.expenses.total)} · Net ${valueText(p.net_income)} · ${state.report.currency}` : `${p.end} · Net worth ${valueText(p.net_worth)} · ${state.report.currency}`;
  }
  periods.forEach((p,i)=>{
    const hit=svgNode('rect',{x:left+step*i,y:top,width:step,height:plotHeight,class:'hover-region'});
    hit.append(svgNode('title',{},`${p.label} · ${isIncome?'Net income':'Net worth'} ${valueText(isIncome?p.net_income:p.net_worth,true)}`));
    hit.addEventListener('pointermove',()=>select(i)); hit.addEventListener('click',()=>selectPeriod(i)); svg.append(hit);
  });
  svg.addEventListener('keydown',event=>{if(['ArrowLeft','ArrowRight','Home','End'].includes(event.key)){event.preventDefault(); const index=event.key==='Home'?0:event.key==='End'?periods.length-1:Math.max(0,Math.min(periods.length-1,current+(event.key==='ArrowRight'?1:-1)));selectPeriod(index);}});
  container.replaceChildren(svg); container.selectPoint=select; select(initialIndex);
}
function renderEntry(e) {
  const rows = [];
  const heading = node('tr', undefined, 'journal-entry-heading');
  heading.dataset.id = e.id;
  const date = node('td', e.date, 'entry-date');
  const particulars = node('td'); particulars.colSpan = 3;
  const title = node('strong', e.narration || e.comment || e.name || e.account || e.kind, 'entry-title');
  if (e.tags.length) title.append(node('span', e.tags.map(t => '#' + t).join(' '), 'tags'));
  particulars.append(title);
  if (e.payee) particulars.append(node('span', e.payee, 'journal-payee'));
  if (e.flag && e.flag !== '*') particulars.append(node('span', e.flag, 'journal-flag'));
  heading.append(date, particulars); rows.push(heading);
  for (const p of e.postings || []) {
    const line = node('tr', undefined, 'journal-posting');
    const account = node('td');
    const link = node('button', p.account, 'journal-account'); link.onclick = () => goAccount(p.account); account.append(link);
    if (p.inferred) account.append(node('span', 'inferred', 'journal-annotation'));
    const annotations = [];
    if (p.cost) {
      const costs = [];
      if (p.cost.per !== null && p.cost.per !== undefined) costs.push(money(p.cost.per, p.cost.currency || '') + ' per unit');
      if (p.cost.total !== null && p.cost.total !== undefined) costs.push(money(p.cost.total, p.cost.currency || '') + ' total');
      if (p.cost.date) costs.push(p.cost.date);
      if (p.cost.label) costs.push(p.cost.label);
      annotations.push('Cost: ' + (costs.join(', ') || 'unspecified'));
    }
    if (p.price) annotations.push('Price: ' + amount(p.price.amount) + (p.price.total ? ' total' : ' per unit'));
    if (annotations.length) account.append(node('span', annotations.join(' · '), 'journal-posting-note'));
    const debit = node('td', '', 'journal-debit amount'), credit = node('td', '', 'journal-credit amount');
    if (p.units?.number !== null && p.units?.number !== undefined && p.units?.currency) {
      const number = String(p.units.number), negative = number.startsWith('-');
      const cell = negative ? credit : debit;
      cell.textContent = money(number.replace(/^[+-]/, ''), p.units.currency);
      cell.title = amount(p.units);
      if (negative) account.classList.add('credit-account');
    } else account.append(node('span', 'Unresolved amount', 'journal-unresolved'));
    line.append(node('td'), account, debit, credit); rows.push(line);
  }
  const notes = node('tr', undefined, 'journal-entry-notes');
  const cell = node('td'); cell.colSpan = 4;
  const details = node('details'); details.dataset.id = e.id;
  details.append(node('summary', 'Entry details'));
  details.addEventListener('toggle', function showDetails() {
    if (details.open) {
      details.append(node('pre', JSON.stringify(e, null, 2), 'entry-meta'));
      details.removeEventListener('toggle', showDetails);
    }
  });
  if (e.amount) cell.append(node('p', amount(e.amount), 'journal-directive-amount'));
  cell.append(details); notes.append(cell); rows.push(notes);
  return rows;
}
function renderLedger(data) {
  const s=data.summary,page=data.page;
  $('ledger-title').textContent=s.title;syncLabel(s.revision);$('invalid-banner').hidden=s.valid;
  $('issue-count').textContent=s.errors+s.warnings;$('issue-count').hidden=!(s.errors+s.warnings);
  if (state.view === 'diagnostics') {
    $('diagnostics-note').textContent=data.diagnostic_count?`Showing ${data.diagnostics.length} of ${data.diagnostic_count} issues. Full details are available from the API.`:'All checks passed for this snapshot.';
    $('diagnostic-list').replaceChildren(...data.diagnostics.map(d=>{const row=node('div',undefined,'diagnostic');row.append(node('strong',`${d.severity.toUpperCase()} · ${d.code}`),node('p',d.message),node('small',`${d.source.file}:${d.source.line}:${d.source.column}`));return row;}));
    return;
  }
  const options=[node('option','All accounts')];options[0].value='';
  const accounts=[...data.accounts];if(state.account&&!accounts.includes(state.account))accounts.unshift(state.account);
  for(const a of accounts){const o=node('option',a);o.value=a;options.push(o);}$('account').replaceChildren(...options);$('account').value=state.account;
  const open=new Set([...$('entry-list').querySelectorAll('details[open]')].map(e=>e.dataset.id));
  const rows=page.entries.flatMap(e=>{const rows=renderEntry(e);rows.at(-1).querySelector('details').open=open.has(e.id);return rows;});
  $('entry-list').replaceChildren(...(rows.length?rows:[(() => { const row=node('tr');const cell=node('td','No entries match these filters.','empty');cell.colSpan=4;row.append(cell);return row; })()]));
  state.next=page.next_offset;$('previous').disabled=page.offset===0;$('next').disabled=page.next_offset===null;
  $('page-info').textContent=`${page.total?page.offset+1:0}–${Math.min(page.offset+page.limit,page.total)} of ${page.total.toLocaleString()} entries`;
}
function describeJournalFilters() {
  const parts = [];
  if (state.account) parts.push(state.account);
  if ($('search').value) parts.push('“' + $('search').value + '”');
  const kind = $('kind').selectedOptions[0]?.textContent || 'All entries';
  parts.push(kind);
  if ($('journal-from').value) parts.push('from ' + $('journal-from').value);
  if ($('journal-through').value) parts.push('through ' + $('journal-through').value);
  $('journal-filter-summary').textContent = parts.join(' · ');
}
let revisionDuringRequest = null;
async function refresh() {
  const request = ++state.request;
  state.controller?.abort();
  document.querySelector('.view[aria-busy]')?.removeAttribute('aria-busy');
  state.controller = null;
  revisionDuringRequest = null;
  if (state.view === 'documents') {
    $('load-error').hidden = true;
    return;
  }
  const financial = !['journal', 'diagnostics'].includes(state.view);
  let params;
  if (financial) {
    if (!$('as-of').value || !$('from').value) return;
    params = new URLSearchParams({
      as_of: $('as-of').value, from: $('from').value, interval: state.interval, basis: $('basis').value,
    });
    if ($('currency').value) params.set('currency', $('currency').value);
    if (state.view === 'balance-sheet') params.set('balance_only', 'true');
  } else if (state.view === 'diagnostics') {
    params = new URLSearchParams({limit: 1});
  } else {
    describeJournalFilters();
    params = new URLSearchParams({offset: state.offset, limit: state.limit});
    for (const key of ['search', 'kind']) {
      if ($(key).value) params.set(key, $(key).value);
    }
    if (state.account) params.set('account', state.account);
    if ($('journal-from').value) params.set('from', $('journal-from').value);
    if ($('journal-through').value) params.set('through', $('journal-through').value);
  }

  state.controller = new AbortController();
  const panel = $(state.view);
  panel.setAttribute('aria-busy', 'true');
  let receivedRevision;
  try {
    const endpoint = financial ? 'reports' : 'dashboard';
    const response = await fetch(`/api/${endpoint}?${params}`, {signal: state.controller.signal});
    const data = await response.json();
    if (request !== state.request) return;
    if (!response.ok) {
      if (data.error?.code === 'ledger.invalid') {
        $('invalid-banner').hidden = false;
        $('issue-count').hidden = false;
        $('issue-count').textContent = '!';
      }
      throw new Error(data.error?.message || `Request failed (${response.status})`);
    }
    receivedRevision = financial ? data.revision : data.summary.revision;
    if (financial) {
      renderReport(data);
    } else if (state.view === 'journal' && state.offset > 0 && state.offset >= data.page.total) {
      state.offset = 0;
      refresh();
    } else {
      renderLedger(data);
    }
    $('load-error').hidden = true;
  } catch (error) {
    if (error.name === 'AbortError' || request !== state.request) return;
    $('load-error').textContent = error.message;
    $('load-error').hidden = false;
    if (financial) {
      state.revision = null;
      state.report = null;
      panel.hidden = true;
      $('valuation-note').hidden = true;
    }
  } finally {
    if (request === state.request) {
      panel.removeAttribute('aria-busy');
      state.controller = null;
      if (revisionDuringRequest && revisionDuringRequest !== receivedRevision) refresh();
    }
  }
}
function applyRange(){
  const range=$('range').value, asOf=$('as-of').value;
  if(range==='custom'||!asOf)return;
  if(range==='all'&&state.report?.first_date){$('from').value=state.report.first_date>asOf?asOf:state.report.first_date;return;}
  const [year,month]=asOf.split('-').map(Number);$('from').value=localDate(new Date(year,month-Number(range==='all'?12:range),1));
}
$('as-of').value=initial.get('as_of')||localDate(new Date());applyRange();
if(initial.has('from')){$('from').value=initial.get('from');$('range').value='custom';}
$('as-of').addEventListener('change',()=>{applyRange();if($('from').value>$('as-of').value)$('from').value=$('as-of').value;refresh();});
$('range').addEventListener('change',()=>{applyRange();refresh();});
$('from').addEventListener('change',()=>{$('range').value='custom';refresh();});
for(const key of ['currency','basis'])$(key).addEventListener('change',()=>refresh());
$('group-small').addEventListener('change',()=>{if(state.report && !state.controller)renderReport(state.report);});
$('report-controls').addEventListener('submit',e=>{e.preventDefault();refresh();});
document.querySelectorAll('[data-interval]').forEach(button=>button.onclick=()=>{state.interval=button.dataset.interval;state.selected=null;document.querySelectorAll('[data-interval]').forEach(b=>{const selected=b===button;b.classList.toggle('selected',selected);b.setAttribute('aria-pressed',String(selected));});refresh();});
let timer;$('search').addEventListener('input',()=>{clearTimeout(timer);timer=setTimeout(()=>{state.offset=0;refresh();},180);});
for(const key of ['account','kind','journal-from','journal-through'])$(key).addEventListener('change',()=>{state.account=$('account').value;state.offset=0;refresh();});
$('filters').addEventListener('submit',e=>{e.preventDefault();state.offset=0;refresh();});
$('previous').onclick=()=>{state.offset=Math.max(0,state.offset-state.limit);refresh();};$('next').onclick=()=>{if(state.next!==null){state.offset=state.next;refresh();}};
document.querySelector('.skip-link').addEventListener('click', event => {
  event.preventDefault();
  $('main-content').focus();
});
document.querySelectorAll('.tab').forEach(b=>b.onclick=()=>showView(b.dataset.view));
$('show-issues').onclick=()=>showView('diagnostics');window.addEventListener('hashchange',()=>showView(viewFromLocation(), true, true));
const events=new EventSource('/api/events');
events.onopen=()=>{$('connection').classList.remove('offline');$('connection-text').textContent='Live';};
events.addEventListener('revision', event => {
  const {revision} = JSON.parse(event.data);
  if (state.controller) revisionDuringRequest = revision;
  else if (revision !== state.revision) refresh();
});
events.onerror=()=>{$('connection').classList.add('offline');$('connection-text').textContent='Reconnecting…';};

let uploadFile = null, uploadLimit = 0;
async function loadUploadSettings() {
  try {
    const response = await fetch('/api/uploads');
    const data = await response.json();
    if (!response.ok) throw new Error(data.error?.message || 'Unable to load upload settings');
    uploadLimit = data.max_bytes;
    $('upload-destination').textContent = data.enabled ? data.directory + '/' : 'Document uploads are disabled.';
    $('upload-form').hidden = !data.enabled;
  } catch (error) { $('upload-destination').textContent = error.message; }
}
function uploadStatus(message, kind = '') {
  $('upload-status').textContent = message;
  $('upload-status').hidden = !message;
  $('upload-status').dataset.kind = kind;
}
function showUploadFile() {
  $('upload-selected').hidden = !uploadFile;
  $('upload-details').hidden = !uploadFile;
  $('upload-submit').disabled = !uploadFile;
  if (uploadFile) {
    $('upload-selected-name').textContent = uploadFile.name;
    $('upload-selected-size').textContent = uploadFile.size >= 1024 * 1024 ? (uploadFile.size / (1024 * 1024)).toFixed(1) + ' MiB' : Math.max(1, Math.ceil(uploadFile.size / 1024)) + ' KiB';
  }
}
for (const id of ['upload-camera', 'upload-file']) $(id + '-button').onclick = () => $(id).click();
$('upload-remove').onclick = () => {
  $('upload-form').reset(); uploadFile = null; showUploadFile(); uploadStatus('');
  $('upload-file-button').focus();
};
for (const id of ['upload-camera', 'upload-file']) $(id).addEventListener('change', () => {
  if (!$(id).files.length) return;
  uploadFile = $(id).files[0] || null;
  $(id === 'upload-camera' ? 'upload-file' : 'upload-camera').value = '';
  $('upload-name').value = uploadFile?.name || '';
  showUploadFile();
  uploadStatus('');
});
$('upload-form').addEventListener('submit', async event => {
  event.preventDefault();
  if (!uploadFile) { uploadStatus('Take a photo or choose a file first.', 'error'); return; }
  if (!uploadFile.size || uploadFile.size > uploadLimit) { uploadStatus('Choose a nonempty file no larger than 20 MiB.', 'error'); return; }
  const controls = [...$('upload-form').elements];
  controls.forEach(control => { control.disabled = true; });
  $('upload-submit').textContent = 'Uploading…';
  $('upload-form').setAttribute('aria-busy', 'true');
  uploadStatus('Saving your document…');
  try {
    const filename = $('upload-name').value;
    const response = await fetch('/api/uploads?' + new URLSearchParams({filename}), {method: 'POST', headers: {'Content-Type': 'application/octet-stream'}, body: uploadFile});
    const data = await response.json();
    if (!response.ok) throw new Error(data.error?.message || 'Upload failed');
    uploadStatus('Saved ' + data.filename + ' to your inbox.', 'success');
    $('upload-form').reset(); uploadFile = null;
  } catch (error) { uploadStatus(error.message, 'error'); }
  finally {
    controls.forEach(control => { control.disabled = false; });
    $('upload-form').removeAttribute('aria-busy');
    $('upload-submit').textContent = 'Upload document ↑';
    showUploadFile();
  }
});
// Canonicalize the initial fragment without adding a second visit.
showView(state.view, true, true);
