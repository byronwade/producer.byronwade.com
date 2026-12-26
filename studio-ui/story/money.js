// Money is a decimal string with a currency code. It never becomes a float.
import { moment } from './kit.js';

const parts = text => {
  const found = /^(\d+)(?:\.(\d+))?$/.exec(String(text).trim());
  if (!found) throw new TypeError('Not an amount of money');
  return { value: BigInt(found[1] + (found[2] || '')), places: (found[2] || '').length };
};
const raise = (p, places) => p.value * 10n ** BigInt(places - p.places);
const text = (value, places) => {
  const digits = value.toString().padStart(places + 1, '0');
  const whole = digits.slice(0, digits.length - places), rest = digits.slice(digits.length - places).replace(/0+$/, '');
  return rest ? whole + '.' + rest : whole;
};

export const isMoney = value => /^\d{1,9}(\.\d{1,6})?$/.test(String(value).trim());
export const add = (a, b) => { const x = parts(a), y = parts(b), n = Math.max(x.places, y.places); return text(raise(x, n) + raise(y, n), n); };
export const compare = (a, b) => { const x = parts(a), y = parts(b), n = Math.max(x.places, y.places), d = raise(x, n) - raise(y, n); return d < 0n ? -1 : d > 0n ? 1 : 0; };
export const take = (a, b) => { const x = parts(a), y = parts(b), n = Math.max(x.places, y.places), d = raise(x, n) - raise(y, n); return text(d < 0n ? 0n : d, n); };
export const times = (a, count) => { const x = parts(a), y = parts(count); return text(x.value * y.value, x.places + y.places); };

/** What may still be spent: the smaller of what the day and the month leave, and which of them it is. Null without a limit. */
export function left(state, currency = 'USD') {
  const l = state?.limits?.[currency];
  if (!l) return null;
  const rest = k => take(l[k], [state.spent?.[currency]?.[k], state.reserved?.[currency], state.unsettled?.[currency]?.[k]].reduce((sum, v) => add(sum, v || '0'), '0')), day = rest('day'), month = rest('month');
  return compare(month, day) < 0 ? { currency, amount: month, word: 'this month' } : { currency, amount: day, word: 'today' };
}

export const UNSAVED = 'Studio could not save the record of this request. Free some disk space, or close a program that holds Studio\'s files. Until then, keep Studio open.';

/** A cost that is not money in the currency of the limits, as the service gave it. */
export const row = ({ amount, unit, why }) => [amount, unit].filter(Boolean).join(' ') + (why === 'no_currency' ? ' with no currency' : '') || 'an empty cost';

/** What Studio knows about a clip that it does not have. It says "did not have it" only after an answer that said so. */
export function trail(job, name, now = Date.now()) {
  if (job.state !== 'unknown') return '';
  const last = job.task_id ? null : job.searches.at(-1), when = last && moment(last.at, { now }), out = [];
  if (job.looking) out.push(`Studio is looking for this clip at ${name}.`);
  else if (last) out.push(last.said === 'not_there' ? `When Studio last looked (${when}), ${name} did not have this clip.` : `When Studio last asked (${when}), ${name} gave no clear answer, so the clip may be there.`);
  else if (!job.task_id && !job.offers.includes('look') && !cut(job)) out.push(`${name} gave no number for this clip, so Studio cannot ask about it.`);
  if (job.new_key) out.push(`You saved a key after this clip was sent. If it is from another ${name} account, Studio cannot find this clip with it.`);
  return out.join(' ');
}
/** Studio asks again as soon as the plugin and a working key are back. */
export const cut = job => ['plugin', 'key', 'key_refused'].includes(job.error?.code);

/**
 * The question about the money of a clip, or null when nobody has to answer one. The engine offers it, and this says why.
 * `compare` marks the first clip of a new key. What stops new paid clips comes before every other question.
 */
export function due(job, name, compare = false) {
  if (!job.offers?.includes('cost')) return null;
  const { currency, estimate, counted, unread, held } = job.cost, label = 'What did it cost?', later = job.offers.length > 1 || cut(job);
  if (unread) return { label, text: `${name} gave the cost as ${unread.map(row).join(' and ')}, not as ${currency}. No other paid clip starts${job.unchecked ? '' : ' there'} until you say what it cost.` };
  if (job.unchecked) return { label, text: `Studio was closed before it saved what ${name} says about this clip. No other paid clip starts until you say what it cost.` };
  if (compare) return { label: 'Compare the charge', compare, text: `This is the first clip with this key. Compare its real charge with ${show(estimate, currency)}. Until then Studio makes one clip at a time there.` };
  return held ? { label, text: `${show(counted, currency)} counts every day until ${later ? `${name} gives its bill or ` : ''}you say what it cost.` } : null;
}

/** What a clip counts, and for which day, also when `typed` is saved for it. Nothing that anyone enters lowers it. */
export function counts(job, typed = '0', now = Date.now()) {
  const { currency, counted } = job.cost, at = new Date(job.sent || job.started), today = at.toDateString() === new Date(now).toDateString();
  return { today, text: `${show(compare(typed, counted) > 0 ? typed : counted, currency)} counts ${today ? 'today' : 'on ' + at.toLocaleDateString('en-US', { month: 'long', day: 'numeric' })}, the day this clip was sent` };
}
/** What the person said about a clip, and what counts all the same. */
export const told = job => `You said that it cost ${show(job.cost.entered, job.cost.currency)}. ${counts(job).text}.`;

const SIGNS = { USD: '$', EUR: '€', GBP: '£' };
/** Two decimals. Prices round up, and what is left rounds down, so a number never looks better than it is. */
export function show(amount, currency, { down = false, exact = false } = {}) {
  const p = parts(amount);
  let shown = text(p.value, p.places);
  if (!exact || (shown.split('.')[1] || '').length < 2) {
    const n = Math.max(p.places, 2), step = 10n ** BigInt(n - 2), value = raise(p, n);
    const cents = (down ? value : value + step - 1n) / step;
    const s = cents.toString().padStart(3, '0');
    shown = s.slice(0, -2) + '.' + s.slice(-2);
  }
  const [whole, rest] = shown.split('.');
  const number = whole.replace(/\B(?=(\d{3})+$)/g, ',') + '.' + rest;
  return SIGNS[currency] ? SIGNS[currency] + number : number + ' ' + currency;
}
