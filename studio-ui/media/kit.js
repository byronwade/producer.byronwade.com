// Small shared parts: elements, time, clean-up, menus and one virtual list.

const SVG = 'http://www.w3.org/2000/svg';
const ICONS = {
  play: 'M7 4.5v15l12-7.5z',
  pause: 'M8 5v14M16 5v14',
  search: 'M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-4-4',
  chevron: 'M7 10l5 5 5-5',
  back: 'M14 6l-6 6 6 6',
  undo: 'M9 5L4 10l5 5M4 10h10a5 5 0 0 1 0 10h-3',
  redo: 'M15 5l5 5-5 5M20 10H10a5 5 0 0 0 0 10h3',
  close: 'M6 6l12 12M18 6L6 18',
  sound: 'M5 9.5v5h3.5l4.5 4v-13l-4.5 4zM16.5 9a4 4 0 0 1 0 6',
  muted: 'M5 9.5v5h3.5l4.5 4v-13l-4.5 4zM17 10l4 4M21 10l-4 4',
  safe: 'M4 6h16v12H4zM7 9h10v6H7z',
  minus: 'M6 12h12',
  plus: 'M6 12h12M12 6v12',
};

export function icon(name) {
  const svg = document.createElementNS(SVG, 'svg');
  const path = document.createElementNS(SVG, 'path');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  svg.classList.add('icon');
  path.setAttribute('d', ICONS[name]);
  if (name === 'play') path.setAttribute('fill', 'currentColor');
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
  node.append(...children.flat().filter(c => c !== null && c !== undefined && c !== false));
  return node;
}

export function button(label, action, { kind = '', glyph, title, pressed, disabled, hideLabel } = {}) {
  const node = el('button' + (kind ? '.' + kind : ''), { title: title || (hideLabel ? label : undefined), disabled });
  if (glyph) node.append(icon(glyph));
  if (hideLabel) node.setAttribute('aria-label', label);
  else node.append(el('span', null, label));
  if (pressed !== undefined) node.setAttribute('aria-pressed', String(pressed));
  node.onclick = action;
  return node;
}

/** Lower case without accents, so "cafe" finds "Café". */
export const fold = text => { const low = text.toLowerCase(); return /[^\x00-\x7f]/.test(low) ? low.normalize('NFD').replace(/\p{M}/gu, '') : low; };
export const setText = (node, text) => { if (node.textContent !== text) node.textContent = text; };
export const clamp = (n, low, high) => Math.max(low, Math.min(high, n));
export const plural = (n, one, many = one + 's') => n.toLocaleString() + ' ' + (n === 1 ? one : many);
export const baseName = path => String(path || '').split(/[\\/]/).pop();
export const folderOf = path => String(path || '').replace(/[\\/][^\\/]*$/, '');

export function clock(seconds, places = 0) {
  if (!Number.isFinite(seconds)) return '--:--';
  const unit = 10 ** places, whole = Math.round(Math.max(0, seconds) * unit) / unit;
  const h = Math.floor(whole / 3600), m = Math.floor(whole / 60) % 60;
  const s = (whole % 60).toFixed(places).padStart(places ? 3 + places : 2, '0');
  return (h ? h + ':' + String(m).padStart(2, '0') : m) + ':' + s;
}

/** Read 1:02.5, 62.5 or 0:01:02.5. Anything else is NaN. */
export function readClock(text) {
  const parts = String(text).trim().split(':');
  if (parts.length > 3 || parts.some(p => !/^\d+(\.\d+)?$/.test(p))) return NaN;
  return parts.reduce((total, part) => total * 60 + Number(part), 0);
}

export function size(bytes) {
  if (!Number.isFinite(bytes)) return '';
  for (const [unit, name] of [[1e12, 'TB'], [1e9, 'GB'], [1e6, 'MB'], [1e3, 'KB']]) {
    if (bytes >= unit) return (bytes / unit).toFixed(bytes / unit < 10 ? 1 : 0) + ' ' + name;
  }
  return bytes + ' B';
}

