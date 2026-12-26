// The step before anything is sent: what it costs, what leaves this computer, and one button that says so.
import { el, button, choice, openSheet, setText, plural, size, day, moment, clock, list } from './kit.js';
import * as M from './model.js';
import * as money from './money.js';

/** What Studio knows about a clip that was sent for the same shot before. */
const KNOWN = { making: 'It is being made now', host: 'It was made, and Studio does not have it yet', lost: 'Studio does not know whether it was made or charged', no_bill: 'Studio does not know what it cost', typed: 'You entered what it cost', billed: 'Its bill came' };
const ROLE = { first_frame: 'First frame', last_frame: 'Last frame', character: 'Character', place: 'Place', clothes: 'Clothes', prop: 'Prop', style: 'Style' };

/** The most requests one price check takes. */
export const MOST = 200;

export async function reviewSheet(app, ids) {
  ids = ids.filter(id => app.entry(id)?.shot.kind === 'generated');
  if (!ids.length) return app.say(app.current ? 'Only generated shots are sent to a model. Change how this shot is made first.' : 'Select a shot first.');
  const busy = ids.filter(id => app.blocking(id));
  if (busy.length === ids.length) return app.say(busy.every(id => app.unfiled(app.blocking(id))) ? 'A finished clip is waiting. Add it to the story first.' : busy.length > 1 ? 'These shots are already being made.' : 'This shot is already being made.');
  ids = ids.filter(id => !app.blocking(id));
  if (!app.ready().length) return app.showModels('kling');
  app.stage.pause();
  const one = ids.length === 1, first = app.entry(ids[0]).shot, sheet = openSheet(app, one ? 'Shot ' + first.number : ids.length > MOST ? 'Review clips' : plural(ids.length, 'clip'), { wide: false, onClose: () => app.scope.cancel('expire') });
  // `keep` holds one currency's requests, when the shots are priced in more than one.
  let also = '', got = null, ticket = 0, keep = null, asked = ids;
  const keyOf = r => [r.shot, r.target?.connection, r.target?.model].join('/');
  const go = button('Make clip', start, { kind: 'commit' }), said = el('p.muted');
  sheet.foot.append(said, el('span.gap'), button('Cancel', sheet.close), go);
  await prepare();
  return undefined;

  async function prepare() {
    const mine = ++ticket;
    asked = ids.slice(0, also ? MOST / 2 : MOST);
    go.disabled = true; setText(go.firstChild, 'Checking the price'); sheet.body.classList.add('checking');
    if (!sheet.body.firstChild) sheet.body.append(el('p.muted', null, 'Checking the price. Nothing is sent.'));
    try {
      await app.flush();
      const { requests } = await app.engine('shot-request', { shots: asked });
      // The engine builds each request once. A comparison sends the same request with only the model changed.
      const [connection, model] = also.split('/'), c = also && app.connection(connection), info = c && c.models.find(m => m.id === model);
      let list = also ? requests.flatMap(r => [r, { ...r, target: app.targetFor(c, info, app.entry(r.shot).shot) }]) : requests;
      if (keep) list = list.filter(r => keep.has(keyOf(r)));
      const back = await app.call('request-prepare', { story_folder: app.folder, requests: list });
      if (mine !== ticket || !sheet.open) return;
      got = { ...back, requests: list };
      draw();
    } catch (e) {
      if (mine !== ticket || !sheet.open) return;
      got = null; sheet.body.replaceChildren(el('p.bad', null, e.message || 'The price could not be checked.'), button('Try again', () => prepare(), { kind: 'solid' })); setText(go.firstChild, 'Make clip');
    }
  }
  function draw() {
    const { quotes, total, limits } = got, good = quotes.filter(q => !q.refused), bad = quotes.filter(q => q.refused), online = good.filter(q => q.online), free = isFree(good), coins = [...new Set(good.map(q => q.cost.currency))], sum = free ? null : total;
    const single = quotes.length === 1 ? quotes[0] : null, parts = [], c = total?.currency || 'USD', left = money.left(limits, c), later = ids.length - asked.length, blank = bad.filter(q => q.refused.code === 'price_unknown' || q.cost.missing).length;
    if (later) parts.push(el('p.warn', null, `These are the first ${asked.length} of ${ids.length.toLocaleString('en-US')} shots. Studio checks up to ${MOST} clips at a time. You can review the other ${later} after these.`));
    if (single?.refused) parts.push(refusal(single));
    else if (single) parts.push(about(single));
    else if (coins.length > 1) parts.push(el('div.refused.coins', null, el('p', null, `These clips are priced in ${list(coins)}. You approve one currency at a time.`), coins.map(x => { const mine = good.filter(q => q.cost.currency === x); return button(`Review ${plural(mine.length, 'clip')} in ${x}`, () => { keep = new Set(got.requests.filter((_, i) => mine.includes(quotes[i])).map(keyOf)); prepare(); }, { kind: 'solid', key: 'only-' + x }); })));
    else if (sum) parts.push(el('div.sum', null, el('div', null, el('span', null, blank ? `Estimate for ${plural(good.length, 'clip')} with a known price` : 'Total estimate'), el('strong', null, money.show(total.amount, c)))));
    if (blank && !single) parts.push(el('p.warn', null, `The price is incomplete. ${plural(blank, 'clip has', 'clips have')} no price yet and will not be made.`));
    if (keep) parts.push(el('div.row', null, el('span.muted', null, `Only the clips priced in ${coins[0] || 'one currency'}.`), el('span.gap'), button('Show all of them', () => { keep = null; prepare(); }, { key: 'all-coins' })));
    parts.push(...before(good));
    if (good.length) {
      const targets = new Set(asked.map(id => { const t = app.entry(id).shot.target; return t && t.connection + '/' + t.model; })), others = app.ready().flatMap(x => x.models.map(m => [x.id + '/' + m.id, m.name])).filter(([id]) => !targets.has(id));
      if (others.length) parts.push(el('label.compare-with', null, el('span', null, 'Compare with'), choice('Compare with another model', also, [['', 'No other model'], ...others], v => { also = v; keep = null; prepare(); }, { key: 'also' })));
      else if (one) parts.push(el('p.muted', null, 'Connect a second model to make the same shot with both and compare them.'));
      const names = list([...new Set(online.filter(q => !q.stand_in).map(q => app.connection(q.connection).name))]);
      if (names) parts.push(el('p.muted', null, `You pay ${names} directly with your own account. Studio limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more. The usage page there is the real bill.`));
      if (good.some(q => q.stand_in)) parts.push(el('p.muted', null, 'A stand-in model returns drawings, never real footage.'));
    }
    if (single && !single.refused) parts.push(...leaves(single));
    if (!single) parts.push(el('div.quotes', null, quotes.map(q => q.refused ? el('div.quote', null, el('strong', null, number(q)), refusal(q)) : el('details.quote', { open: q.included === false }, el('summary', null, el('strong', null, number(q)), el('span', null, q.model), el('span.muted', null, `${q.seconds_made} s, ${q.size}`), el('span.gap'), el('span.amount', null, price(q))), about(q), leaves(q)))));
    const on = document.activeElement?.dataset?.k;
    sheet.body.replaceChildren(...parts.filter(Boolean)); sheet.body.classList.remove('checking');
    if (on) sheet.body.querySelector(`[data-k="${on}"]`)?.focus({ preventScroll: true });
    const count = good.length, word = count === 1 ? 'Make clip' : `Make ${count} clips`, off = app.offline && online.length;
    setText(go.firstChild, count ? word + (sum ? `, about ${money.show(sum.amount, sum.currency)}` : '') : 'Make clip');
    // Without one total there is nothing to approve, so nothing can be started.
    go.disabled = !count || Boolean(off) || !free && !sum;
    setText(said, off ? 'You are offline.' : bad.length && count ? `${plural(bad.length, 'shot')} will be left out.` : count && !free && !sum ? coins.length > 1 ? 'Choose one currency first.' : 'There is no total, so nothing can be approved.' : sum && left ? `${money.show(money.take(left.amount, sum.amount), c, { down: true })} left ${left.word} after this` : '');
    // Prices are good for ten minutes, then they are asked for again.
    const until = Math.min(...good.map(q => Date.parse(q.expires))) - Date.now();
    if (good.length) app.scope.later('expire', Math.max(1000, until - 5000), () => sheet.open && prepare());
  }
  function isFree(good) { return good.every(q => q.cost.known && money.compare(q.cost.amount, '0') === 0); }
  function number(q) { return app.entry(q.shot)?.shot.number || q.shot; }
  function price(q) { return !q.cost.known ? 'Unknown' : money.compare(q.cost.amount, '0') === 0 ? 'Free' : money.show(q.cost.amount, q.cost.currency); }
  function refusal(q) {
    const { code, old_key: old } = q.refused, limit = code === 'over_limit', models = limit || ['needs_key', 'needs_permission', 'price_unknown'].includes(code), r = got.requests[got.quotes.indexOf(q)], shot = app.entry(q.shot)?.shot, { model } = app.modelOf(r?.target), long = shot && model && M.tooLong(model, { ...shot, target: r.target }, app.story);
    // The clip that has to be settled first, which can be one of another shot.
    const here = j => j.connection === q.connection, first = { unchecked: j => j.unchecked, unread_bill: j => here(j) && j.cost.unread, first_clip: j => here(j) && (j.cost.held || app.firstBill(q.connection)?.id === j.id) }[code], ask = first && [...app.jobs.values()].find(j => first(j) && app.due(j)), due = ask && app.due(ask);
    return el('div.refused', null, el('p', null, long ? `${model.name} makes up to ${long.most} seconds for this shot, and it is ${shot.seconds} long.` : q.refused.message, limit && q.cost.known && ` Its estimate is ${price(q)}${q.cost.how ? `, ${q.cost.how}` : ''}.`), long && button(`Split into ${long.parts} shots`, () => { sheet.close(); app.splitShot(q.shot, long.parts); }, { kind: 'solid' }), old && button('Forget this text', async () => { if (await app.forget(old)) prepare(); }, { kind: 'solid', key: 'forget' }), due && button(due.label, () => app.settleCost(ask), { kind: 'solid', key: 'settle-it' }), first && !due && button('Try again', () => prepare(), { kind: 'solid', key: 'try-again' }), models && button(limit ? 'Open spending limits' : 'Open Models', () => app.showModels(limit ? 'limits' : q.connection), { kind: 'solid' }), code === 'missing_trait' && button('Open exact settings', () => { app.opened.add('exact'); sheet.close(); app.select(q.shot); }, { kind: 'solid' }), code === 'waiting' && q.shot && button('Go to that shot', () => { const w = got.requests.find(r => r.shot === q.shot)?.waiting?.for_shot; sheet.close(); if (w) app.select(w); }, { kind: 'solid' }));
  }
  /** What is known about the cost of an earlier clip. Its row shows what counts, which can be more than the bill or what the person said. */
  function known(e) {
    const cost = app.jobs.get(e.job)?.cost, [who, sum] = { typed: ['You said that it cost', cost?.entered], billed: [`${e.service} charged`, cost?.charged] }[e.why] || [];
    return sum ? `${who} ${money.show(sum, e.currency)}${money.compare(sum, e.amount) < 0 ? '. The higher figure counts.' : ''}` : KNOWN[e.why];
  }
  /** Every paid clip that was sent before for a shot on this sheet, with its time and what it counts, because another one can cost twice. */
  function before(good) {
    const online = good.filter(q => q.online), rows = [...new Map(online.flatMap(q => q.earlier.map(e => [e.job, { ...e, shot: number(q) }]))).values()], open = rows.filter(e => e.why !== 'billed'), many = new Set(online.map(q => q.shot)).size > 1, today = {};
    for (const e of rows) if (e.today) today[e.currency] = money.add(today[e.currency] || '0', e.amount);
    const sums = Object.entries(today).map(([c, sum]) => money.show(sum, c)), twice = new Set(online.map(q => q.shot)).size < online.length;
    return [twice && el('p.warn', null, `${many ? 'Each of these shots is' : 'This shot is'} made twice here, once with each model, and every clip is charged.`),
      rows.length > 0 && el('section.before', null, el('h3', null, many ? 'Sent before for these shots' : 'Sent before for this shot'),
        el('ul', null, [...open, ...rows.filter(e => e.why === 'billed')].map(e => el('li' + (e.why === 'billed' ? '' : '.warn'), null, el('span', null, `${many ? `Shot ${e.shot}, ` : ''}${e.service}, ${moment(e.sent, { full: true })}`), el('strong', null, money.show(e.amount, e.currency)), el('small', null, known(e))))),
        open.length > 0 && el('p.warn', null, `Making ${many ? 'a shot' : 'this shot'} again can cost twice${open.some(e => ['lost', 'host', 'making'].includes(e.why)) ? ', because the earlier clip can still come and be charged' : ''}.`),
        sums.length > 0 && el('p.muted', null, `Today already counts ${list(sums)} for ${rows.length > 1 ? 'these clips' : 'this clip'}.`))].filter(Boolean);
  }
  function about(q) {
    const c = app.connection(q.connection), row = (k, ...v) => el('div', null, el('dt', null, k), el('dd', null, ...v)), trim = q.seconds_made > q.seconds_wanted ? `. The shot uses ${q.seconds_wanted}, Edit trims the rest` : '', license = c.models.find(m => m.name === q.model)?.license;
    return el('dl.facts', null, row('Model', q.model + ', ' + q.mode_name.toLowerCase()), row('Clip', `${q.seconds_made} seconds, ${q.size}, ${q.aspect}${trim}`), q.seed !== null && row('Seed', String(q.seed)),
      row('Price', price(q) + (q.cost.how ? ` estimate, ${q.cost.how}` : ''), q.cost.checked && el('small', null, (q.cost.old ? 'Check the price at the service. Last checked ' : 'Price checked ') + day(q.cost.checked))),
      license?.commercial === 'check' && row('Rights', `Check ${license.name} before you publish or sell`));
  }
  function leaves(q) {
    const l = q.leaves, before = l.before || [];
    return [...q.warnings.map(w => el('p.warn', null, w)), q.left_out.length > 0 && el('p.warn', null, `Not sent, because this model takes fewer pictures: ${list([...new Set(q.left_out.map(x => x.name))])}.`),
      q.online ? el('h3', null, `What leaves this computer, to ${l.to.join(' and ')}`) : el('h3', null, 'Nothing leaves this computer'),
      l.pictures.length > 0 && el('div.sending', null, l.pictures.map(p => { const i = el('img', { alt: '' }); app.picture(i, p.path, 160); return el('figure', null, i, el('figcaption', null, p.name, el('small', null, ROLE[p.role] === p.name ? size(p.bytes) : `${ROLE[p.role] || p.role}, ${size(p.bytes)}`))); })),
      el('p.sent', null, l.text), l.also && el('p.muted', null, l.also),
      l.request && (q.included === false ? el('section.full', null, el('h3', null, before.length ? 'The complete requests, in this order' : 'The complete request'), request(l)) : el('details.full', null, el('summary', null, 'Show the full request'), request(l)))].filter(Boolean);
  }
  function request(l) { return [...(l.before || []), l.request].map(r => el('pre', null, M.wholeCall(r).map(line => el('div', null, line)))); }
  async function start() {
    if (go.disabled) return;
    go.disabled = true;
    const good = got.quotes.filter(q => !q.refused), paid = !isFree(good), rest = ids.slice(asked.length);
    if (paid && !got.total) return;
    try {
      const { jobs } = await app.call('request-start', { quotes: good.map(q => ({ id: q.id, digest: q.digest })), approve: paid ? { total: got.total.amount, currency: got.total.currency } : null });
      for (const j of jobs) app.jobs.set(j.id, app.jobs.get(j.id) || j);
      sheet.close(); app.emit('jobs'); app.announce(`${plural(jobs.length, 'clip')} started.`);
      if (rest.length) app.notice(`${plural(jobs.length, 'clip')} started. ${plural(rest.length, 'shot')} still to review.`, 'Review them', () => app.review(rest));
    } catch (e) { app.say(e); if (sheet.open) prepare(); }
  }
}

