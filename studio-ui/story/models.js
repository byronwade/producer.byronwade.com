// Model plugins, your own keys, and what you allow Studio to spend.
import { el, button, choice, setText, plural, day, list, openSheet, field, typing, kept } from './kit.js';
import * as M from './model.js';
import * as money from './money.js';

const STATE = { ready: 'Connected', needs_key: 'Needs a key', needs_permission: 'Not connected', changed: 'Files changed', not_running: 'Not running' };

export function modelsView(app) {
  const { scope, host } = app, rail = el('div.plugins', { role: 'group', 'aria-label': 'Models' }), page = el('div.plugin-page'), results = new Map();
  const node = el('main.models', { hidden: true }, el('aside', null, rail), page);
  /** Has the service ever taken this key? A test says so, and so does a clip made since it was saved. The date it was saved stands for the key. */
  let tested = kept.read('tested') || {};
  const note = (id, saved) => { tested = { ...tested, [id]: saved }; kept.write('tested', tested); };
  const proven = c => c.type !== 'online' || !c.sign_in || Boolean(c.saved) && tested[c.id] === c.saved || [...app.jobs.values()].some(j => j.connection === c.id && j.state === 'finished' && j.started > (c.saved || ''));
  const works = c => c.state === 'ready' && c.key !== 'refused' && proven(c);
  const stateOf = c => c.key === 'refused' ? 'Key refused' : c.state === 'ready' && !proven(c) ? 'Key saved, not tested' : STATE[c.state] || c.state;
  /**
   * What someone is typing survives a redraw: the same fields are put back, so a key is never read or copied to do it.
   * `dirty` says whether there is anything to keep.
   */
  const drafts = new Map();
  function draft(key, make, dirty) {
    const old = drafts.get(key);
    if (old && dirty(old)) return old;
    const node = make();
    drafts.set(key, node);
    return node;
  }
  const link = (url, words) => /^https:\/\//i.test(url || '') && button(words, () => host.openLink?.(url), { kind: 'link', title: url, disabled: !host.openLink });

  function draw() {
    if (app.view !== 'models') return;
    app.plugin ??= app.connections[0]?.id;
    // A key that was typed and left behind does not wait in the page.
    if (page.of !== app.plugin) for (const k of drafts.keys()) if (k.startsWith('key-')) drafts.delete(k);
    const focus = document.activeElement, caret = typing(focus) && focus.type !== 'number' ? [focus.selectionStart, focus.selectionEnd] : null, on = focus?.dataset?.k, inside = node.contains(document.activeElement), pick = (id, name, note, tone) => { const b = button(name, () => { app.plugin = id; draw(); }, { key: 'plugin-' + id }); b.append(el('small' + (tone ? '.' + tone : ''), null, note)); b.setAttribute('aria-current', String(app.plugin === id)); return b; };
    rail.replaceChildren(...app.connections.map(c => pick(c.id, c.name, stateOf(c), c.key === 'refused' || c.state === 'changed' ? 'bad' : works(c) ? 'good' : '')), el('hr'), pick('limits', 'Spending limits', app.left ? `${money.show(app.left.amount, 'USD', { down: true })} left ${app.left.word}` : ''), el('span.gap'), button('Install a plugin', install, { glyph: 'plus', key: 'install', disabled: !host.choosePlugin }));
    const c = app.connection(app.plugin), here = page.of === app.plugin, top = page.scrollTop;
    page.replaceChildren(...(app.plugin === 'limits' ? limits() : c ? plugin(c) : [el('div.about-plugin', null, el('h1', null, 'No model plugins'), el('p.muted', null, 'Install one from a folder to begin.'))]));
    page.of = app.plugin; page.scrollTop = here ? top : 0;
    if (inside && on) { const back = node.querySelector(`[data-k="${CSS.escape(on)}"]`); back?.focus({ preventScroll: true }); if (caret && back && typing(back) && back.type !== 'number') back.setSelectionRange(...caret); }
  }

  /** The key goes straight from the field to the engine. It is not put in the page's data, and the field is emptied first. */
  function keyForm(c, allow) {
    const input = el('input', { type: 'password', autocomplete: 'off', spellcheck: false, maxLength: 4096, 'aria-label': `${c.name} ${c.sign_in.label}`, 'data-k': 'key', placeholder: 'Paste it here' }), wrong = el('p.bad', { hidden: true });
    input.setAttribute('autocapitalize', 'off'); input.setAttribute('data-1p-ignore', ''); input.setAttribute('data-lpignore', 'true');
    const save = button(allow ? `Allow ${c.name} and save key` : 'Save key', null, { kind: 'commit', disabled: true, key: 'save-key' });
    input.oninput = () => { save.disabled = input.value.trim().length < 8; wrong.hidden = true; };
    const form = el('form.key', null, el('label', null, c.sign_in.label), el('div.row', null, input, save), wrong);
    form.onsubmit = async e => {
      e.preventDefault();
      if (save.disabled) return;
      let once = input.value; input.value = ''; save.disabled = true;
      try {
        if (allow) await app.call('plugin-allow', { plugin: c.id, digest: c.digest });
        const sent = app.call('key-save', { plugin: c.id, key: once }); once = null;
        const kept = await sent; results.delete(c.id); replacing = null; for (const k of drafts.keys()) if (k.startsWith('key-')) drafts.delete(k); note(c.id, null);
        await app.refreshConnections(); draw(); app.announce('Key saved. Test it before you make a clip.'); if (kept?.message) app.notice(kept.message);
        scope.later('test', 30, () => node.querySelector('[data-k=test]')?.focus());
      } catch (problem) { once = null; setText(wrong, problem.message || 'The key was not saved.'); wrong.hidden = false; }
    };
    save.type = 'submit';
    return form;
  }
  let replacing = null;

  function connect(c) {
    const { name } = c, open = c.state === 'needs_permission', has = c.key !== 'none', test = results.get(c.id), hosts = list(c.key_hosts), others = c.key_hosts.filter(h => h !== c.test_host);
    if (c.type === 'comfyui') {
      const port = draft('port-' + c.id, () => { const i = el('input', { type: 'number', min: 1, max: 65535, value: c.port || 8188, 'data-k': 'port' }); i.was = i.value; return i; }, i => i.value !== i.was);
      return el('section.connect', null, el('p', null, 'Start ComfyUI yourself, then check for it here. Studio never starts it and never downloads a model.'), el('div.row', null, field('Port on this computer', port), button('Look for ComfyUI', () => app.attempt(async () => { const r = await app.call('comfy-port', { port: Number(port.value) }); results.set(c.id, { ok: r.state === 'ready', message: r.state === 'ready' ? 'ComfyUI is running.' : `Nothing answered on port ${port.value}. Start ComfyUI and look again.` }); await app.refreshConnections(); draw(); }), { kind: 'commit', key: 'look' })), test && el('p' + (test.ok ? '.good' : '.warn'), { role: 'status' }, test.message),
        c.models[0].needs_files?.length && el('p.muted', null, `This workflow needs ${list(c.models[0].needs_files)}, which you add to ComfyUI yourself.`), el('p.muted', null, 'Studio refuses workflow steps that ComfyUI marks as going online. It cannot check what other add-ons do.'));
    }
    if (c.state === 'changed') return el('section.connect', null, el('p.bad', null, "This plugin's files changed. Install it again."), button('Install a plugin', install, { kind: 'commit' }));
    const pay = c.stand_in ? el('p', null, 'This is a sample. Nothing is sent and nothing is charged.') : el('p.pay', null, `You pay ${name} directly, with your own ${name} account. Studio adds nothing and never sees your card.`);
    if (!has || replacing === c.id) return el('section.connect', null, pay, el('ol', null,
      c.links.get_key && el('li', null, el('div', null, `Make an API key in your ${name} account.`), link(c.links.get_key, c.links.get_key.replace('https://', ''))), el('li', null, el('div', null, c.links.get_key ? 'Paste it here.' : `Paste the API key from your ${name} account. This plugin gives no link to it.`), draft(['key', c.id, open, c.digest].join('-'), () => keyForm(c, open), f => f.querySelector('input').value !== ''))),
      el('p.muted', null, `Windows keeps the key locked on this computer. Studio sends it only to ${hosts}, and never shows it again.`), has && button('Keep the saved key', () => { replacing = null; draw(); }));
    const check = c.test_host && button(`Test with ${c.test_host}`, async () => { setText(check.firstChild, 'Testing'); check.disabled = true; const r = await app.attempt(() => app.call('key-test', { plugin: c.id })); if (r) results.set(c.id, r); await app.refreshConnections(); if (r) note(c.id, r.ok ? app.connection(c.id)?.saved || null : null); draw(); }, { kind: test?.ok || c.key === 'refused' ? 'solid' : 'commit', key: 'test' });
    return el('section.connect', null, pay, c.key === 'refused' && !test && el('p.bad', null, `${name} did not accept this key.`), el('div.row.wrap', null, el('span.kept', null, 'Key saved' + (c.saved ? ' ' + day(c.saved) : '')), check, button('Replace key', () => { replacing = c.id; draw(); node.querySelector('[data-k=key]')?.focus(); }, { key: 'replace' }), button('Remove', () => app.attempt(async () => { await app.call('key-remove', { plugin: c.id }); results.delete(c.id); await app.refreshConnections(); }), { key: 'remove-key' })),
      test ? el('p' + (test.ok ? '.good' : '.bad'), { role: 'status' }, test.message + (test.ok ? ' You can make clips now.' : ''), test.said && el('q', null, M.oneLine(test.said))) : el('p.muted', null, c.test_host ? `The test sends only your key, only to ${c.test_host}, and makes nothing.` + (others.length ? ` Making clips also sends it to ${list(others)}.` : '') : `${name} has no free way to test a key. Your first clip will show whether it works. Making clips sends the key to ${hosts}.`), c.key_checked === false && c.key !== 'refused' && el('div.row.wrap', null, el('span.muted', null, `This key is new. Studio makes one paid clip at a time until you compare the first charge with its own figure.`), app.firstBill(c.id) && button('Compare the charge', () => app.settleCost(app.firstBill(c.id)), { key: 'compare' })), c.key !== 'refused' && app.story && button('Back to the story', () => app.show('story'), { kind: test?.ok ? 'commit' : 'solid' }));
  }

  const opened = new Map();
  function plugin(c) {
    const { pricing } = c, parts = [el('div.plugin-head', null, el('h1', null, c.name), el('span.state' + (works(c) ? '.good' : ''), null, stateOf(c))), el('p.lead', null, c.about), el('p.muted', null, (c.included ? 'Included with Studio' : 'From a folder you chose. Studio has not checked it') + `. Version ${c.version}, by ${c.maker}.` + (c.stand_in ? ' Stand-in.' : '')), connect(c)];
    if (c.type === 'online' && c.state !== 'changed' && !c.file_hosts.length && !c.allowed_hosts.length) parts.splice(3, 0, el('p.muted', null, `${c.name} does not say in its documentation where it keeps finished clips. When the first one is ready, Studio shows you its address and downloads it after you allow that.`));
    const shown = parts;
    c.models.forEach((m, i) => {
      const parts = [];
      parts.push(el('section', null, el('h2', null, c.models.length === 1 && m.name !== c.name ? `What ${m.name} can do` : 'What it can do'), el('dl.can', null, M.abilities(m).map(([k, v]) => el('div', null, el('dt', null, k), el('dd', null, v))))));
      const known = m.prices.length > 0, clips = m.prices.map(p => clipFor(m, p.when)), even = clips.every(n => n === clips[0]);
      const need = c.type === 'online' ? M.priceNeeds(m) : null, gaps = need && need.lengths.some(s => need.sizes.some(z => need.offers(s, z) && !M.priceOf(m, need, s, z)));
      if (need && (gaps || pricing.yours)) parts.push(el('section', null, el('h2', null, 'Price'), draft(['price', c.id, m.id].join('-'), () => eachPrice(c, m, need), f => f.changed()),
        pricing?.source && el('p.muted', null, link(pricing.source, 'See prices at ' + c.name))));
      else parts.push(el('section', null, el('h2', null, 'Price'), c.type === 'comfyui' ? el('p.muted', null, 'Free here. It uses your own graphics card.') : known ? el('table.prices', null, el('thead', null, el('tr', null, el('th', null, 'For'), el('th', null, 'Price'), el('th', null, even ? `${clips[0]}-second clip` : 'Short clip'))), el('tbody', null, m.prices.map((p, i) => el('tr', null, el('th', { scope: 'row' }, priceFor(m, p.when)), el('td', null, p.charges.map(x => money.show(x.amount, pricing.currency, { exact: true }) + { output_second: ' a second', picture: ' a picture', request: ' a clip' }[x.per]).join(' and ')), el('td', null, (even ? 'about ' : `${clips[i]} seconds, about `) + money.show(p.charges.reduce((sum, x) => money.add(sum, x.per === 'output_second' ? money.times(x.amount, String(clips[i])) : x.amount), '0'), pricing.currency)))))) : el('p.warn', null, 'This plugin gives no price. Studio will not send anything until you enter one.'),
        known && c.type !== 'comfyui' && el('p.muted', null, pricing.yours ? 'Your own price.' : `Checked ${day(pricing.checked)}. ${c.name} can change it at any time.`, ' ', link(pricing.source, 'See prices at ' + c.name)), c.type !== 'comfyui' && !known && draft(['price', c.id, m.id].join('-'), () => ownPrice(c, m), f => f.querySelector('input').value !== '')));
      parts.push(el('section', null, el('h2', null, 'Rights'), el('p.muted', null, { check: `Check ${m.license.name} before you publish or sell what it makes.`, yes: `${m.license.name} allows commercial use.`, no: `${m.license.name}. Not for commercial use.` }[m.license.commercial], ' ', link(m.license.url, 'Read them'), link(c.links.privacy, 'Privacy'))));
      if (c.models.length === 1) return shown.push(...parts);
      const low = m.prices.flatMap(p => p.charges.filter(x => x.per === 'output_second').map(x => x.amount)).reduce((a, b) => a === null || money.compare(b, a) < 0 ? b : a, null);
      shown.push(el('details.model', { open: (opened.get(c.id) ?? 0) === i, ontoggle: e => { if (e.currentTarget.open) opened.set(c.id, i); }, name: 'models-' + c.id }, el('summary', null, el('strong', null, m.name), el('span.muted', null, low ? `from ${money.show(low, pricing.currency, { exact: true })} a second` : m.prices.length ? 'your own prices' : 'no price given')), parts));
    });
    if (c.unconfirmed.length) parts.push(el('section', null, el('h2', null, 'Not yet checked with the real service'), el('ul', null, c.unconfirmed.map(u => el('li', null, u)))));
    const old = app.oldKeys.filter(k => k.name === c.name || !app.connections.some(x => x.name === k.name));
    if (c.type === 'online' && old.length) parts.push(el('section', null, el('h2', null, 'Keys you no longer use'), el('p.muted', null, 'Studio refuses a shot or a link that holds one of these. Forget one only if it was ordinary text, saved by mistake.'),
      old.map(k => el('div.settle', null, el('span', null, `${k.name || 'A key from an earlier version'}${k.replaced ? ', replaced or removed ' + day(k.replaced) : ''}`), button('Forget', () => app.forget(k), { key: 'forget-' + k.id })))));
    if (c.allowed_hosts.length) parts.push(el('section', null, el('h2', null, 'Addresses you allowed'), el('p.muted', null, `Studio downloads finished clips of ${c.name} from these too, without your key.`),
      c.allowed_hosts.map(host => el('div.settle', null, el('span', null, host), button('Stop allowing', () => app.allowHost(c.id, host, false), { key: 'host-' + host, title: `Stop allowing ${host}` })))));
    if (c.calls.length) parts.push(el('section', null, el('h2', null, 'Where it connects'), receives(c)), c.included ? el('details.calls', null, el('summary', null, 'Every call it can make'), everyCall(c)) : el('section', null, el('h2', null, 'Every call it can make'), everyCall(c)));
    parts.push(el('section', null, button('Remove plugin', () => remove(c), { kind: 'quiet', key: 'remove' })));
    return [el('div.about-plugin', null, parts)];
  }
  /** A clip near 5 seconds that this price can really buy. */
  function clipFor(m, when) {
    const fits = m.modes.filter(x => (!when.mode || x.id === when.mode) && (!when.size || x.sizes.includes(when.size)) && (when.sound === undefined || x.sound === 'choice' || (x.sound === 'always') === when.sound)), mode = fits[0] || m.modes[0];
    return when.seconds ?? M.madeSeconds(mode, 5) ?? M.longest(mode);
  }
  /** What a price row is for, in words: "1080p, with sound". */
  function priceFor(m, when) {
    const options = m.modes.flatMap(x => x.options), said = Object.entries(when).map(([k, v]) => k === 'size' ? v : k === 'seconds' ? `${v} seconds` : k === 'sound' ? (v ? 'with sound' : 'without sound') : k === 'mode' ? m.modes.find(x => x.id === v)?.name.toLowerCase() || v : `${options.find(o => o.id === k)?.label.toLowerCase() || k} ${v === true ? 'on' : v === false ? 'off' : v}`).join(', ');
    return said ? said[0].toUpperCase() + said.slice(1) : 'Every clip';
  }
  function ownPrice(c, m) {
    const amount = el('input', { inputMode: 'decimal', placeholder: '0.10', 'aria-label': 'Price for each second in US dollars', 'data-k': 'own-price' }), save = button('Use this price', () => app.attempt(async () => { await app.call('price-set', { plugin: c.id, model: m.id, prices: [{ when: {}, charges: [{ per: 'output_second', amount: amount.value.trim() }] }], currency: 'USD' }); drafts.delete(['price', c.id, m.id].join('-')); await app.refreshConnections(); draw(); }), { kind: 'solid', disabled: true });
    amount.oninput = () => { save.disabled = !money.isMoney(amount.value); };
    return el('div.row', null, field('US dollars for each second', amount), save);
  }
  /** Lengths someone chose to add, by model. */
  const added = new Map();
  /** One field for each clip that has its own price. With many lengths, only those this film uses, those with a price and those added are shown. */
  function eachPrice(c, m, need) {
    const id = c.id + '/' + m.id, coin = m.prices.length && c.pricing?.currency || 'USD', { sizes, offers } = need, extra = added.get(id) || [], many = need.lengths.length > 6;
    const used = many && app.story ? app.shots().map(e => e.shot).filter(s => s.kind === 'generated' && s.target?.connection === c.id && s.target.model === m.id).map(s => M.madeSeconds(M.likelyMode(m, s, app.story), s.seconds)) : [];
    const has = s => sizes.some(z => M.priceOf(m, need, s, z)), some = need.lengths.filter(s => !many || used.includes(s) || extra.includes(s) || has(s)), lengths = some.length ? some : need.lengths.filter(s => s >= 5).slice(0, 1).concat(need.lengths).slice(0, 1);
    const long = s => s === null ? 'Each second' : `${s} seconds`, cells = [], known = m.prices.length > 0;
    const cell = (s, z) => {
      if (!offers(s, z)) return el('td.muted', null, 'Not made');
      const was = M.priceOf(m, need, s, z) || '', i = el('input', { inputMode: 'decimal', autocomplete: 'off', value: was && money.show(was, 'USD', { exact: true }).replace(/[$,]/g, ''), 'aria-label': [s && long(s), z].filter(Boolean).join(' at ') + `, price in ${coin}${s === null ? ' for each second' : ''}`, 'data-k': ['price', s, z].filter(Boolean).join('-') });
      i.was = i.value; i.when = need.when(s, z); i.clip = [s && long(s), z].filter(Boolean).join(' at '); cells.push(i); return el('td', null, i);
    };
    const table = el('table', null, el('thead', null, el('tr', null, el('th', { scope: 'col' }, need.per === 'request' ? `One clip, ${coin}` : `Price, ${coin}`), sizes.map(z => el('th', { scope: 'col' }, z || 'Price')))), el('tbody', null, lengths.map(s => el('tr', null, el('th', { scope: 'row' }, long(s)), sizes.map(z => cell(s, z))))));
    const missing = cells.filter(i => !i.value).map(i => i.clip), rest = need.lengths.filter(s => !lengths.includes(s)), save = button('Use these prices', null, { kind: 'solid', disabled: true, key: 'use-prices' });
    const form = el('form.each-price', null, el('p' + (missing.length ? '.warn' : '.muted'), null, !known ? `The price depends on ${need.lengths[0] === null ? 'size' : sizes[0] === null ? 'length' : 'length and size'}, and this plugin gives none. Studio will not send a clip until you enter its price.` : missing.length ? `Incomplete. Studio will not send ${missing.length > 3 ? 'the clips' : list(missing)} without a price.` : `Your own prices, entered ${day(c.pricing.checked)}.`), table, rest.length > 0 && el('p.muted', null, 'Studio will not send a length that is not listed here.'),
      el('div.row', null, save, rest.length > 0 && choice('Add a length', '', [['', 'Add a length'], ...rest.map(s => [String(s), long(s)])], v => { if (!v) return; added.set(id, [...extra, Number(v)]); const typed = new Map(cells.map(i => [i.dataset.k, i.value])); drafts.delete(['price', c.id, m.id].join('-')); draw(); const now = drafts.get(['price', c.id, m.id].join('-')); now?.restore(typed); })));
    form.changed = () => cells.some(i => i.value !== i.was);
    form.restore = typed => { cells.forEach(i => { if (typed.has(i.dataset.k)) i.value = typed.get(i.dataset.k); }); form.oninput(); };
    form.oninput = () => { let good = true; for (const i of cells) { const ok = !i.value.trim() || money.isMoney(i.value); i.setAttribute('aria-invalid', String(!ok)); good &&= ok; } save.disabled = !good || !form.changed(); };
    form.onsubmit = e => {
      e.preventDefault(); if (save.disabled) return;
      const prices = cells.filter(i => i.value.trim()).map(i => ({ when: i.when, charges: [{ per: need.per, amount: i.value.trim() }] }));
      app.attempt(async () => { await app.call('price-set', { plugin: c.id, model: m.id, prices, currency: coin }); drafts.delete(['price', c.id, m.id].join('-')); await app.refreshConnections(); draw(); app.announce('Prices saved.'); });
    };
    save.type = 'submit';
    return form;
  }
  const receives = p => el('dl.can', null, p.receives.map(r => el('div', null, el('dt', null, r.host), el('dd', null, r.gets))));
  /** Every call that a plugin can make, complete and as it wrote them. Studio does not say what a setting means. */
  const everyCall = p => [el('p.muted', null, 'A word in brackets is filled in from your shot.'), p.calls.map(c => el('div.call.full', null, el('h4', null, c.does), el('pre', null, M.wholeCall(c).map(line => el('div', null, line)))))];
  function remove(c) {
    const sheet = openSheet(app, `Remove ${c.name}?`);
    sheet.body.append(el('p', null, `This deletes the plugin, its key and its settings. Clips you made and the record of what you spent stay.`));
    sheet.foot.append(el('span.gap'), button('Cancel', sheet.close), button(`Remove ${c.name}`, () => app.attempt(async () => { await app.call('plugin-remove', { plugin: c.id }); app.plugin = null; sheet.close(); await app.refreshConnections(); }), { kind: 'danger' }));
  }

  function limits() {
    const m = app.money, now = m?.limits?.USD;
    if (!now) return [el('div.about-plugin', null, el('h1', null, 'Spending limits'), el('p.muted', null, 'Reading your limits'))];
    const form = draft('limits', () => limitForm(now), f => f.inputs.some(i => i.value !== i.was));
    const row = (k, v) => el('div', null, el('dt', null, k), el('dd', null, money.show(v, 'USD'))), jobs = [...app.jobs.values()], open = jobs.filter(app.due), older = m.unsettled?.USD?.day || '0';
    const gone = jobs.filter(j => !app.due(j) && (j.cost.entered !== null && j.offers.length || app.canFetch(j)));
    const line = (j, text, ...acts) => el('div.settle', null, el('span', null, el('strong', null, 'Shot ' + (app.entry(j.shot)?.shot.number || 'removed')), ` ${text}`), el('div.acts', null, app.canAsk(j) && button(app.lost(j) || app.canFetch(j) ? 'Check again' : 'Ask for the bill', () => app.askAgain(j), { key: 'ask-' + j.id }), acts));
    const cost = (j, label) => button(label, () => app.settleCost(j), { key: 'settle-' + j.id });
    const settle = j => line(j, [money.trail(j, app.serviceOf(j)), app.due(j).text].filter(Boolean).join(' '), cost(j, app.due(j).label), app.wayBack(j));
    const past = j => j.cost.entered === null ? line(j, `Made at ${app.serviceOf(j)}, but not in Studio.`) : line(j, money.told(j), cost(j, 'Change it'));
    return [el('div.about-plugin', null, el('h1', null, 'Spending limits'), el('p.lead', null, 'Studio stops before a request that would pass one of these, across all your models.'), form, el('section', null, el('h2', null, 'So far'), el('dl.can', null, row('Counted today', m.spent.USD?.day || '0'), row('Held for clips not finished', m.reserved.USD || '0'), money.compare(older, '0') > 0 && row('Held from earlier days', older), row('Counted this month', m.spent.USD?.month || '0')), [...app.jobs.values()].some(j => j.unsaved) && el('p.warn', null, money.UNSAVED), open.slice(0, 50).map(settle), open.length > 50 && el('p.muted', null, `And ${open.length - 50} more after these.`)), gone.slice(-20).map(past), el('p.muted', null, 'Studio limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more. The usage page of the service is the real bill. Set a limit there too if it has one.'))];
  }
  function limitForm(now) {
    const inputs = [['request', 'One clip'], ['day', 'Each day'], ['month', 'Each month']].map(([k, name]) => { const i = el('input', { inputMode: 'decimal', value: now[k], 'data-k': 'limit-' + k, 'aria-label': `${name}, US dollars` }); i.k = k; i.was = now[k]; return [name, i]; }), wrong = el('p.bad', { hidden: true }), save = button('Save limits', null, { kind: 'commit', disabled: true, key: 'save-limits' });
    const form = el('form.limits', null, el('div.trio', null, inputs.map(([name, i]) => field(name + ', $', i))), wrong, save);
    save.type = 'submit'; form.inputs = inputs.map(([, i]) => i);
    form.oninput = () => { const ok = inputs.every(([, i]) => money.isMoney(i.value)); inputs.forEach(([, i]) => i.setAttribute('aria-invalid', String(!money.isMoney(i.value)))); wrong.hidden = ok; setText(wrong, 'Use an amount such as 10.00.'); save.disabled = !ok || inputs.every(([, i]) => i.value === i.was); };
    form.onsubmit = async e => { e.preventDefault(); await app.attempt(async () => { await app.call('limits-set', { limits: { ...app.money.limits, USD: Object.fromEntries(inputs.map(([, i]) => [i.k, i.value.trim()])) } }); drafts.delete('limits'); app.money = await app.call('limits'); app.emit('money'); draw(); app.announce('Limits saved.'); }); };
    return form;
  }

  async function install() {
    const folder = await app.attempt(() => host.choosePlugin());
    if (!folder) return;
    const got = await app.attempt(() => app.call('plugin-inspect', { folder }));
    if (!got) return;
    const { plugin: p, changes, warnings, digest } = got, old = app.connection(p.id), sheet = openSheet(app, `${old ? 'Update' : 'Install'} ${p.name}?`);
    const go = button(old ? 'Allow and update' : 'Install', () => app.attempt(async () => { go.disabled = true; try { await app.call('plugin-install', { folder, digest }); } finally { go.disabled = false; } app.plugin = p.id; sheet.close(); await app.refreshConnections(); draw(); }), { kind: 'commit' });
    sheet.body.append(el('p', null, p.about), el('p.muted', null, `Version ${p.version}, by ${p.maker}. From a folder you chose. Studio has not checked it.`), ...warnings.map(w => el('p.warn', null, w)),
      ...(changes.length ? [el('table.compare', null, el('thead', null, el('tr', null, el('th'), el('th', null, 'Now'), el('th', null, 'New'))), el('tbody', null, changes.map(c => el('tr', null, el('th', null, c.what), el('td', null, String(c.old)), el('td', null, String(c.new))))))] : []),
      el('h3', null, 'It may connect to'), receives(p), el('h3', null, 'What a clip costs'), el('p.muted', null, p.bills), el('h3', null, 'Every call it can make'), el('p', null, 'The plugin, not Studio, decides what is ordered.'), ...everyCall(p).flat());
    sheet.foot.append(el('span.gap'), button('Cancel', sheet.close), go);
  }
  /** News from the engine waits while someone types here. Their own actions draw at once. */
  const soon = () => { if (app.view === 'models') scope.frame('models', () => { if (page.contains(document.activeElement) && typing(document.activeElement) || node.querySelector(':active')) scope.later('models', 700, soon); else draw(); }); };
  app.on('view', () => { if (app.view === 'models') { page.of = null; draw(); } else { for (const k of drafts.keys()) if (k.startsWith('key-')) drafts.delete(k); } });
  app.on('models', soon); app.on('money', soon);
  return { node };
}
