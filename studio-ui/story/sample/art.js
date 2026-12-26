// Original flat drawings for the sample film. Every one is marked as a stand-in.

const SKY = {
  dusk: ['#3d4658', '#8a6a5c', '#c98d5b', '#232a36'], night: ['#151d2a', '#1b2635', '#24324a', '#0c121b'], dawn: ['#7f8ea0', '#c9ab8d', '#e6c79a', '#3a4657'],
};
const rnd = seed => () => (seed = (seed * 16807 + 11) % 2147483647) / 2147483647;

function mara({ x, y, s, lit, face = 1, lift = true, coat = '#d99a2e', wear = true }) {
  const glow = lit ? '#e8b48c' : '#b98c78', shade = lit ? '#c98f6c' : '#94705f', c = wear ? coat : '#536178', dark = wear ? (lit ? '#b0761c' : '#8f6420') : '#3b475a';
  return `<g transform="translate(${x} ${y}) scale(${s * face} ${s})">
<path d="M-60 0h52v-150h-52zM12 0h52v-150H12z" fill="#1d2430"/><path d="M-72 0h70v-28h-56zM8 0h70l-14-28H8z" fill="#11161e"/>
<path d="M-128-120C-116-330-104-470-92-560Q-60-600 0-602q60 2 92 42c14 92 26 230 38 440q-128 34-258 0z" fill="${c}"/>
<path d="M0-598q-62 4-92 38c-12 90-24 230-36 440 40 12 84 18 128 18z" fill="${dark}"/>
<path d="M0-590v480" stroke="#5a3d12" stroke-width="5"/>${[-500, -410, -320, -230].map(k => `<path d="M-20 ${k}h40v14h-40z" fill="#e9cf92"/>`).join('')}
<path d="M-94-552c-40 90-52 190-44 290l46 6c0-90 8-150 30-210z" fill="${dark}"/><circle cx="-112" cy="-248" r="25" fill="${shade}"/>
${lift ? `<path d="M80-560c56 24 118 34 176 22l10 50c-80 24-160 14-208-18z" fill="${c}"/><circle cx="272" cy="-514" r="26" fill="${glow}"/>` : `<path d="M94-552c40 90 52 190 44 290l-46 6c0-90-8-150-30-210z" fill="${c}"/><circle cx="112" cy="-248" r="25" fill="${glow}"/>`}
<path d="M-62-604q62 40 124 0l10 40q-72 46-144 0z" fill="#5d6f8a"/><path d="M-30-650h60v60q-30 20-60 0z" fill="${shade}"/>
<path d="M-74-742c0-62 32-96 78-96s76 34 76 96-30 116-74 116-80-54-80-116z" fill="${glow}"/><path d="M-74-742c0-62 32-96 78-96-34 30-44 60-44 100s20 82 46 112c-46 0-80-54-80-116z" fill="${shade}"/>
<path d="M-84-728c-14-84 28-140 92-140 58 0 92 38 84 116-10-34-26-52-52-58-34 10-74 8-98-4-10 22-12 52-26 86z" fill="#c9cdd2"/><path d="M-84-728c-14-84 28-140 92-140-44 22-66 50-70 84-8 20-10 36-22 56z" fill="#9ca3ab"/>
<ellipse cx="22" cy="-738" rx="7" ry="9" fill="#20242b"/><ellipse cx="62" cy="-738" rx="6" ry="9" fill="#20242b"/><path d="M8-762q14-10 30-2M52-764q12-8 24 2" stroke="#aeb3b9" stroke-width="6" fill="none"/>
<path d="M44-732q14 26 2 34" stroke="${shade}" stroke-width="6" fill="none"/><path d="M22-672q20 10 40 0" stroke="#7a4a3e" stroke-width="6" fill="none"/><path d="M-6-720q-8 6-14 2M6-690q-8 10-4 22" stroke="${shade}" stroke-width="4" fill="none"/></g>`;
}
function lantern(x, y, s, lit) {
  return `<g transform="translate(${x} ${y}) scale(${s})">${lit ? '<circle cy="96" r="420" fill="#f0b45a" opacity=".1"/><circle cy="96" r="250" fill="#f0b45a" opacity=".16"/><circle cy="96" r="140" fill="#f6cd84" opacity=".28"/>' : ''}
<path d="M-34 26Q0-40 34 26" fill="none" stroke="#6d4027" stroke-width="9"/><path d="M-46 24h92l12 24H-58z" fill="#9a5b38"/><path d="M-46 48h92v96h-92z" fill="${lit ? '#fbdc9a' : '#2f3c4c'}"/>
${lit ? '<path d="M0 66q26 34 0 66-26-32 0-66z" fill="#e2872b"/><path d="M0 92q12 20 0 38-12-18 0-38z" fill="#fff3d0"/>' : '<path d="M-3 104h6v30h-6z" fill="#87909a"/>'}
<path d="M-46 48v96M46 48v96M-15 48v96M15 48v96" stroke="#7d4a2e" stroke-width="6"/><path d="M-58 144H58l-8 34H-50z" fill="#9a5b38"/><path d="M-50 160h100" stroke="#c98457" stroke-width="5"/></g>`;
}
function waves(y, colors, r, gap = 58) {
  return colors.map((c, i) => { let d = `M-200 ${y + i * gap}`; for (let x = -200; x < 2200; x += 160) d += `q40 ${-14 - r() * 16} 80 0t80 0`; return `<path d="${d}V1300H-200z" fill="${c}"/>`; }).join('');
}
const tower = (x, y, s, on) => `<g transform="translate(${x} ${y}) scale(${s})">${on ? '<path d="M0-560L-1500-820v230zM0-560l1500-250v240z" fill="#f3cd85" opacity=".22"/>' : ''}
<path d="M-70 0L-46-480h92L70 0z" fill="#ded5c3"/><path d="M-70 0L-46-480H-4L-8 0z" fill="#aba595"/><path d="M-63-130l6-110h114l6 110zM-52-330l5-100h94l5 100z" fill="#9a4b3b"/><path d="M-66-480H66v-18H-66z" fill="#2a3340"/>
<path d="M-38-498h76v-92h-76z" fill="${on ? '#fbdc9a' : '#46566b'}"/><path d="M-38-498v-92M-12-498v-92M12-498v-92M38-498v-92" stroke="#2a3340" stroke-width="6"/><path d="M-50-590h100L0-650z" fill="#2a3340"/><path d="M-14 0v-52q14-16 28 0V0z" fill="#3c2d23"/><path d="M-10-280h20v34h-20z" fill="#f0b45a"/></g>`;

