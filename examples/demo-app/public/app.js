// Ledgerly demo: an in-memory invoices list. No backend, no build step.
const invoices = [
  { number: 'INV-1041', customer: 'Northwind Traders', due: '2026-12-02', amount: 1250, paid: true },
  { number: 'INV-1042', customer: 'Blue Fern Cafe', due: '2026-12-18', amount: 340.5, paid: false },
  { number: 'INV-1043', customer: 'Orbit Labs', due: '2026-12-21', amount: 4800, paid: false },
];
let filter = 'all';
let query = '';

const money = (n) => n.toLocaleString('en-US', { style: 'currency', currency: 'USD' });
const $ = (sel) => document.querySelector(sel);

function render() {
  const rows = $('#rows');
  rows.innerHTML = '';
  const shown = invoices.filter((inv) =>
    (filter === 'all' || (filter === 'paid') === inv.paid) &&
    inv.customer.toLowerCase().includes(query.toLowerCase()));
  for (const inv of shown) {
    const tr = document.createElement('tr');
    tr.innerHTML = `
      <td class="mono">${inv.number}</td>
      <td>${inv.customer}</td>
      <td>${inv.due}</td>
      <td class="num">${money(inv.amount)}</td>
      <td><span class="badge ${inv.paid ? 'paid' : 'unpaid'}">${inv.paid ? 'Paid' : 'Unpaid'}</span></td>
      <td class="row-actions"></td>`;
    if (!inv.paid) {
      const btn = document.createElement('button');
      btn.textContent = 'Mark as paid';
      btn.setAttribute('aria-label', `Mark ${inv.number} as paid`);
      btn.addEventListener('click', () => {
        inv.paid = true;
        toast(`${inv.number} marked as paid`);
        render();
      });
      tr.querySelector('.row-actions').append(btn);
    }
    rows.append(tr);
  }
  $('#empty').hidden = shown.length > 0;
  $('#sum-outstanding').textContent = money(invoices.filter((i) => !i.paid).reduce((s, i) => s + i.amount, 0));
  $('#sum-paid').textContent = money(invoices.filter((i) => i.paid).reduce((s, i) => s + i.amount, 0));
  $('#sum-count').textContent = String(invoices.length);
}

function toast(text) {
  const el = $('#toast');
  el.textContent = text;
  el.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { el.hidden = true; }, 2500);
}

$('#new-invoice').addEventListener('click', () => $('#invoice-dialog').showModal());
$('#cancel').addEventListener('click', () => $('#invoice-dialog').close());
$('#invoice-form').addEventListener('submit', (event) => {
  const data = new FormData(event.target);
  const due = new Date('2026-12-11T00:00:00Z');
  due.setUTCDate(due.getUTCDate() + Number(data.get('terms')));
  const number = `INV-${1041 + invoices.length}`;
  invoices.push({
    number,
    customer: String(data.get('customer')),
    due: due.toISOString().slice(0, 10),
    amount: Number(data.get('amount')),
    paid: false,
  });
  event.target.reset();
  toast(data.get('send') ? `${number} created and emailed` : `${number} created`);
  render();
});
for (const tab of document.querySelectorAll('[data-filter]')) {
  tab.addEventListener('click', () => {
    filter = tab.dataset.filter;
    for (const t of document.querySelectorAll('[data-filter]')) t.setAttribute('aria-selected', String(t === tab));
    render();
  });
}
$('#search').addEventListener('input', (e) => { query = e.target.value; render(); });
render();
