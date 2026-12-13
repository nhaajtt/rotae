// Draws film.html frame by frame in headless Chrome and encodes it. Time only moves when a frame
// is asked for (clock.js), so the film is smooth on any computer.
//
//   node film/record.mjs [wide|tall] [fps=60]          FILM_AT=3,8.5 keeps only pictures of those seconds
import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, createReadStream, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..');
const tall = process.argv[2] === 'tall';
const FPS = Number(process.argv[3] || 60);
const [W, H, SCALE] = tall ? [720, 1280, 1.5] : [1360, 765, 1920 / 1360];
const work = mkdtempSync(join(tmpdir(), 'rotae-film-'));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// the film's own files next to the app's pages, which talk to the tests' made-up backend
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.jpg': 'image/jpeg', '.png': 'image/png' };
const ours = {
  name: 'film',
  configureServer(s) {
    s.middlewares.use('/film', (req, res, next) => {
      const p = join(here, decodeURIComponent(req.url.split('?')[0]));
      // a file that is no picture is shown by the one named after it: "clip.mp4" by "clip.mp4.jpg"
      const f = [p, `${p}.jpg`, `${p}.png`].find((x) => existsSync(x) && TYPES[extname(x)]);
      if (!f || !f.startsWith(here)) return next();
      res.setHeader('Content-Type', TYPES[extname(f)]);
      createReadStream(f).pipe(res);
    });
  },
};
const mock = join(root, 'tests', 'ui', 'mock-tauri.js');
const apis = ['core', 'event', 'window', 'webview', 'app'].map((n) => `@tauri-apps/api/${n}`).concat('@tauri-apps/plugin-updater', '@tauri-apps/plugin-process', '@crabnebula/tauri-plugin-drag');
const server = await createServer({
  configFile: false,
  root: join(root, 'src'),
  logLevel: 'error',
  cacheDir: join(root, 'node_modules', '.vite-film'),
  plugins: [ours],
  resolve: { alias: apis.map((find) => ({ find, replacement: mock })) },
  server: { host: '127.0.0.1', port: 0, hmr: false, fs: { allow: [root] } },
});
await server.listen();

const chrome = [process.env.CHROME, 'C:/Program Files/Google/Chrome/Application/chrome.exe', 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', '/usr/bin/google-chrome'].find((p) => p && existsSync(p));
if (!chrome) throw new Error('Chrome was not found; set CHROME to its path');
const PORT = 9377;
const browser = spawn(chrome, ['--headless=new', `--remote-debugging-port=${PORT}`, '--remote-debugging-address=127.0.0.1', '--hide-scrollbars', `--user-data-dir=${join(work, 'profile')}`, 'about:blank'], { stdio: 'ignore' });
let target;
for (let i = 0; i < 60 && !target; i++) {
  await sleep(200);
  target = await fetch(`http://127.0.0.1:${PORT}/json/list`).then((r) => r.json()).then((l) => l.find((t) => t.type === 'page')).catch(() => null);
}
if (!target) throw new Error('Chrome did not start');
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener('open', r));
let id = 0;
const waiting = new Map();
ws.addEventListener('message', (e) => {
  const m = JSON.parse(e.data);
  if (m.method === 'Runtime.exceptionThrown') console.error(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
  waiting.get(m.id)?.(m);
  waiting.delete(m.id);
});
const send = (method, params = {}) =>
  new Promise((res, rej) => {
    waiting.set(++id, (m) => (m.error ? rej(new Error(`${method}: ${m.error.message}`)) : res(m.result)));
    ws.send(JSON.stringify({ id, method, params }));
  });
const js = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
};
const shot = async (quality) => Buffer.from((await send('Page.captureScreenshot', { format: 'jpeg', quality })).data, 'base64');

await send('Runtime.enable');
await send('Page.enable');
await send('Emulation.setDeviceMetricsOverride', { width: W, height: H, deviceScaleFactor: SCALE, mobile: false });
const clock = readFileSync(join(here, 'clock.js'), 'utf8');
await send('Page.addScriptToEvaluateOnNewDocument', { source: `${clock}\nif (window !== window.top) window.__SCN = window.top.__scenes?.[location.pathname];` });
await send('Page.navigate', { url: `http://127.0.0.1:${server.httpServer.address().port}/film/film.html` });
for (let i = 0; ; i++) {
  if (i > 400) throw new Error('the film did not get ready');
  if (await js('typeof __ready === "function" && __ready()').catch(() => false)) break;
  await js('window.__tick?.(16).then(() => 0)').catch(() => 0);
  await sleep(40);
}
for (let i = 0; i < 40; i++) await js('__tick(50).then(() => 0)');
await js('void __play()');

const only = process.env.FILM_AT?.split(',').map(Number);
const out = tall ? 'vertical' : 'intro';
const media = join(root, 'docs', 'media');
let n = 0;
for (let over = false; !over && n < 120 * FPS; n++) {
  over = await js(`__tick(${1000 / FPS})`);
  const at = n / FPS;
  if (only) {
    if (only.some((t) => Math.abs(t - at) < 0.5 / FPS)) writeFileSync(join(here, 'frames', `${out}-${at.toFixed(1)}.jpg`), await shot(80), { flush: true });
    if (at > Math.max(...only)) break;
  } else writeFileSync(join(work, `${String(n).padStart(5, '0')}.jpg`), await shot(95));
}
console.log(`${(n / FPS).toFixed(1)} s`);
ws.close();
browser.kill();
await server.close();

if (!only) {
  mkdirSync(media, { recursive: true });
  const ff = (...args) => {
    const r = spawnSync('ffmpeg', ['-v', 'error', '-y', ...args], { stdio: 'inherit' });
    if (r.status !== 0) throw new Error(`ffmpeg failed: ${args.join(' ')}`);
  };
  const input = ['-framerate', String(FPS), '-i', join(work, '%05d.jpg')];
  ff(...input, '-c:v', 'libx264', '-preset', 'veryslow', '-crf', '21', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', join(media, `${out}.mp4`));
  ff(...input, '-c:v', 'libvpx-vp9', '-crf', '34', '-b:v', '0', '-row-mt', '1', '-cpu-used', '2', join(media, `${out}.webm`));
  copyFileSync(join(work, `${String(Math.round(Number(process.env.POSTER || 4.1) * FPS)).padStart(5, '0')}.jpg`), join(media, `${out}-poster.jpg`));
  // the first file's way, as a light picture for the README
  if (!tall) ff('-ss', '0.6', '-t', '8.6', ...input, '-vf', 'fps=15,scale=760:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4', join(media, 'demo.gif'));
}
await sleep(500);
rmSync(work, { recursive: true, force: true, maxRetries: 5 });
process.exit(0);