const PLACES = {
  rock({ time, on, r }) {
    const [a, b, c, sea] = SKY[time];
    return `<path d="M-200-200h2400v1500H-200z" fill="${a}"/><path d="M-200 470q600-70 1200-10t1200-20v400H-200z" fill="${b}"/><path d="M-200 590q700-50 1300-6t1100-10v300H-200z" fill="${c}"/>
${time === 'night' ? Array.from({ length: 26 }, () => `<circle cx="${r() * 1920 | 0}" cy="${r() * 420 | 0}" r="${1.5 + r() * 2}" fill="#dfe5ec"/>`).join('') : `<circle cx="430" cy="600" r="74" fill="${time === 'dawn' ? '#f8e3b6' : '#edbb7c'}"/>`}
${waves(690, [sea, '#1c2532', '#18202b'], r)}<path d="M900 1100C960 900 1060 800 1180 772c90-22 190-22 280 6 130 40 240 160 330 330z" fill="#1a212b"/><path d="M1060 1100c60-150 120-250 220-300 40 90 20 190 90 300z" fill="#242d3a"/>${tower(1330, 790, 1.05, on)}
<path d="M1180 1100q30-120 110-170t30-140" stroke="#4c5563" stroke-width="13" fill="none"/>`;
  },
  stairs({ time, lit }) {
    const wall = lit ? '#4a4034' : '#2b3442', step = Array.from({ length: 9 }, (_, i) => `<path d="M${160 + i * 200} ${1080 - i * 104}h232v-26h-232z" fill="${lit ? '#a78a63' : '#667283'}"/><path d="M${160 + i * 200} ${1080 - i * 104}h232v900h-232z" fill="${i % 2 ? (lit ? '#5e4d38' : '#364152') : (lit ? '#65543e' : '#3b4759')}"/>`).join('');
    const bricks = Array.from({ length: 40 }, (_, i) => `<path d="M${(i * 263) % 1900} ${60 + (i * 97) % 760}h110v34h-110z" fill="#fff" opacity=".035"/>`).join('');
    return `<path d="M-200-200h2400v1500H-200z" fill="${wall}"/>${bricks}<path d="M260 210q70-90 140 0v260H260z" fill="${SKY[time][2]}"/><path d="M330 150v320M260 330h140" stroke="#1a212b" stroke-width="10"/>${step}<path d="M150 780L1950-160" stroke="#8d6b3a" stroke-width="16"/>`;
  },
  lamp({ time, on, lit }) {
    const [a, b, c] = SKY[time], panes = [0, 1, 2, 3, 4, 5].map(i => { const x = 40 + i * 368; return `<path d="M${x} 90h${330}v640H${x}z" fill="${a}"/><path d="M${x} 480h330v250H${x}z" fill="${b}"/><path d="M${x} 600h330v130H${x}z" fill="${c}"/>`; }).join('');
    const warm = lit || on, lens = Array.from({ length: 7 }, (_, i) => `<path d="M${962 - 180 + Math.abs(i - 3) * 22} ${250 + i * 62}h${360 - Math.abs(i - 3) * 44}v46H${962 - 180 + Math.abs(i - 3) * 22}z" fill="${on ? '#fbe0a4' : warm ? '#a9966f' : '#6b7c90'}"/>`).join('');
    return `<path d="M-200-200h2400v1500H-200z" fill="${warm ? '#352e27' : '#1c2430'}"/>${panes}<path d="M-200 730h2400v44H-200z" fill="${warm ? '#7f5f38' : '#465264'}"/><path d="M-200 774h2400v600H-200z" fill="${warm ? '#4c3d2d' : '#2a3443'}"/><path d="M-200 940h2400v400H-200z" fill="${warm ? '#6b5237' : '#364154'}"/>
<path d="M740 706h444l-40 260H780z" fill="${warm ? '#8b6334' : '#4d5563'}"/>${lens}<path d="M766 224h392v26H766zM766 684h392v26H766z" fill="#a97c3e"/><path d="M776 240v460M1148 240v460" stroke="#a97c3e" stroke-width="16"/><path d="M-200 60h2400v36H-200z" fill="#232a35"/>`;
  },
  sea({ time, r, on }) {
    const [a, , c, sea] = SKY[time];
    return `<path d="M-200-200h2400v1500H-200z" fill="${a}"/><path d="M-200 380h2400v300H-200z" fill="${c}"/><circle cx="1480" cy="210" r="58" fill="#dde2e6"/><circle cx="1456" cy="196" r="54" fill="${a}"/>${waves(500, [sea, '#1a2737', '#152030', '#101925', '#0d141e'], r, 104)}
<path d="M700 690h420l-60 92H770z" fill="#543a2a"/><path d="M700 690h420l-10 18H712z" fill="#8c6242"/><path d="M905 690V420" stroke="#b89a70" stroke-width="12"/><path d="M920 440q170 90 150 226H920z" fill="#d8ccb4"/>${lantern(760, 590, .46, true)}${on ? '<path d="M-200 60L1500 500l-1700 90z" fill="#f3cd85" opacity=".2"/>' : ''}`;
  },
};
const FRAMES = { wide: 1920, aerial: 2150, full: 1720, group: 1720, two_shot: 1300, medium: 1140, over_the_shoulder: 1100, medium_close_up: 860, close_up: 660, insert: 900, point_of_view: 1700 };

