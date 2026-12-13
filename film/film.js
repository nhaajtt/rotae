// What happens in the film. The windows are the app's own pages on a made-up desktop, the files
// and results are real ones made with Rotae, and the clock is moved by the recorder (clock.js).
const $ = (s) => document.querySelector(s);
const tall = innerWidth < innerHeight;
const C = 'C:\\Users\\you\\Desktop\\';
const at = tall
  ? { zenit: [430, 130], cut: [600, 130], page: [430, 300], text: [600, 300], clip: [430, 470], small: [600, 470], fake: [430, 640], wheel: [[290, 560], [310, 640], [300, 700], [330, 720]], window: [10, 420], hand: [560, 1000] }
  : { zenit: [690, 86], cut: [850, 86], page: [690, 250], text: [850, 250], clip: [690, 414], small: [850, 414], fake: [690, 578], wheel: [[300, 350], [330, 375], [300, 400], [390, 380]], window: [272, 14], hand: [1010, 540] };
const picture = (name) => `/film/files/${encodeURIComponent(name)}`;

// --- what the app's pages are told
const t0 = Math.floor(Date.now() / 1000);
const done = (id, title, from, to, ago) => ({ id, state: 'done', title, time: t0 + 24 - ago, files: [C + from], outputs: [C + to] });
const base = { samples: '/film/files', thumbs: true, desktop: picture('wall.jpg') };
window.__scenes = {
  '/overlay.html': base,
  '/toast.html': base,
  '/hub.html': {
    ...base,
    hub_take: { view: 'activity' },
    history: [done(3, 'Fitting into 8 MB', 'zenit.mp4', 'zenit 8 MB.mp4', 6), done(2, 'Reading text', 'page 41.jpg', 'page 41 text.txt', 12), done(1, 'Removing background', 'zenit.jpg', 'zenit No background.png', 20)],
  },
};
const step = (name, action) => ({ name, action });
localStorage.setItem(
  'rotae.menu',
  JSON.stringify({
    pinned: { image: ['remove bg', 'ocr'] },
    recipes: [
      { id: 'web', name: 'For the web', kind: 'image', steps: [step('Resize › 50%', { op: 'resize', mode: 'percent', value: 50 }), step('Convert › WEBP', { op: 'convert', to: 'webp' }), step('Clean', { op: 'strip_meta' })] },
      { id: 'chat', name: 'For a chat', kind: 'video', steps: [step('Trim silence', { op: 'trim' }), step('Fit size › 8 MB', { op: 'fit_size', mb: 8 })] },
    ],
  }),
);
for (const id of ['overlay', 'toast', 'hub']) $(`#${id}`).src = `/${id}.html`;
const page = (id) => $(`#${id}`).contentWindow;
const tell = (id, name, payload) => page(id).__emit(name, payload);

// --- time and the hand
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const frame = () => new Promise((r) => requestAnimationFrame(r));
let [x, y] = at.hand;
let wheel = null; // the wheel window's corner while it is open
function put(nx, ny) {
  [x, y] = [nx, ny];
  $('#hand').style.transform = $('#ghost').style.transform = `translate(${x}px,${y}px)`;
  const k = devicePixelRatio;
  if (wheel) tell('overlay', 'overlay:move', [(x - wheel[0]) * k, (y - wheel[1]) * k]);
}
async function move(tx, ty, ms = 700, bend = 0.08) {
  const [ax, ay, s] = [x, y, performance.now()];
  const [nx, ny] = [-(ty - ay) * bend, (tx - ax) * bend];
  for (;;) {
    const p = Math.min(1, (performance.now() - s) / ms);
    const e = p < 0.5 ? 4 * p ** 3 : 1 - (-2 * p + 2) ** 3 / 2;
    const b = 4 * e * (1 - e);
    put(ax + (tx - ax) * e + nx * b, ay + (ty - ay) * e + ny * b);
    if (p === 1) return;
    await frame();
  }
}

// --- files on the desktop
function icon(name, [ix, iy], label = name, fresh = false) {
  const e = document.createElement('div');
  e.className = `icon${fresh ? ' new' : ''}`;
  e.style.cssText = `left:${ix}px;top:${iy}px`;
  e.innerHTML = '<span><img alt=""></span><p></p>';
  e.querySelector('img').src = picture(name);
  e.querySelector('p').textContent = label;
  $('#icons').append(e);
  return e;
}

