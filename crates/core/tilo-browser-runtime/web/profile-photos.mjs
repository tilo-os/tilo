/**
 * The picture a person shows beside their name.
 *
 * It is part of their profile (`identity.mjs` `publishProfile`): the
 * hosts of their workspaces keep it signed by their root, beside their name, so
 * each of their devices and everyone in those workspaces shows the same one.
 * Chosen here from an image file, cropped to its centre square and scaled
 * to `PHOTO_SIDE` pixels, it travels as a small `data:` URL. A page fetches
 * the profile of each person it meets here, and again whenever their live
 * presence says they changed it (`profileMs`, said by the device that kept
 * it); it decodes the picture and hands its pixels to the desktop, whose
 * avatars wear it from the next frame (`desktop_set_person_photo`).
 */

import {isInvitedServer} from './site-host.mjs';

/** The side, in pixels, of the square a picture is kept at. */
export const PHOTO_SIDE = 96;
/** The longest picture a host keeps, as its `data:` URL. */
export const MAX_PHOTO_CHARS = 48 * 1024;
const TYPES = ['image/webp', 'image/jpeg'];

/** Ask the person for an image file; resolves to it, or `null` if they
 * chose none. Called inside their gesture, so the browser opens its chooser. */
export function pickImageFile({document = globalThis.document} = {}) {
  return new Promise(resolve => {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = 'image/*';
    input.style.display = 'none';
    let settled = false;
    let focusTimer = 0;
    const onFocus = () => {
      focusTimer = setTimeout(() => { if (!settled && !input.files?.length) done(null); }, 350);
    };
    const done = file => {
      if (settled) return;
      settled = true;
      clearTimeout(focusTimer);
      globalThis.removeEventListener?.('focus', onFocus);
      input.remove();
      resolve(file ?? null);
    };
    input.addEventListener('change', () => done(input.files?.[0]));
    input.addEventListener('cancel', () => done(null));
    globalThis.addEventListener?.('focus', onFocus, {once: true});
    document.body.append(input);
    input.click();
  });
}

function canvasOf(side, document = globalThis.document) {
  if (typeof OffscreenCanvas === 'function') return new OffscreenCanvas(side, side);
  const canvas = document.createElement('canvas');
  canvas.width = side;
  canvas.height = side;
  return canvas;
}

async function encode(canvas, type, quality) {
  if (typeof canvas.convertToBlob === 'function') {
    const blob = await canvas.convertToBlob({type, quality});
    if (blob.type !== type) return null;
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let binary = '';
    for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return `data:${type};base64,${btoa(binary)}`;
  }
  const url = canvas.toDataURL(type, quality);
  return url.startsWith(`data:${type};`) ? url : null;
}

/**
 * The centre square of `image` (a `Blob` or `File`), scaled to `side`
 * pixels, as a `data:` URL a profile keeps: WebP where the browser writes
 * it, else JPEG, at the best quality that fits `MAX_PHOTO_CHARS`.
 * Rejects what is not an image the browser can read.
 */
export async function squarePhoto(image, {side = PHOTO_SIDE} = {}) {
  const bitmap = await createImageBitmap(image);
  try {
    const crop = Math.min(bitmap.width, bitmap.height);
    if (!crop) throw new Error('That image is empty');
    const canvas = canvasOf(side);
    const context = canvas.getContext('2d');
    if (!context) throw new Error('2D canvas is unavailable');
    context.imageSmoothingEnabled = true;
    context.imageSmoothingQuality = 'high';
    context.drawImage(bitmap, (bitmap.width - crop) / 2, (bitmap.height - crop) / 2, crop, crop, 0, 0, side, side);
    for (const type of TYPES) {
      for (const quality of [0.9, 0.8, 0.65, 0.5]) {
        const url = await encode(canvas, type, quality);
        if (!url) break;
        if (url.length <= MAX_PHOTO_CHARS) return url;
      }
    }
    throw new Error('That image could not be made small enough');
  } finally {
    bitmap.close?.();
  }
}

