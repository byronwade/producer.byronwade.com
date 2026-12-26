// The one question about money that only a person can answer: what a clip really cost.
import { el, button, field, openSheet, setText, moment } from './kit.js';
import * as money from './money.js';

/** After an answer about money the clip, the connections and the limits can all be new. */
async function settled(app, { job, message }) {
  app.jobs.set(job.id, job); app.emit('jobs');
  await app.refreshConnections(); await app.refreshMoney();
  if (message) app.notice(message);
}

/** Ask the service about a clip once more. It costs nothing. */
export const askAgain = (app, job) => app.attempt(async () => { await settled(app, await app.call('job-check', { job: job.id })); return true; });

export function costSheet(app, job) {
  const shot = app.entry(job.shot)?.shot.number, clip = shot ? `shot ${shot}` : 'a removed shot', name = app.serviceOf(job), sent = moment(job.sent || job.started, { full: true }), page = `the usage page of ${name}`, { currency, estimate, entered } = job.cost, coin = v => money.show(v, currency);
  const sheet = openSheet(app, `What did ${clip} cost?`), row = (k, v) => el('div', null, el('dt', null, k), el('dd', null, v)), now = () => app.jobs.get(job.id) || job;
  const typed = el('input', { inputMode: 'decimal', autocomplete: 'off', 'data-k': 'charge', value: entered || '' }), odd = el('p.bad', { hidden: true, role: 'alert' }, 'Use an amount such as 1.20, or 0.'), wrong = el('p.bad', { hidden: true, role: 'alert' }), wait = el('p.warn'), facts = el('dl.facts'), counts = el('p.muted', { role: 'status' });
  const form = el('form.charge', { id: 'charge-form' }, field(`Real charge, ${currency}`, typed), odd), go = button('Save this amount', null, { kind: 'commit', key: 'save-charge' });
  let busy = false;
  // The clip can change while the sheet is open. What was typed stays, so only the parts around the field are drawn again.
  sheet.jobs = () => {
    const j = now(), may = j.offers.includes('cost'), text = typed.value.trim(), good = money.isMoney(text), { charged, unread, held } = j.cost, { today, text: sum } = money.counts(j, good ? text : '0');
    wait.hidden = !(Date.parse(j.wait) > Date.now()); if (!wait.hidden) setText(wait, `${name} can still charge for this clip until about ${moment(j.wait)}. Until then an empty usage page proves nothing.`);
    facts.replaceChildren(...[row("Studio's figure", coin(estimate)), charged && row(`${name} charged so far`, coin(charged)), unread && row(`${name} answered`, unread.map(money.row).join(', '))].filter(Boolean));
    setText(counts, !may ? 'Enter the amount when this clip has ended.' : `${sum}. Studio keeps the highest amount it knows, so a lower one makes no room.${held ? ' Until you answer, it also counts on every day after that.' : ''}${today ? ' For more room today, raise your spending limits.' : ''}`);
    odd.hidden = good || !text;
    // A button that hides must not take the keyboard out of the sheet with it.
    if (!may && document.activeElement === go) sheet.node.focus();
    go.hidden = !may; go.disabled = !may || !good || busy;
  };
  typed.oninput = () => { wrong.hidden = true; sheet.jobs(); };
  form.onsubmit = async e => {
    e.preventDefault();
    if (go.disabled) return;
    busy = true; wrong.hidden = true; sheet.jobs();
    // The engine can refuse, and says why. That belongs in the sheet, because the page lies behind it.
    try { const got = await app.call('job-bill', { job: job.id, amount: typed.value.trim() }); sheet.close(); await settled(app, got); }
    catch (problem) { setText(wrong, problem?.message || 'This did not finish. Try again.'); wrong.hidden = false; await app.refreshMoney(); }
    busy = false;
    if (sheet.open) sheet.jobs();
  };
  go.type = 'submit'; go.setAttribute('form', form.id);
  sheet.body.append(el('p', null, entered === null ? `Open ${page} and find the clip from ${sent}. Enter what it charged, or 0 if it charged nothing.` : `You said that it cost ${coin(entered)}. Change it if ${page} shows another amount for the clip from ${sent}.`), wait, facts, form, counts, el('p.muted', null, 'If a charge shows up there later, change the amount in Models, under Spending limits.'), wrong);
  sheet.foot.append(el('span.gap'), button('Cancel', sheet.close), go);
  sheet.jobs();
  typed.focus();
}
