// How a simulated device is drawn: the bars around its page, the scale that
// fits it in the space there is, and the colours behind the system bars.

export type Rgb = [number, number, number];

/** `desktop` is the room browser's page. */
export type ProfileId = 'iphone' | 'pixel' | 'screen' | 'desktop';

export type Profile = {
  name: string;
  w: number;
  h: number;
  dpr: number;
  /** Height the phone's browser bars take, above and below the page. */
  top: number;
  bottom: number;
  inset: { top: number; bottom: number };
  android?: boolean;
};

export type Device = {
  id: number;
  profile: ProfileId;
  /** PWA mode: the page runs without browser bars. */
  standalone: boolean;
  /** The page's size. */
  w: number;
  h: number;
  /** Heights the system reserves above and below an installed app. */
  rt: number;
  rb: number;
  /** The page runs under the status bar. */
  under: boolean;
  color: Rgb | null;
  bg: Rgb | null;
  url: string;
  popup: boolean;
};

/** Used until the server's state brings the profiles. */
export const PROFILES: Record<string, Profile> = {
  iphone: { name: 'iPhone 16', w: 393, h: 852, dpr: 3, top: 59, bottom: 134, inset: { top: 59, bottom: 34 } },
  pixel: { name: 'Pixel 9', w: 412, h: 924, dpr: 2.625, top: 108, bottom: 24, inset: { top: 52, bottom: 24 }, android: true },
};

/** Room around a drawn phone, for its frame and shadow. */
const FRAME_PAD = 36;

/**
 * The device as drawn in `space`. A phone shows it without a frame: it is
 * the phone. So do a device that has a phone's own size, and the desktop.
 */
export function frameOf(
  device: Device,
  profiles: Record<string, Profile>,
  phone: boolean,
  space: { width: number; height: number },
) {
  const screen = device.profile === 'screen' || device.profile === 'desktop';
  const profile = profiles[device.profile] ?? PROFILES[device.profile] ?? PROFILES.iphone;
  const framed = !phone && !screen;
  /** No browser bars: only what the system reserves. */
  const app = device.standalone || screen;
  const top = app ? device.rt : framed ? profile.top : 0;
  const bottom = app ? device.rb : framed ? profile.bottom : 0;
  const height = device.h + top + bottom;
  const pad = framed ? FRAME_PAD : 0;
  const fit = Math.min((space.width - pad) / device.w, (space.height - pad) / height, framed ? 1 : 9);
  return { framed, app, top, bottom, height, scale: fit > 0 ? fit : 1, ios: device.profile === 'iphone' };
}

export const cssColor = (c: Rgb | null) => (c ? `rgb(${c.join(' ')})` : '#fff');

export const hexColor = (c: Rgb) => `#${c.map((n) => n.toString(16).padStart(2, '0')).join('')}`;

/** Whether text over the colour has to be light. */
export const isDark = (c: Rgb | null) => !!c && c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114 < 140;

/** The host shown in the drawn address bar. */
export const hostOf = (url: string) => (url === 'about:blank' ? '' : url.replace(/^https?:\/\//, '').split('/')[0]);

/** The address another device can be opened at: '' for a page that has none. */
export const webAddress = (url: string) => (/^https?:\/\//i.test(url) ? url : '');

/** The longest message the server takes; a longer one ends the connection. */
const MAX_MESSAGE_BYTES = 128 * 1024;

/** Whether the server takes the message, measured as it is sent. */
export const fitsMessage = (message: object) =>
  new TextEncoder().encode(JSON.stringify(message)).length <= MAX_MESSAGE_BYTES;
