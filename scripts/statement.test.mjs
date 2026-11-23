import assert from 'node:assert/strict';
import test from 'node:test';
import '../src/ui/statement.js';
const S = globalThis.PintoStatement;
const value = amount => ({amount:String(amount), known:String(amount), unpriced:{}, cost_fallback:[]});
const row = (account, amount) => ({account, label:account.split(':').at(-1), value:value(amount)});
const section = rows => ({rows, total:S.combine(rows.filter(r => r.account.split(':').length === 2).map(r => [r.value]))});

test('accounting formatting preserves large decimals, exponents, and negative rounding', () => {
  assert.equal(S.format('123456789012345678901.125'), '123,456,789,012,345,678,901.13');
  assert.equal(S.format('-1234567.89'), '(1,234,567.89)');
  assert.equal(S.format('-1.005'), '(1.01)');
  assert.equal(S.format('1.2345E+6'), '1,234,500.00');
  assert.equal(S.format('-0.000'), '0.00');
  assert.equal(S.format('-0.001'), '(<0.01)');
  assert.equal(S.format('0.004'), '<0.01');
  assert.equal(S.format(null), 'Unpriced');
});

test('full currency amounts retain their magnitude', () => {
  for (const [amount,expected] of [['9999.99','9,999.99'],['10000','10,000.00'],['9999999','9,999,999.00'],['10000000','10,000,000.00'],['1E10','10,000,000,000.00'],['1E13','10,000,000,000,000.00']]) {
    assert.equal(S.format(amount,'USD'),`${expected} USD`);
  }
});

test('Misc sums exact signed values before rounding and preserves provenance', () => {
  const input = section([row('Expenses:Rent','10000'),row('Expenses:Postage','12.005'),row('Expenses:Refund','-4.005')]);
  input.rows[1].value.cost_fallback=['DEMO'];
  const original = structuredClone(input);
  const result = S.group(input), misc = result.roots.at(-1);
  assert.equal(result.groups,1);
  assert.equal(misc.label,'Misc');
  assert.equal(misc.value.amount,'8.000');
  assert.deepEqual(misc.value.cost_fallback,['DEMO']);
  assert.equal(S.combine(result.roots.map(r => [r.value])).amount,input.total.amount);
  assert.deepEqual(input,original);
  assert.equal(S.group(input,false).groups,0);
});

test('individual threshold is strict and no single item is disguised as Misc', () => {
  const input = section([row('Assets:Main',9800),row('Assets:One',100),row('Assets:Two',100)]);
  assert.equal(S.group(input).groups,0);
  assert.equal(S.group(section([row('Assets:Main',10000),row('Assets:Tiny',1)])).groups,0);
});

test('each Misc group has a 5% gross cap, even with many small accounts', () => {
  const input = section([row('Expenses:Main',8000),...Array.from({length:40},(_,i)=>row(`Expenses:Tiny${i}`,50))]);
  const grouped = S.group(input), misc = grouped.roots.at(-1);
  assert.equal(misc.children.length,10);
  assert.equal(misc.value.amount,'500');
  assert.equal(S.combine(grouped.roots.map(r => [r.value])).amount,'10000');
});

test('unpriced accounts stay visible and cannot cancel into a hidden Misc', () => {
  const a = row('Assets:Missing',0); a.value = {amount:null,known:'0',unpriced:{XYZ:'1'},cost_fallback:[]};
  const b = row('Assets:Offset',0); b.value = {amount:null,known:'0',unpriced:{XYZ:'-1'},cost_fallback:[]};
  const result = S.group(section([row('Assets:Cash',10000),a,b,row('Assets:SmallA',1),row('Assets:SmallB',2)]));
  assert.ok(result.roots.some(r => r.account === a.account));
  assert.ok(result.roots.some(r => r.account === b.account));
  assert.equal(result.roots.at(-1).value.amount,'3');
});

test('large offsetting children never make their parent look immaterial', () => {
  const input = section([row('Assets:Cash',10000),row('Assets:Hedge',1),row('Assets:Hedge:Long',20000),row('Assets:Hedge:Short',-19999),row('Assets:Small',1)]);
  const result = S.group(input);
  assert.ok(result.roots.some(r=>r.account==='Assets:Hedge'));
  assert.equal(result.groups,0);
  assert.equal(S.string(result.gross),'50000');
});

