import { invoke } from '@tauri-apps/api/core';
import { addView, errorLine, h, key, LINUX, part, secretField, settings, settingsSections, shared } from './ui.js';

// "To phone" and "Upload link": opened from the wheel or the Actions page with the files.

addView({
  id: 'phone',
  label: 'To phone',
  order: 2,
  hidden: true,
  async render(root) {
    if (!shared.files.length) return shared.show('actions');
    const box = h('div', { class: 'phone' }, h('p', { class: 'lead' }, 'Preparing…'));
    root.append(shared.subject('Send to phone'), box);
    try {
      const s = await invoke('share_lan', { paths: shared.files });
      const qr = h('div', { class: 'qr' });
      qr.innerHTML = s.qr;
      const left = h('p', { class: 'left', translate: 'no' }, `${s.minutes}:00`);
      const end = Date.now() + s.minutes * 60000;
      const tick = setInterval(() => {
        const ms = end - Date.now();
        if (ms <= 0 || !left.isConnected) {
          clearInterval(tick);
          left.textContent = '0:00';
          return;
        }
        left.textContent = `${Math.floor(ms / 60000)}:${String(Math.floor((ms % 60000) / 1000)).padStart(2, '0')}`;
      }, 1000);
      box.replaceChildren(
        qr,
        h(
          'div',
          {},
          left,
          h('p', { class: 'lead' }, 'Scan with the phone camera. The phone must be on the same Wi-Fi.'),
          h('p', { class: 'code', translate: 'no' }, s.url),
          h('p', { class: 'soft' }, 'Only this file can be reached, only from your network, and nothing can be sent back. Windows may ask once to allow Rotae on private networks.'),
        ),
      );
    } catch (e) {
      const err = errorLine();
      err.say(e);
      box.replaceChildren(err);
    }
  },
});

addView({
  id: 'upload',
  label: 'Upload',
  order: 3,
  hidden: true,
  async render(root) {
    if (!shared.files.length) return shared.show('actions');
    const box = h('div', {}, h('p', { class: 'lead' }, 'Uploading to your Cloudflare R2 bucket…'));
    root.append(shared.subject('Upload link'), box);
    try {
      const links = await invoke('share_r2', { paths: shared.files });
      box.replaceChildren(h('p', { class: 'lead' }, 'Links copied to the clipboard:'), ...links.map((l) => h('p', { class: 'code', translate: 'no' }, l)), key('Settings', () => shared.show('settings')));
    } catch (e) {
      const err = errorLine();
      err.say(e);
      box.replaceChildren(err, h('p', {}, ' '), key('Settings', () => shared.show('settings')));
    }
  },
});

settingsSections.push(async (s) => {
  const field = (id, label, hint, type = 'text', ph = '') => {
    const i = h('input', { type, value: s[id] || '', placeholder: ph, autocomplete: 'off' });
    if (type === 'password') secretField(i, id);
    else i.onchange = () => settings.set({ [id]: i.value.trim() }).catch((e) => invoke('ui_log', { msg: `setting failed: ${e}` }));
    return h('label', { class: 'row' }, h('div', { class: 'what' }, label, hint && h('small', {}, hint)), i);
  };
  return part(
    'Claude and Cloudflare R2',
    LINUX
      ? 'Keys are kept in your desktop keyring when there is one, otherwise in a settings file only you can read. Files are sent only when you pick Translate, Summarize or Upload link.'
      : 'Keys are stored encrypted for your Windows account. Files are sent only when you pick Translate, Summarize or Upload link.',
    field('anthropic_key', 'Claude API key', 'For Translate and Summarize on text files.', 'password', 'sk-ant-…'),
    field('r2_account', 'R2 account ID', null),
    field('r2_bucket', 'R2 bucket', null),
    field('r2_key', 'R2 access key ID', 'A token limited to this one bucket is enough.', 'password'),
    field('r2_secret', 'R2 secret', null, 'password'),
    field('r2_public', 'Public URL', 'The bucket’s r2.dev address or your own domain.', 'text', 'https://files.example.com'),
  );
});
