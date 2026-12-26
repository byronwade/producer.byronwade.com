// Small shared parts: elements, clean-up, menus, sheets and dragging.

const SVG = 'http://www.w3.org/2000/svg';
const ICONS = {
  play: 'M7 4.5v15l12-7.5z', pause: 'M8 5v14M16 5v14', close: 'M6 6l12 12M18 6L6 18', chevron: 'M7 10l5 5 5-5', back: 'M14 6l-6 6 6 6',
  undo: 'M9 5L4 10l5 5M4 10h10a5 5 0 0 1 0 10h-3', redo: 'M15 5l5 5-5 5M20 10H10a5 5 0 0 0 0 10h3',
  more: 'M5 12h.01M12 12h.01M19 12h.01', plus: 'M6 12h12M12 6v12', minus: 'M6 12h12', check: 'M5 12.5l4.5 4.5L19 7.5', keys: 'M3 7h18v10H3zM7 10.5h.01M11 10.5h.01M15 10.5h.01M8 14h8',
};

export function icon(name) {
  const svg = document.createElementNS(SVG, 'svg'), path = document.createElementNS(SVG, 'path');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  svg.classList.add('icon');
  path.setAttribute('d', ICONS[name]);
  if (name === 'play') path.setAttribute('fill', 'currentColor');
  if (name === 'more') path.setAttribute('stroke-width', '2.6');
  svg.append(path);
  return svg;
}

/** el('p.note', {title}, 'text', child). Text always goes in as text, never as markup. */
export function el(what, props, ...children) {
  const [tag, ...classes] = what.split('.');
  const node = document.createElement(tag || 'div');
  if (classes.length) node.className = classes.join(' ');
  if (tag === 'button') node.type = 'button';
  for (const [key, value] of Object.entries(props || {})) {
    if (value === undefined || value === null) continue;
    if (key in node && !key.includes('-')) node[key] = value;
    else node.setAttribute(key, value);
  }
  node.append(...children.flat(2).filter(c => c !== null && c !== undefined && c !== false));
  return node;
}

export function button(label, action, { kind = '', glyph, title, pressed, disabled, hideLabel, key, after } = {}) {
  const node = el('button' + (kind ? '.' + kind : ''), { title: title || (hideLabel ? label : undefined), disabled, 'data-k': key });
  if (glyph) node.append(icon(glyph));
  if (hideLabel) node.setAttribute('aria-label', label);
  else node.append(el('span', null, label));
  if (after) node.append(icon(after));
  if (pressed !== undefined) node.setAttribute('aria-pressed', String(pressed));
  node.onclick = action;
  return node;
}

/** A labeled choice. Options are [value, name] pairs, or {group, options}. */
export function choice(label, value, options, onPick, { key = label, disabled, title } = {}) {
  const one = ([v, name, off]) => el('option', { value: v, disabled: off }, name);
  const node = el('select', { 'aria-label': label, 'data-k': key, disabled, title });
  node.append(...options.map(o => o.group ? el('optgroup', { label: o.group }, o.options.map(one)) : one(o)));
  node.value = value ?? '';
  if (node.selectedIndex < 0) { node.prepend(el('option', { value: value ?? '' }, value ? String(value) : 'Choose')); node.selectedIndex = 0; }
  node.onchange = () => onPick(node.value);
  return node;
}
export const field = (label, control, help) => el('label.field', null, el('span', null, label), control, help && el('small', null, help));

export const setText = (node, text) => { if (node.textContent !== text) node.textContent = text; };
export const clamp = (n, low, high) => Math.max(low, Math.min(high, n));
export const plural = (n, one, many = one + 's') => n.toLocaleString('en-US') + ' ' + (n === 1 ? one : many);
export const list = words => words.length < 3 ? words.join(' and ') : words.slice(0, -1).join(', ') + ' and ' + words.at(-1);
export function clock(seconds, places = 0) {
  const unit = 10 ** places, whole = Math.floor(Math.max(0, seconds) * unit + 1e-6) / unit, m = Math.floor(whole / 60);
  return (m >= 60 ? Math.floor(m / 60) + ':' + String(m % 60).padStart(2, '0') : m) + ':' + (whole % 60).toFixed(places).padStart(places ? 3 + places : 2, '0');
}
export const size = bytes => bytes >= 1e6 ? (bytes / 1e6).toFixed(1) + ' MB' : Math.max(1, Math.round(bytes / 1e3)) + ' KB';
export const day = iso => iso ? new Date(iso).toLocaleDateString('en-US', { month: 'long', day: 'numeric', year: 'numeric', timeZone: 'UTC' }) : '';
/** A time to act on: the hour, and the day too when it is not today. `full` always names the day. */
export function moment(iso, { full = false, now = Date.now() } = {}) {
  const at = new Date(iso), day = full || at.toDateString() !== new Date(now).toDateString();
  return at.toLocaleString('en-US', { ...(day && { month: 'long', day: 'numeric' }), hour: 'numeric', minute: '2-digit' });
}
export const typing = node => node instanceof HTMLElement && (node.tagName === 'TEXTAREA' || node.tagName === 'INPUT' && !['checkbox', 'radio'].includes(node.type));

