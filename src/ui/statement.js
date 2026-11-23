'use strict';
// Presentation arithmetic stays decimal-exact. No ledger values are persisted.
globalThis.PintoStatement = (() => {
  function decimal(value) {
    const match = /^([+-]?)(\d*)(?:\.(\d*))?(?:e([+-]?\d+))?$/i.exec(String(value));
    if (!match || !(match[2] || match[3])) throw new Error('Invalid decimal');
    const exponent = Number(match[4] || 0) - (match[3] || '').length;
    if (Math.abs(exponent) > 10000) throw new Error('Decimal exponent out of range');
    return { n: BigInt(`${match[1]}${match[2] || '0'}${match[3] || ''}`), e: exponent };
  }
  const zero = () => ({ n: 0n, e: 0 });
  const abs = a => ({ n: a.n < 0n ? -a.n : a.n, e: a.e });
  function add(a, b) {
    const e = Math.min(a.e, b.e);
    return { n: a.n * 10n ** BigInt(a.e - e) + b.n * 10n ** BigInt(b.e - e), e };
  }
  const negate = a => ({ n: -a.n, e: a.e });
  const compare = (a, b) => { const n = add(a, negate(b)).n; return n < 0n ? -1 : n > 0n ? 1 : 0; };
  const multiply = (a, n) => ({ n: a.n * BigInt(n), e: a.e });
  function string(a) {
    if (!a.n) return '0';
    const digits = abs(a).n.toString();
    const point = digits.length + a.e;
    const body = point <= 0 ? `0.${'0'.repeat(-point)}${digits}` : point >= digits.length ? digits.padEnd(point, '0') : `${digits.slice(0, point)}.${digits.slice(point)}`;
    return `${a.n < 0n ? '-' : ''}${body}`;
  }
  function format(value, currency = '') {
    if (value === null || value === undefined) return 'Unpriced';
    const original = decimal(value), magnitude = abs(original);
    const e = magnitude.e + 2;
    let cents;
    if (e >= 0) cents = magnitude.n * 10n ** BigInt(e);
    else {
      const divisor = 10n ** BigInt(-e);
      cents = magnitude.n / divisor + (magnitude.n % divisor * 2n >= divisor ? 1n : 0n);
    }
    let body = cents === 0n && magnitude.n !== 0n ? '<0.01' : `${(cents / 100n).toLocaleString('en-US')}.${String(cents % 100n).padStart(2, '0')}`;
    if (original.n < 0n) body = `(${body})`;
    return currency ? `${body} ${currency}` : body;
  }
  function combine(values) {
    let known = zero();
    const unpriced = new Map(), fallback = new Set();
    for (const [value, sign = 1] of values) {
      known = add(known, multiply(decimal(value.known), sign));
      for (const [currency, number] of Object.entries(value.unpriced)) unpriced.set(currency, add(unpriced.get(currency) || zero(), multiply(decimal(number), sign)));
      value.cost_fallback.forEach(currency => fallback.add(currency));
    }
    const missing = Object.fromEntries([...unpriced].filter(([, number]) => number.n !== 0n).map(([currency, number]) => [currency, string(number)]));
    return { amount: Object.keys(missing).length ? null : string(known), known: string(known), unpriced: missing, cost_fallback: [...fallback].sort() };
  }
  function tree(section) {
    const nodes = new Map(section.rows.map(row => [row.account, { ...row, children: [] }]));
    const roots = [];
    for (const item of nodes.values()) {
      const parent = nodes.get(item.account.slice(0, item.account.lastIndexOf(':')));
      (parent ? parent.children : roots).push(item);
    }
    function measure(item) {
      item.children.forEach(measure);
      const direct = combine([[item.value], ...item.children.map(child => [child.value, -1])]);
      item.gross = item.children.reduce((total, child) => add(total, child.gross), abs(decimal(direct.known)));
      item.incomplete = item.value.amount === null || item.children.some(child => child.incomplete);
      // Parent values include their own postings. Expose the direct balance so
      // expanding a parent still reconciles, including offsetting descendants.
      if (item.children.length && (decimal(direct.known).n !== 0n || direct.amount === null)) item.children.push({ account: item.account, key: `${item.account}:@direct`, label: 'Direct balance', value: direct, children: [], gross: abs(decimal(direct.known)), incomplete: direct.amount === null, direct: true });
    }
    roots.forEach(measure);
    return { roots, gross: roots.reduce((total, item) => add(total, item.gross), zero()) };
  }
  function group(section, enabled = true) {
    const result = tree(section);
    let groups = 0, items = 0;
    function visit(siblings, parent) {
      let budget = zero();
      const selected = [];
      const candidates = enabled ? siblings.filter(item => !item.incomplete && compare(multiply(item.gross, 100), result.gross) < 0).sort((a, b) => compare(a.gross, b.gross) || a.account.localeCompare(b.account)) : [];
      for (const item of candidates) {
        const next = add(budget, item.gross);
        if (compare(multiply(next, 20), result.gross) <= 0) { selected.push(item); budget = next; }
      }
      const grouped = new Set(selected.length >= 2 ? selected : []);
      const visible = siblings.filter(item => !grouped.has(item));
      visible.forEach(item => { item.children = visit(item.children, item.key || item.account); });
      if (grouped.size) {
        groups++; items += selected.length;
        visible.push({ account: null, key: `${parent}:@misc`, label: 'Misc', value: combine(selected.map(item => [item.value])), gross: budget, incomplete: false, misc: true, children: selected });
      }
      return visible;
    }
    result.roots = visit(result.roots, 'section');
    return { ...result, groups, items };
  }
  function comparison(sections, enabled = true) {
    const empty = () => combine([]);
    const templates = new Map(sections.flatMap(section => section.rows.map(row => [row.account, row])));
    const accounts = [...templates.keys()].sort();
    const roots = new Map(), gross = [];
    // Build every period against the same hierarchy. A parent can have direct
    // activity in one period and child accounts in another.
    sections.forEach((section, index) => {
      const values = new Map(section.rows.map(row => [row.account, row.value]));
      const model = tree({rows:accounts.map(account => ({...templates.get(account), value:values.get(account) || empty()}))});
      gross.push(model.gross);
      function merge(target, nodes) {
        for (const item of nodes) {
          const key = item.key || item.account;
          if (!target.has(key)) target.set(key, {
            account:item.account, key, label:item.label, direct:item.direct,
            values:sections.map(empty), gross:sections.map(zero), incomplete:false, children:new Map(),
          });
          const merged = target.get(key);
          merged.values[index] = item.value; merged.gross[index] = item.gross;
          merged.incomplete ||= item.incomplete;
          merge(merged.children, item.children);
        }
      }
      merge(roots, model.roots);
    });
    let groups = 0;
    function visit(map, parent) {
      const siblings = [...map.values()];
      const candidates = enabled ? siblings.filter(item => !item.incomplete && item.gross.every((size,i) => size.n === 0n || compare(multiply(size,100),gross[i]) < 0)) : [];
      const total = item => item.gross.reduce(add,zero());
      candidates.sort((a,b) => compare(total(a),total(b)) || a.key.localeCompare(b.key));
      let budget = sections.map(zero);
      const selected = [];
      for (const item of candidates) {
        const next = budget.map((size,i) => add(size,item.gross[i]));
        if (next.every((size,i) => compare(multiply(size,20),gross[i]) <= 0)) { selected.push(item); budget = next; }
      }
      const grouped = new Set(selected.length >= 2 ? selected : []);
      // Convert every child map, including hidden Misc components, into the
      // same row structure. Do not nest extra Misc groups inside one another.
      function ungrouped(map) { return [...map.values()].map(item => ({...item,children:ungrouped(item.children)})); }
      const visible = siblings.filter(item => !grouped.has(item)).map(item => ({...item,children:visit(item.children,item.key)}));
      if (grouped.size) {
        groups++;
        visible.push({account:null,key:`${parent}:@misc`,label:'Misc',misc:true,incomplete:false,
          gross:budget,values:sections.map((_,i) => combine(selected.map(item => [item.values[i]]))),
          children:selected.map(item => ({...item,children:ungrouped(item.children)})),
        });
      }
      return visible;
    }
    return {roots:visit(roots,'section'),gross,groups};
  }
  return { decimal, add, compare, string, format, combine, tree, group, comparison };
})();