/** The screen as it is around a point, for the glass to bend. */
function behind([left, top], size = 560) {
  const k = 1.6;
  const c = document.createElement('canvas');
  c.width = c.height = size * k;
  const g = c.getContext('2d');
  g.setTransform(k, 0, 0, k, -left * k, -top * k);
  const wall = walls;
  const s = Math.max(innerWidth / wall.naturalWidth, innerHeight / wall.naturalHeight);
  const shift = tall ? (innerWidth - wall.naturalWidth * s) * 0.28 : 0;
  g.drawImage(wall, shift, (innerHeight - wall.naturalHeight * s) / 2, wall.naturalWidth * s, wall.naturalHeight * s);
  for (const i of document.querySelectorAll('.icon')) {
    const img = i.querySelector('img');
    const r = img.getBoundingClientRect();
    g.drawImage(img, r.x, r.y, r.width, r.height);
    const p = i.querySelector('p');
    const b = p.getBoundingClientRect();
    Object.assign(g, { font: "600 14px 'Wix Madefor Display'", fillStyle: '#fff', textAlign: 'center', textBaseline: 'middle' });
    g.fillText(p.textContent, b.x + b.width / 2, b.y + b.height / 2);
  }
  return c.toDataURL('image/jpeg', 0.94);
}
const walls = new Image();
walls.src = picture('wall.jpg');

const labelled = (text) => {
  const e = [...page('overlay').document.querySelectorAll('#wheel .tagged')].findLast((n) => n.lastChild.textContent === text);
  const b = e.getBoundingClientRect();
  return [wheel[0] + b.x + b.width / 2, wheel[1] + b.y + b.height / 2];
};

/** Drags a file somewhere, presses Shift, and walks the wheel over the named actions. */
async function drag(file, name, to, over, { warn } = {}) {
  await move(file.offsetLeft + 74 + (tall ? 0 : 4), file.offsetTop + 60, 760);
  await sleep(140);
  file.classList.add('sel');
  await sleep(160);
  const img = new Image();
  img.src = picture(name);
  $('#ghost').replaceChildren(img);
  $('#ghost').hidden = false;
  await move(to[0], to[1], 880, -0.1);
  $('#shift').classList.add('down');
  await sleep(120);
  wheel = [x - 280, y - 280];
  Object.assign($('#overlay').style, { left: `${wheel[0]}px`, top: `${wheel[1]}px` });
  $('#ghost').classList.add('faint');
  tell('overlay', 'overlay:show', { paths: [C + name], backdrop: behind(wheel), warnings: warn ? [warn] : [] });
  await sleep(warn ? 1900 : 750);
  for (const [text, ms, rest] of over) {
    const [lx, ly] = labelled(text);
    const [cx, cy] = [wheel[0] + 280, wheel[1] + 280];
    const far = Math.hypot(lx - cx, ly - cy);
    // on a wedge the hand stays on the glass, so its label can be read; the outer ring is
    // reached straight from the wedge, then along the ring, as people do it
    if (far < 180) await move(cx + (lx - cx) * 0.62, cy + (ly - cy) * 0.62, ms, 0.06);
    else await along([cx, cy], Math.atan2(ly - cy, lx - cx), far * 0.86, ms);
    await sleep(rest);
  }
}

/** Out to the ring and around it to an angle. */
async function along([cx, cy], to, r, ms) {
  const [from, r0, s] = [Math.atan2(y - cy, x - cx), Math.hypot(x - cx, y - cy), performance.now()];
  const turn = ((to - from + Math.PI * 3) % (Math.PI * 2)) - Math.PI;
  const ease = (p) => (p < 0.5 ? 2 * p * p : 1 - (-2 * p + 2) ** 2 / 2);
  for (;;) {
    const p = Math.min(1, (performance.now() - s) / ms);
    const a = from + turn * ease(Math.max(0, (p - 0.4) / 0.6));
    const d = r0 + (r - r0) * ease(Math.min(1, p / 0.5));
    put(cx + Math.cos(a) * d, cy + Math.sin(a) * d);
    if (p === 1) return;
    await frame();
  }
}