test('parent direct postings and nested Misc reconcile at every level', () => {
  const input = section([row('Assets:Bank',10000),row('Assets:Bank:Reserve',9700),row('Assets:Bank:A',10),row('Assets:Bank:B',20)]);
  const model = S.group(input), bank = model.roots[0];
  assert.equal(S.string(model.gross),'10000');
  assert.equal(bank.children.find(child=>child.direct).value.amount,'270');
  assert.equal(bank.children.at(-1).value.amount,'30');
  assert.equal(S.combine(bank.children.map(child=>[child.value])).amount,bank.value.amount);
  assert.equal(S.combine(model.roots.map(child=>[child.value])).amount,input.total.amount);
});

test('comparison aligns new and absent accounts with exact zero columns', () => {
  const periods = [section([row('Income:First','12345678901234567890.125')]), section([row('Income:Second','-4.50')]), section([])];
  const model = S.comparison(periods);
  assert.deepEqual(model.roots.map(r=>r.account),['Income:First','Income:Second']);
  assert.deepEqual(model.roots[0].values.map(v=>v.amount),['12345678901234567890.125','0','0']);
  assert.deepEqual(model.roots[1].values.map(v=>v.amount),['0','-4.50','0']);
  for (let i=0;i<periods.length;i++) assert.equal(S.compare(S.decimal(S.combine(model.roots.map(r=>[r.values[i]])).known),S.decimal(periods[i].total.known)),0);
  assert.equal(S.comparison([]).roots.length,0);
});

test('comparison keeps an account visible if material in any period', () => {
  const periods = [
    section([row('Expenses:Main',9900),row('Expenses:Variable',40),row('Expenses:Postage',1),row('Expenses:Fees',2)]),
    section([row('Expenses:Main',100),row('Expenses:Variable',40),row('Expenses:Postage','0.10'),row('Expenses:Fees','0.20')]),
    section([]),
  ];
  const model = S.comparison(periods), misc = model.roots.at(-1);
  assert.equal(model.groups,1);
  assert.ok(model.roots.some(r=>r.account==='Expenses:Variable'));
  assert.deepEqual(misc.children.map(r=>r.account).sort(),['Expenses:Fees','Expenses:Postage']);
  assert.deepEqual(misc.values.map(v=>S.format(v.amount)),['3.00','0.30','0.00']);
  assert.equal(S.comparison(periods,false).groups,0);
});

test('comparison reconciles parents whose child structure changes across periods', () => {
  const periods = [section([row('Expenses:Studio',100)]),section([row('Expenses:Studio',125),row('Expenses:Studio:Rent',80),row('Expenses:Studio:Fees',5)])];
  const model = S.comparison(periods,false), parent = model.roots[0];
  assert.deepEqual(parent.children.find(r=>r.direct).values.map(v=>v.amount),['100','40']);
  assert.deepEqual(parent.children.find(r=>r.account==='Expenses:Studio:Rent').values.map(v=>v.amount),['0','80']);
  for(let i=0;i<2;i++) assert.equal(S.combine(parent.children.map(r=>[r.values[i]])).amount,parent.values[i].amount);
});

test('comparison never groups a missing price and enforces the cap in every column', () => {
  const missing = row('Expenses:Missing',0); missing.value={amount:null,known:'0',unpriced:{DEMO:'1'},cost_fallback:[]};
  const periods = [
    section([row('Expenses:Main',8000),missing,...Array.from({length:40},(_,i)=>row(`Expenses:Tiny${i}`,50))]),
    section([row('Expenses:Main',4000),...Array.from({length:40},(_,i)=>row(`Expenses:Tiny${i}`,25))]),
  ];
  const model=S.comparison(periods),misc=model.roots.at(-1);
  assert.ok(model.roots.some(r=>r.account==='Expenses:Missing'));
  assert.equal(misc.children.length,10);
  assert.deepEqual(misc.values.map(v=>v.amount),['500','250']);
  assert.equal(model.roots.find(r=>r.account==='Expenses:Missing').values[0].amount,null);
  for(let i=0;i<2;i++) assert.equal(S.compare(S.decimal(S.combine(model.roots.map(r=>[r.values[i]])).known),S.decimal(periods[i].total.known)),0);
});