/** Small facts kept between visits, such as a message you closed. Never a key, a path or a story. */
export const kept = {
  read(name) { try { return JSON.parse(localStorage.getItem('story-' + name)) ?? null; } catch { return null; } },
  write(name, value) { try { localStorage.setItem('story-' + name, JSON.stringify(value)); } catch { /* It lasts until the page closes. */ } },
};

/** Owns every listener, timer, frame and observer, so one call ends them all. */
export class Scope {
  #controller = new AbortController();
  #frames = new Map();
  #timers = new Map();
  #ends = new Set();
  get signal() { return this.#controller.signal; }
  get ended() { return this.signal.aborted; }
  on(target, type, action, options) { target.addEventListener(type, action, { ...options, signal: this.signal }); }
  /** Run once in the next frame, however often it is asked for. */
  frame(key, action) {
    if (this.ended || this.#frames.has(key)) return;
    this.#frames.set(key, requestAnimationFrame(time => { this.#frames.delete(key); action(time); }));
  }
  stopFrame(key) { cancelAnimationFrame(this.#frames.get(key)); this.#frames.delete(key); }
  /** One timer for each key. Asking again starts it over. */
  later(key, ms, action) {
    this.cancel(key);
    if (!this.ended) this.#timers.set(key, setTimeout(() => { this.#timers.delete(key); action(); }, ms));
  }
  cancel(key) { clearTimeout(this.#timers.get(key)); this.#timers.delete(key); }
  resize(node, action) {
    const observer = new ResizeObserver(action);
    observer.observe(node);
    this.#ends.add(() => observer.disconnect());
  }
  onEnd(action) { this.#ends.add(action); }
  end() {
    if (this.ended) return;
    this.#controller.abort();
    this.#frames.forEach(id => cancelAnimationFrame(id));
    this.#timers.forEach(id => clearTimeout(id));
    this.#ends.forEach(action => action());
  }
}

/** One menu at a time. Items: {label, hint, checked, disabled, danger, action}, {heading} or 'rule'. */
export function openMenu(app, anchor, items, { label, align = 'left' } = {}) {
  const same = app.menuFrom === anchor;
  app.closeMenu?.(false);
  if (same) return;
  const { root } = app, stop = new AbortController();
  const box = el('div.menu', { role: 'menu', 'aria-label': label || anchor.textContent });
  const close = (focus = true) => {
    stop.abort(); box.remove();
    anchor.setAttribute('aria-expanded', 'false');
    app.closeMenu = app.menuFrom = null;
    if (focus) anchor.focus({ preventScroll: true });
  };
  for (const item of items.filter(Boolean)) {
    if (item === 'rule') { box.append(el('hr')); continue; }
    if (item.heading) { box.append(el('p', { role: 'presentation' }, item.heading)); continue; }
    const radio = item.checked !== undefined;
    const node = el('button' + (item.danger ? '.danger' : ''), { role: radio ? 'menuitemcheckbox' : 'menuitem', disabled: item.disabled, tabIndex: -1, 'aria-checked': radio ? String(item.checked) : undefined },
      el('span', null, item.label), item.hint && el('small', null, item.hint), item.checked && icon('check'));
    node.onclick = () => { close(); item.action(); };
    box.append(node);
  }
  root.append(box);
  const a = anchor.getBoundingClientRect(), r = root.getBoundingClientRect(), b = box.getBoundingClientRect();
  const below = a.bottom + 4 + b.height <= r.bottom - 6;
  box.style.left = clamp(align === 'right' ? a.right - b.width : a.left, r.left + 6, r.right - b.width - 6) - r.left + 'px';
  box.style.top = Math.max(6, (below ? a.bottom + 4 : a.top - b.height - 4) - r.top) + 'px';
  anchor.setAttribute('aria-expanded', 'true');
  const nodes = [...box.querySelectorAll('button:not(:disabled)')];
  nodes[0]?.focus({ preventScroll: true });
  const signal = AbortSignal.any([app.scope.signal, stop.signal]);
  box.addEventListener('keydown', e => {
    e.stopPropagation();
    const at = nodes.indexOf(document.activeElement), to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: -1 }[e.key];
    if (to !== undefined) nodes.at(to % nodes.length)?.focus();
    else if (e.key === 'Escape' || e.key === 'Tab') close();
    else if (/^\S$/.test(e.key)) (nodes.find((n, i) => i > at && n.textContent.toLowerCase().startsWith(e.key)) || nodes.find(n => n.textContent.toLowerCase().startsWith(e.key)))?.focus();
    else return;
    e.preventDefault();
  }, { signal });
  document.addEventListener('pointerdown', e => { if (!box.contains(e.target) && !anchor.contains(e.target)) close(false); }, { signal, capture: true });
  app.closeMenu = close; app.menuFrom = anchor;
}

/** A dialog for one transaction. fill(sheet) may run again when its contents change. */
export function openSheet(app, title, { wide = false, onClose } = {}) {
  app.closeMenu?.(false);
  app.sheet?.close();
  const from = document.activeElement, heading = el('h2', null, title), body = el('div.sheet-body'), foot = el('footer');
  const node = el('dialog' + (wide ? '.wide' : ''), { 'aria-label': title }, el('header', null, heading, button('Close', () => node.close(), { glyph: 'close', hideLabel: true })), body, foot);
  const sheet = { node, body, foot, open: true, title: text => { setText(heading, text); node.setAttribute('aria-label', text); }, close: () => node.close() };
  node.addEventListener('close', () => { sheet.open = false; node.remove(); if (app.sheet === sheet) app.sheet = null; onClose?.(); if (from?.isConnected) from.focus({ preventScroll: true }); });
  node.addEventListener('pointerdown', e => { if (e.target === node) node.close(); });
  node.addEventListener('keydown', e => e.stopPropagation());
  app.root.append(node);
  app.sheet = sheet;
  node.showModal();
  node.tabIndex = -1; node.focus();
  return sheet;
}

/**
 * Pointer dragging, because the Windows app window keeps the browser's own drag and drop for files.
 * A short press stays a click. over(x, y) runs while moving and drop(x, y) at the end.
 */
export function dragFrom(scope, node, { find, label, over, drop, end }) {
  scope.on(node, 'pointerdown', e => {
    const item = e.button === 0 && !e.target.closest('input,select,textarea,.no-drag') && find(e);
    if (!item) return;
    const x = e.clientX, y = e.clientY, stop = new AbortController(), signal = AbortSignal.any([scope.signal, stop.signal]);
    let ghost = null;
    const done = () => { stop.abort(); ghost?.remove(); end?.(); };
    document.addEventListener('pointermove', m => {
      if (!ghost) {
        if (Math.hypot(m.clientX - x, m.clientY - y) < 6) return;
        ghost = el('div.drag-ghost', null, label(item));
        node.closest('.story').append(ghost);
      }
      m.preventDefault();
      const r = ghost.parentNode.getBoundingClientRect();
      ghost.style.transform = `translate(${m.clientX - r.left + 12}px,${m.clientY - r.top + 10}px)`;
      over(m.clientX, m.clientY, item);
    }, { signal });
    document.addEventListener('pointerup', u => {
      const moved = Boolean(ghost);
      if (moved) {
        node.addEventListener('click', c => { c.stopPropagation(); c.preventDefault(); }, { capture: true, once: true, signal: AbortSignal.timeout(60) });
        drop(u.clientX, u.clientY, item);
      }
      done();
    }, { signal });
    document.addEventListener('pointercancel', done, { signal });
    document.addEventListener('keydown', k => { if (k.key === 'Escape' && ghost) { k.stopPropagation(); done(); } }, { signal, capture: true });
  });
}
