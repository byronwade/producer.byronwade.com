// Runs inside the hidden browser that a film job starts. Draws the frames it is asked for and hands them back.
import { createFilm } from './film.js';
import { device } from './space.js';
import { shaderDevice } from './vgpu.js';
import { inspect } from './inspect.js';

const at = new URLSearchParams(location.search).get('key');
const send = async (path, body) => {
  const reply = await fetch(`/${at}/${path}`, { method: 'POST', body });
  if (!reply.ok) throw new Error('The job stopped listening');
};
try {
  const { film, parts } = await (await fetch(`/${at}/work`)).json();
  const spent = { ready: 0, draw: 0, read: 0, wait: 0, slowest: 0 }, timed = (name, from) => { const ms = performance.now() - from; spent[name] += ms; return ms; };
  let from = performance.now();
  const made = await createFilm(film, { base: './', picture: id => `/${at}/picture/${id}` });
  timed('ready', from);
  for (const { id, frames, check } of parts) {
    const seen = inspect(film);
    const checks = new Set(check);
    let sent = Promise.resolve();
    for (const n of frames) {
      from = performance.now();
      seen.frame(n, made.draw(n));
      spent.slowest = Math.max(spent.slowest, timed('draw', from));
      from = performance.now();
      const pixels = made.g.getImageData(0, 0, made.W, made.H).data;
      timed('read', from);
      if (checks.has(n)) seen.words(n, made, pixels);
      from = performance.now();
      await sent;
      timed('wait', from);
      sent = send(`frame/${n}`, pixels);
    }
    await sent;
    await send(`part/${id}`, JSON.stringify({ words: seen.result() }));
  }
  const drawnBy = device() || shaderDevice();
  made.dispose?.();
  await send('done', JSON.stringify({ spent, drawn_by: drawnBy, browser: navigator.userAgent.match(/(?:Edg|Chrome)\/[\d.]+/g)?.at(-1) ?? null }));
} catch (error) {
  await send('failed', String(error?.stack ?? error)).catch(() => {});
}