/** Owns every listener, timer, frame and observer, so one call ends them all. */
export class Scope {
  #controller = new AbortController();
  #frames = new Map();
  #timers = new Set();
  #ends = new Set();
  get signal() { return this.#controller.signal; }
  get ended() { return this.signal.aborted; }
  on(target, type, action, options) {
    target.addEventListener(type, action, { ...options, signal: this.signal });
  }
  /** Run once in the next frame, however often it is asked for. */
  frame(key, action) {
    if (this.ended || this.#frames.has(key)) return;
    this.#frames.set(key, requestAnimationFrame(time => { this.#frames.delete(key); action(time); }));
  }
  stopFrame(key) {
    cancelAnimationFrame(this.#frames.get(key));
    this.#frames.delete(key);
  }
  after(ms, action) {
    if (this.ended) return 0;
    const id = setTimeout(() => { this.#timers.delete(id); action(); }, ms);
    this.#timers.add(id);
    return id;
  }
  cancel(id) { clearTimeout(id); this.#timers.delete(id); }
  resize(node, action) {
    const observer = new ResizeObserver(action);
    observer.observe(node);
    this.onEnd(() => observer.disconnect());
  }
  onEnd(action) { this.#ends.add(action); return () => this.#ends.delete(action); }
  end() {
    if (this.ended) return;
    this.#controller.abort();
    this.#frames.forEach(id => cancelAnimationFrame(id));
    this.#timers.forEach(clearTimeout);
    this.#ends.forEach(action => action());
    this.#frames.clear(); this.#timers.clear(); this.#ends.clear();
  }
}

/** Loads pictures a few at a time and forgets the oldest. */
export class Pictures {
  #kept = new Map();
  #waiting = [];
  #busy = 0;
  constructor(scope, address) { this.scope = scope; this.address = address; scope.onEnd(() => { this.#waiting = []; this.#kept.clear(); }); }
  /** The picture if it is ready, otherwise undefined and `done` runs later. */
  get(path, time, done) {
    const key = path + '|' + (time ?? '');
    const kept = this.#kept.get(key);
    if (kept) {
      this.#kept.delete(key); this.#kept.set(key, kept);
      if (kept.image) return kept.image;
      if (!kept.failed) kept.done.add(done);
      return undefined;
    }
    const entry = { key, path, time, done: new Set([done]) };
    this.#kept.set(key, entry);
    this.#waiting.push(entry);
    if (this.#waiting.length > 60) this.#kept.delete(this.#waiting.shift().key);
    if (this.#kept.size > 400) this.#kept.delete(this.#kept.keys().next().value);
    this.#next();
    return undefined;
  }
  /** The picture only if it is already here. */
  peek(path, time) { return this.#kept.get(path + '|' + (time ?? ''))?.image; }
  async #next() {
    if (this.#busy >= 4 || this.scope.ended) return;
    const entry = this.#waiting.pop();
    if (!entry) return;
    this.#busy++;
    try {
      const url = await this.address(entry.path, { kind: 'thumb', time: entry.time });
      if (!url) throw 0;
      const image = new Image();
      image.src = url;
      await image.decode();
      entry.image = image;
      if (!this.scope.ended) entry.done.forEach(done => done(image));
    } catch { entry.failed = true; }
    this.#busy--;
    this.#next();
  }
}

let menuCount = 0;
/** One menu at a time. Items: {label, hint, checked, disabled, danger, action} {heading} or 'rule'. */
export function openMenu(app, anchor, items, { label, align = 'left' } = {}) {
  app.closeMenu?.();
  const { scope, root } = app;
  const box = el('div.menu', { role: 'menu', 'aria-label': label || anchor.textContent, id: 'media-menu-' + ++menuCount });
  const close = (focus = true) => {
    if (!box.isConnected) return;
    box.remove(); stop.abort();
    anchor.setAttribute('aria-expanded', 'false');
    app.closeMenu = null;
    if (focus) anchor.focus({ preventScroll: true });
  };
  const stop = new AbortController();
  for (const item of items) {
    if (item === 'rule') { box.append(el('hr')); continue; }
    if (item.heading) { box.append(el('p.menu-head', { role: 'presentation' }, item.heading)); continue; }
    const node = el('button' + (item.danger ? '.danger' : ''), {
      role: item.checked === undefined ? 'menuitem' : 'menuitemradio', disabled: item.disabled, tabIndex: -1,
      'aria-checked': item.checked === undefined ? undefined : String(item.checked),
    }, el('span.name', null, item.label), item.count !== undefined && el('small', null, item.count), item.hint && el('span.hint', null, item.hint));
    node.onclick = () => { close(); item.action(); };
    box.append(node);
  }
  root.append(box);
  const a = anchor.getBoundingClientRect(), r = root.getBoundingClientRect(), b = box.getBoundingClientRect();
  const x = align === 'right' ? a.right - b.width : a.left;
  const below = a.bottom + 4 + b.height <= r.bottom - 6;
  box.style.left = clamp(x, r.left + 6, r.right - b.width - 6) - r.left + 'px';
  box.style.top = Math.max(6, (below ? a.bottom + 4 : a.top - b.height - 4) - r.top) + 'px';
  anchor.setAttribute('aria-expanded', 'true');
  const nodes = [...box.querySelectorAll('button:not(:disabled)')];
  (nodes.find(n => n.getAttribute('aria-checked') === 'true') || nodes[0])?.focus();
  const signal = AbortSignal.any([scope.signal, stop.signal]);
  box.addEventListener('keydown', e => {
    const at = nodes.indexOf(document.activeElement);
    const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: -1 }[e.key];
    if (next !== undefined) nodes.at(next % nodes.length)?.focus();
    else if (e.key === 'Escape') close();
    else if (e.key === 'Tab') close();
    else if (e.key.length === 1 && e.key !== ' ') nodes.find((n, i) => i > at && n.textContent.toLowerCase().startsWith(e.key))?.focus();
    else return;
    if (e.key !== 'Tab') e.preventDefault();
    e.stopPropagation();
  }, { signal });
  document.addEventListener('pointerdown', e => { if (!box.contains(e.target) && !anchor.contains(e.target)) close(false); }, { signal, capture: true });
  app.closeMenu = close;
  return close;
}

let listCount = 0;
/**
 * A listbox that only keeps the rows on screen. Rows have one fixed height and are reused.
 * make() builds an empty row, fill(row, index) sets it.
 */
export class List {
  constructor(scope, { label, rowHeight, make, fill, onPick, onOpen, onKey, multiple = false }) {
    Object.assign(this, { scope, rowHeight, make, fill, onPick, onOpen, multiple });
    this.id = 'media-list-' + ++listCount;
    this.count = 0; this.active = -1; this.anchor = -1; this.chosen = new Set(); this.rows = new Map(); this.spare = []; this.height = 0;
    this.space = el('div.space', { role: 'presentation' });
    this.node = el('div.list', { role: 'listbox', tabIndex: 0, 'aria-label': label }, this.space);
    if (multiple) this.node.setAttribute('aria-multiselectable', 'true');
    scope.on(this.node, 'scroll', () => scope.frame(this, () => this.draw()), { passive: true });
    scope.on(this.node, 'click', e => {
      const row = e.target.closest('[role=option]');
      if (row) this.pick(row.index, { extend: e.shiftKey, toggle: e.ctrlKey || e.metaKey });
    });
    scope.on(this.node, 'dblclick', e => { const row = e.target.closest('[role=option]'); if (row) this.onOpen?.(row.index); });
    scope.on(this.node, 'keydown', e => {
      if (e.target !== this.node) return;
      const page = Math.max(1, Math.floor(this.height / rowHeight) - 1);
      const to = { ArrowDown: this.active + 1, ArrowUp: this.active - 1, PageDown: this.active + page, PageUp: this.active - page, Home: 0, End: this.count - 1 }[e.key];
      if (to !== undefined && !e.altKey && !e.ctrlKey) this.pick(clamp(to, 0, this.count - 1), { extend: e.shiftKey });
      else if (e.key === 'Enter' && this.active >= 0) this.onOpen?.(this.active);
      else if (multiple && e.key === 'a' && (e.ctrlKey || e.metaKey)) this.choose(0, this.count - 1);
      else if (!onKey?.(e)) return;
      e.preventDefault(); e.stopPropagation();
    });
    // The list measures itself here, so scrolling never has to.
    scope.resize(this.node, entries => { this.height = entries[0].contentRect.height; if (this.waiting && this.height) { this.waiting = false; if (this.active >= 0) this.reveal(this.active); } this.draw(); });
  }
  /** New contents. Every row is filled again. */
  set(count, active = this.active) {
    this.count = count; this.active = Math.min(active, count - 1);
    this.chosen = new Set(this.active < 0 ? [] : [this.active]); this.anchor = this.active;
    this.space.style.height = count * this.rowHeight + 'px';
    this.refresh();
  }
  refresh() { this.stale = true; this.draw(); }
  choose(from, to) {
    if (this.count < 1) return;
    this.chosen = new Set();
    for (let i = from; i <= to; i++) this.chosen.add(i);
    this.active = to; this.refresh(); this.onPick?.(to, this.chosen);
  }
  pick(index, { extend, toggle, quiet } = {}) {
    if (index < 0 || index >= this.count) return;
    if (this.multiple && toggle) {
      if (this.chosen.size > 1 && this.chosen.delete(index)) {
        // The row that stays current is always one that is still chosen.
        if (!this.chosen.has(this.active)) this.active = [...this.chosen].at(-1);
        this.anchor = this.active; this.refresh(); this.onPick?.(this.active, this.chosen);
        return;
      }
      this.chosen.add(index); this.anchor = index;
    } else if (this.multiple && extend && this.anchor >= 0) {
      this.chosen = new Set();
      for (let i = Math.min(this.anchor, index); i <= Math.max(this.anchor, index); i++) this.chosen.add(i);
    } else { this.chosen = new Set([index]); this.anchor = index; }
    this.active = index;
    this.reveal(index);
    this.refresh();
    if (!quiet) this.onPick?.(index, this.chosen);
  }
  reveal(index) {
    if (!this.height) { this.waiting = true; return; }
    const top = index * this.rowHeight, now = this.node.scrollTop;
    if (top < now) this.node.scrollTop = top;
    else if (top + this.rowHeight > now + this.height) this.node.scrollTop = top + this.rowHeight - this.height;
  }
  draw() {
    if (!this.height) return;
    const from = Math.max(0, Math.floor(this.node.scrollTop / this.rowHeight) - 3);
    const to = Math.min(this.count, from + Math.ceil(this.height / this.rowHeight) + 6);
    const keep = i => (i >= from && i < to) || (i === this.active && i < this.count);
    for (const [i, row] of this.rows) if (!keep(i)) { this.rows.delete(i); this.spare.push(row); }
    const place = i => {
      let row = this.rows.get(i);
      if (row && !this.stale) return;
      if (!row) {
        row = this.spare.pop();
        if (!row) { row = this.make(); row.classList.add('row'); row.setAttribute('role', 'option'); this.space.append(row); }
        row.style.transform = `translateY(${i * this.rowHeight}px)`;
        row.hidden = false;
        this.rows.set(i, row);
        row.index = i;
        row.id = this.id + '-' + i;
        row.setAttribute('aria-posinset', i + 1);
      }
      row.setAttribute('aria-setsize', this.count);
      row.setAttribute('aria-selected', String(this.chosen.has(i)));
      row.classList.toggle('active', i === this.active);
      this.fill(row, i);
    };
    for (let i = from; i < to; i++) place(i);
    if (this.active >= 0 && this.active < this.count) place(this.active);
    this.stale = false;
    for (const row of this.spare) if (!row.hidden) { row.hidden = true; row.removeAttribute('id'); }
    if (this.active >= 0) this.node.setAttribute('aria-activedescendant', this.id + '-' + this.active);
    else this.node.removeAttribute('aria-activedescendant');
  }
}
