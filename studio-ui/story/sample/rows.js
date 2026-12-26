/** A body, a query or headers as the engine lists them: `[[place, ...], JSON text or { blank }]` for each value. */
export function rows(value, at = []) {
  const one = v => [[at, v]], inside = value && typeof value === 'object';
  if (inside && '$' in value) return one({ blank: value.$, ...(value.map && { map: Object.entries(value.map).map(([k, v]) => [k, JSON.stringify(v)]) }) });
  if (inside && '$picture' in value) return one({ blank: `picture: ${value.$picture}` });
  if (inside && '$if' in value) return rows(value.then, [...at, { when: value.$if }]);
  if (inside && '$each' in value) return rows(value.item, [...at, { each: value.$each }]);
  if (inside && Object.keys(value).length) return Object.entries(value).flatMap(([k, v]) => rows(v, [...at, Array.isArray(value) ? Number(k) : k]));
  return at.length ? one(JSON.stringify(value)) : [];
}
