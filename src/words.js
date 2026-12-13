import { t } from './i18n.js';

// "Converting to JPG" → "Converted to JPG", "Merging" → "Merged"
const DONE = {
  Convert: 'Converted', Compress: 'Compressed', Resiz: 'Resized', Rotat: 'Rotated', Remov: 'Removed',
  Merg: 'Merged', Splitt: 'Split', Extract: 'Extracted', Cropp: 'Cropped', Add: 'Added', Redact: 'Redacted',
  Trimm: 'Trimmed', Check: 'Checked', Verify: 'Verified', Encrypt: 'Encrypted', Decrypt: 'Decrypted',
  Look: 'Looked', Find: 'Found', Shredd: 'Shredded', Encod: 'Encoded', Decod: 'Decoded', Compar: 'Compared', Read: 'Read', Mak: 'Made', Trac: 'Traced', Fitt: 'Fitted', Chang: 'Changed',
  Flipp: 'Flipped', Transcrib: 'Transcribed', Normaliz: 'Normalized', Copy: 'Copied', Writ: 'Written', Unpack: 'Unpacked',
  Runn: 'Ran', Open: 'Opened', Blurr: 'Blurred', Upscal: 'Upscaled', Translat: 'Translated', Summariz: 'Summarized', Sign: 'Signed', Sav: 'Saved', Protect: 'Protected', Unlock: 'Unlocked', Number: 'Numbered', Gett: 'Got',
};

/** What a finished job is called; in Vietnamese "Đang nén" (working) becomes "Đã nén" (done). */
export function doneTitle(title) {
  const vi = t(title);
  if (vi !== title && vi.startsWith('Đang ')) return `Đã ${vi.slice(5)}`;
  return title.replace(/^(\w+)ing\b/, (_, w) => DONE[w] || `${w}ed`);
}

/** How long ago a moment (in seconds) was. */
export function ago(at) {
  const s = Math.floor(Date.now() / 1000) - at;
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return new Date(at * 1000).toLocaleString();
}