/** One drawing as SVG text. The same settings always give the same picture. */
export function draw({ place = 'rock', time = 'night', framing = 'wide', who = false, lit = false, on = false, prop = false, variant = 0, coat, wear = true, lift = true, shape = 16 / 9, stamp = 'STAND-IN' }) {
  const r = rnd(97 + variant * 131), x = 1240 - variant % 3 * 90, face = variant % 2 && who ? -1 : 1, close = framing === 'insert' && prop;
  let art = PLACES[place]({ time, lit, on, r });
  if (who) art += mara({ x, y: 1040, s: 1, lit, face, lift, coat, wear });
  if (prop) art += close && !who ? lantern(960, 330, 2.1, lit) : lantern(who && lift ? x + 274 * face : x + 112 * face, who && lift ? 546 : 820, 1, lit);
  let w = (who || close ? FRAMES[framing] : Math.max(1300, FRAMES[framing])) || 1920, h = w * 9 / 16;
  if (shape < 1) { h = Math.min(1200, w * .9); w = h * shape; }
  const cx = close && !who ? 960 : who ? x + 60 * face : 960 + (variant % 3 - 1) * 40, focus = { close_up: 335, medium_close_up: 390, insert: 560, medium: 470, over_the_shoulder: 470, two_shot: 500, full: 600, group: 600 }[framing];
  const cy = close && !who ? 520 : who && focus ? focus : 540;
  const size = Math.max(9, w / 74);
  const mark = stamp ? `<text x="${cx - w / 2 + size}" y="${cy + h / 2 - size}" font-family="Inter,Segoe UI,sans-serif" font-size="${size}" font-weight="600" fill="#fff" opacity=".72">${stamp}</text>` : '';
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${cx - w / 2} ${cy - h / 2} ${w} ${h}" width="${shape < 1 ? 540 : 960}" height="${shape < 1 ? 960 : 540}">${art}${mark}</svg>`;
}
/** Reference pictures: one thing on a plain ground. */
export function portrait(id) {
  const ground = `<path d="M0 0h640v640H0z" fill="#59616d"/><path d="M0 470h640v170H0z" fill="#4a515c"/>`;
  const wrap = inner => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 640" width="480" height="480">${ground}${inner}</svg>`;
  if (id === 'mara') return wrap(mara({ x: 310, y: 1090, s: 1.12, lit: true, lift: false }));
  if (id === 'mara-side') return wrap(mara({ x: 330, y: 620, s: .66, lit: false, lift: false, face: -1 }));
  if (id === 'lantern-prop') return wrap(lantern(320, 190, 1.7, false));
  if (id === 'oilskin') return wrap(`<g transform="translate(320 760) scale(1.05)"><path d="M-128-120C-116-330-104-470-92-560Q-60-600 0-602q60 2 92 42c14 92 26 230 38 440q-128 34-258 0z" fill="#d99a2e"/><path d="M0-598q-62 4-92 38c-12 90-24 230-36 440 40 12 84 18 128 18z" fill="#b0761c"/><path d="M0-590v480" stroke="#5a3d12" stroke-width="5"/>${[-500, -410, -320, -230].map(k => `<path d="M-20 ${k}h40v14h-40z" fill="#e9cf92"/>`).join('')}<path d="M-94-552c-60 90-82 190-74 290l46 6c0-90 18-150 60-210zM94-552c60 90 82 190 74 290l-46 6c0-90-18-150-60-210z" fill="#c4861f"/></g>`);
  return null;
}
export const dataUrl = svg => 'data:image/svg+xml,' + encodeURIComponent(svg);