/** What Edit will receive, with the holes named first. */
export async function sendSheet(app) {
  app.stage.pause();
  const cut = await app.attempt(async () => { await app.flush(); return app.engine('edit-list', {}); });
  if (!cut) return;
  const sheet = openSheet(app, 'Send to Edit'), rate = cut.rate.split('/').map(Number), seconds = n => clock(n / (rate[0] / (rate[1] || 1)), 1), clips = cut.record.length, cards = cut.gaps.length, what = clips ? plural(clips, 'shot') : plural(cards, 'title card'), stale = new Set(cut.clips.filter(c => c.stale).map(c => c.shot)).size, stand = cut.record.filter(r => r.stand_in).length;
  const go = button(`Send ${what}`, async () => { go.disabled = true; if (await app.attempt(async () => { await app.host.sendToEdit(cut); return true; })) { sheet.close(); app.notice(`${what} sent to Edit.`); } else go.disabled = false; }, { kind: 'commit', disabled: !app.host.sendToEdit || !clips && !cards });
  sheet.body.append(el('p', null, `${what}, ${seconds([...cut.clips, ...cut.gaps].reduce((n, c) => Math.max(n, c.at + c.n), 0))} long, in story order. Edit adds them as one step you can undo.`),
    cut.gaps.length > 0 && el('section', null, el('h3', null, `${plural(cut.gaps.length, 'shot')} not made yet`), el('p.muted', null, clips ? 'Each becomes a title card, so the timing stays right.' : 'Each becomes a title card, so you can work on the timing in Edit before you make any clips.'), el('ul', null, cut.gaps.slice(0, 40).map(g => el('li', null, g.label)))) || '',
    cut.problems.length > 0 && el('section', null, el('h3', null, 'Shorter than planned'), el('ul', null, cut.problems.map(p => el('li', null, p.message)))) || '',
    stale ? el('p.warn', null, `${plural(stale, 'shot')} out of date. They are sent as they are.`) : '', stand ? el('p.muted', null, `${plural(stand, 'shot')} marked as a stand-in in the record.`) : '', el('p.muted', null, 'A record of how each shot was made goes with the film.'));
  sheet.foot.append(app.host.sendToEdit ? '' : el('span.muted', null, 'Edit is not available here.'), el('span.gap'), button('Cancel', sheet.close), go);
}
