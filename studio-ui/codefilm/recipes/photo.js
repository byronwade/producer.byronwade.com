// A picture with depth: the subject, cut out, moves a little more than what is behind it.
import { clamp } from '../kit.js';
import { heading } from './map.js';

export default function photo(s, g) {
  const { picture, cutout, focus, caption, note } = s.set, { W, H } = s, back = s.pictures[picture], front = cutout && s.pictures[cutout];
  // Large enough that no edge shows, however far the camera travels.
  const m = Math.max(s.reach(.7), front ? s.reach(1.6) : 0) * W, k = Math.max((W + m * 2) / back.width, (H + m * 2) / back.height), w = back.width * k, h = back.height * k;
  const x = clamp(W / 2 - focus[0] * w, W + m - w, -m), y = clamp(H / 2 - focus[1] * h, H + m - h, -m);
  const cover = (g, image) => { g.imageSmoothingQuality = 'high'; g.drawImage(image, x, y, w, h); };
  const head = caption && heading(s, g, caption, note, true);
  return (g, t) => {
    s.seen(g, t, .7, () => cover(g, back));
    if (front) s.seen(g, t, 1.6, () => cover(g, front));
    if (head) head.draw(g, t, s.hit('caption', .5));
  };
}