/** The pixels of a profile picture (`data:` URL): `{width, height, rgba}`. */
export async function photoPixels(url) {
  const match = /^data:(image\/(?:png|jpeg|webp));base64,([A-Za-z0-9+/=]+)$/.exec(url ?? '');
  if (!match) throw new Error('not a profile picture');
  let binary;
  try {
    binary = atob(match[2]);
  } catch {
    throw new Error('not a profile picture');
  }
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  const bitmap = await createImageBitmap(new Blob([bytes], {type: match[1]}));
  try {
    const width = Math.min(bitmap.width, 256);
    const height = Math.min(bitmap.height, 256);
    const canvas = typeof OffscreenCanvas === 'function'
      ? new OffscreenCanvas(width, height)
      : Object.assign(globalThis.document.createElement('canvas'), {width, height});
    const context = canvas.getContext('2d');
    if (!context) throw new Error('2D canvas is unavailable');
    context.drawImage(bitmap, 0, 0, width, height);
    const {data} = context.getImageData(0, 0, width, height);
    return {width, height, rgba: new Uint8Array(data.buffer, data.byteOffset, data.byteLength)};
  } finally {
    bitmap.close?.();
  }
}

/** The profile of `user` (root key, hex) the host at `origin` keeps, with
 * when it was kept (`issued_at_ms`), or `null`. */
export async function fetchPersonProfile(origin, user, fetcher = (...args) => globalThis.fetch(...args)) {
  // A server only an invitation named answers no HTTP: its origin is its endpoint under a name
  // that never resolves, and the page reaches it over iroh alone. Asking it would only fail,
  // once per person met; people there go by what their presence says.
  if (isInvitedServer(origin)) return null;
  let url;
  try { url = new URL('/peer/v1/profile/fetch', origin).href; } catch { return null; }
  const response = await fetcher(url, {
    method: 'POST', headers: {'content-type': 'text/plain'}, body: user, credentials: 'omit',
  });
  if (!response.ok) return null;
  let kept;
  try { kept = await response.json(); } catch { return null; }
  const profile = kept?.profile ?? null;
  return profile?.user_public_key === user ? {...profile, issued_at_ms: Number(kept.issued_at_ms) || 0} : null;
}

/**
 * Follow the pictures of the people here: `seen(people)` (`[{user,
 * profile_ms}]`) fetches the profile of anyone met for the first time or
 * whose `profile_ms` moved (`profileOf(user)`), and shows their picture
 * (`show(user, url | null)`) and the accounts elsewhere it names
 * (`linked(user, [{service, handle}])`).
 */
export function followPhotos({profileOf, show, linked = () => {}, own = () => null, onOwn = () => {}, onError = () => {}}) {
  const stamps = new Map(); // user -> profile_ms fetched
  const shown = new Set(); // users with a picture shown
  async function refresh(user, stamp) {
    try {
      const profile = await profileOf(user);
      if (stamps.get(user) !== stamp) return;
      const accounts = Array.isArray(profile?.linked) ? profile.linked : [];
      linked(user, accounts.filter(link => typeof link?.service === 'string' && typeof link?.handle === 'string')
        .map(({service, handle}) => ({service, handle})));
      // The person's own profile also carries what they say they are
      // doing, set on any of their devices.
      if (profile && user === own()) onOwn(profile);
      const photo = typeof profile?.photo === 'string' ? profile.photo : null;
      if (!photo && !shown.has(user)) return;
      await show(user, photo);
      if (photo) shown.add(user); else shown.delete(user);
    } catch (error) {
      stamps.delete(user);
      onError(error);
    }
  }
  return {
    seen(people) {
      for (const person of Array.isArray(people) ? people : []) {
        const user = typeof person?.user === 'string' ? person.user : '';
        const stamp = Number(person?.profile_ms) || 0;
        if (!/^[0-9a-f]{64}$/.test(user) || stamps.get(user) === stamp) continue;
        // A stamp older than the one fetched is a device that has not heard yet.
        if (stamps.has(user) && stamp < stamps.get(user)) continue;
        stamps.set(user, stamp);
        void refresh(user, stamp);
      }
    },
    /** `user` changed their picture here: show it at once, as kept at `stamp`. */
    chose(user, url) {
      stamps.delete(user);
      if (url) shown.add(user); else shown.delete(user);
    },
  };
}