function letGo(file) {
  const k = devicePixelRatio;
  tell('overlay', 'overlay:drop', [(x - wheel[0]) * k, (y - wheel[1]) * k]);
  wheel = null;
  $('#ghost').hidden = true;
  $('#ghost').classList.remove('faint');
  $('#shift').classList.remove('down');
  setTimeout(() => file.classList.remove('sel'), 500);
}

/** The card in the corner while a job runs, then the new file on the desktop. */
async function work(id, title, ms, out, spot) {
  const job = (state, percent) => ({ id, title, state, percent, done: state === 'done' ? 1 : 0, total: 1, outputs: state === 'done' ? [C + out] : [] });
  tell('toast', 'job', job('running', 0));
  $('#toast').classList.add('up');
  const s = performance.now();
  for (let p = 0; p < 1; p = (performance.now() - s) / ms) {
    tell('toast', 'job', job('running', Math.min(1, p)));
    await frame();
  }
  tell('toast', 'job', job('done', 1));
  return icon(out, spot, out, true);
}
const inHub = (find) => {
  const e = find(page('hub').document);
  const b = e.getBoundingClientRect();
  const w = $('#hub').getBoundingClientRect();
  const k = w.width / 1060;
  return [e, w.x + (b.x + b.width / 2) * k, w.y + (b.y + b.height / 2) * k];
};
async function press(find, ms) {
  const [e, px, py] = inHub(find);
  await move(px, py, ms);
  await sleep(140);
  e.click();
}
const turnTo = (label) => (d) => [...d.querySelectorAll('#nav .key')].find((k) => k.textContent.startsWith(label));

async function film() {
  put(x, y);
  const zenit = icon('zenit.jpg', at.zenit);
  const scan = icon('page 41.jpg', at.page);
  const clip = icon('zenit.mp4', at.clip);
  const fake = icon('invoice.pdf.exe', at.fake, 'invoice.pdf');
  Object.assign($('#window').style, { left: `${at.window[0]}px`, top: `${at.window[1]}px` });
  await sleep(700);

  await drag(zenit, 'zenit.jpg', at.wheel[0], [['Convert', 520, 650], ['Compress', 420, 420], ['Remove BG', 800, 650]]);
  letGo(zenit);
  await work(1, 'Removing background', 1500, 'zenit No background.png', at.cut);
  await sleep(500);

  await drag(scan, 'page 41.jpg', at.wheel[1], [['Copy text', 620, 420], ['.txt', 520, 500]]);
  letGo(scan);
  await work(2, 'Reading text', 1200, 'page 41 text.txt', at.text);
  await sleep(300);

  await drag(clip, 'zenit.mp4', at.wheel[2], [['Fit size', 620, 480], ['8 MB', 460, 520]]);
  letGo(clip);
  await work(3, 'Fitting into 8 MB', 2400, 'zenit 8 MB.mp4', at.small);
  await sleep(300);

  await drag(fake, 'invoice.pdf.exe', at.wheel[3], [], { warn: 'invoice.pdf.exe: looks like .pdf but is a program' });
  $('#toast').classList.remove('up');
  await sleep(500);
  tell('overlay', 'overlay:key', 0);
  wheel = null;
  $('#ghost').hidden = true;
  $('#ghost').classList.remove('faint');
  $('#shift').classList.remove('down');
  fake.classList.remove('sel');

  const tile = $('#tile').getBoundingClientRect();
  await move(tile.x + 12, tile.y + 12, 900);
  await sleep(200);
  $('#window').classList.add('open');
  await sleep(500);
  await move(at.window[0] + 560, at.window[1] + 300, 800);
  await sleep(900);
  await press(turnTo('Recipes'), 750);
  await sleep(1900);
  await press(turnTo('Wheel'), 650);
  await sleep(1300);
  await press((d) => [...d.querySelectorAll('main .wheel .tagged')].find((n) => n.lastChild.textContent === 'Remove BG'), 800);
  await sleep(1900);
  $('#window').classList.remove('open');
  await sleep(250);
  $('#dark').classList.add('on');
  await sleep(700);
}

// the recorder sets the film going once every page stands
window.__ready = () => ['overlay', 'toast', 'hub'].every((id) => page(id).__emit && page(id).document.readyState === 'complete') && page('hub').document.querySelectorAll('#nav .key').length > 4 && walls.complete;
window.__play = () => film().then(() => (window.__done = true));
