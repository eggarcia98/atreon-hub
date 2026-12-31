// The device simulator and the room browser: whether each is on, and the live
// connection that shows a room's pages and sends them input. A page keeps
// running on the server when no one watches it.

import { api, browserUrl, devicesAuthMessage, devicesUrl, type DeviceRoom } from './api';
import { PROFILES, type Device, type Profile } from './deviceFrame';

export const simulator = $state({ enabled: false });

export const browser = $state({ enabled: false });

export type LinkKind = 'simulator' | 'browser';

/** Reads both switches. */
export async function refreshSimulator(): Promise<void> {
  try {
    const integrations = await api.integrations();
    simulator.enabled = integrations.device_simulator?.enabled ?? false;
    browser.enabled = integrations.room_browser?.enabled ?? false;
  } catch {
    // Keep the last answer.
  }
}

export type DeviceState = {
  enabled: boolean;
  installed: boolean;
  limit: number;
  in_use: number;
  /** Other rooms holding devices. */
  others: DeviceRoom[];
  profiles: Record<string, Profile>;
  devices: Device[];
};

export type DeviceDialog = {
  id: number;
  kind: 'alert' | 'confirm' | 'prompt' | 'beforeunload';
  message: string;
  value: string | null;
};

/** The device last shown in each room, kept until reload. */
const shown = new Map<string, number>();

/**
 * One view's connection to a room's devices, or to its browser. Only the device shown is
 * watched, and none while the page is hidden.
 */
export class DeviceLink {
  state = $state.raw<DeviceState | null>(null);
  connected = $state(false);
  current = $state<number | null>(null);
  error = $state('');
  dialog = $state.raw<DeviceDialog | null>(null);
  cleared = $state(false);

  /** Where frames are drawn. */
  canvas: HTMLCanvasElement | null = null;
  /** The answer to `hit`. */
  onhit: (n: number, text: boolean) => void = () => {};
  /** A device is being watched: at first, and again after a break. */
  onwatch: (id: number) => void = () => {};
  /** The device watched is about to be left: let go of what is held. */
  onrelease: () => void = () => {};
  /** The answer to `copy`. */
  oncopied: (text: string) => void = () => {};

  private socket: WebSocket | null = null;
  private watched: number | null = null;
  private wanted: number | null = null;
  private retry: ReturnType<typeof setTimeout> | undefined;
  private clearedTimer: ReturnType<typeof setTimeout> | undefined;
  private disposed = false;

  constructor(
    private readonly room: number,
    private readonly kind: LinkKind = 'simulator',
  ) {}

  private get key(): string {
    return `${this.kind}:${this.room}`;
  }

  get device(): Device | null {
    return this.state?.devices.find((d) => d.id === this.current) ?? null;
  }

  open(): void {
    document.addEventListener('visibilitychange', this.visibility);
    this.connect();
  }

  destroy(): void {
    this.disposed = true;
    document.removeEventListener('visibilitychange', this.visibility);
    clearTimeout(this.retry);
    clearTimeout(this.clearedTimer);
    this.onrelease();
    if (this.watched !== null) this.post({ t: 'watch', id: null });
    this.watched = null;
    this.socket?.close();
    this.socket = null;
  }

  /** Sends a message about the device shown. */
  send(message: { t: string; [key: string]: unknown }): void {
    if (this.current !== null) this.post({ id: this.current, ...message });
  }

  /** Opens a device; `opened` then shows it. */
  openDevice(profile: 'iphone' | 'pixel' | 'desktop', url: string): void {
    this.error = '';
    this.post({ t: 'open', profile, url });
  }

  show(id: number): void {
    this.current = id;
    shown.set(this.key, id);
    this.rewatch();
  }

  answer(accept: boolean, value: string | null): void {
    if (!this.dialog) return;
    this.post({ t: 'dialog', id: this.dialog.id, accept, value });
    this.dialog = null;
  }

  /** Closes the device whose page is asking, without an answer. */
  closeAsking(): void {
    if (!this.dialog) return;
    this.post({ t: 'close', id: this.dialog.id });
    this.dialog = null;
  }

  private post(message: object): void {
    if (this.socket?.readyState === WebSocket.OPEN) this.socket.send(JSON.stringify(message));
  }

  private visibility = () => this.rewatch();

  private rewatch(): void {
    if (!this.connected) return;
    const target = document.visibilityState === 'visible' && this.device ? this.current : null;
    if (target === this.watched) return;
    this.onrelease();
    this.watched = target;
    this.dialog = null;
    // Another device's picture is not this one's.
    if (this.canvas && target !== null) this.canvas.width = this.canvas.width;
    this.post({ t: 'watch', id: target });
    if (target !== null) this.onwatch(target);
  }

  private connect(): void {
    if (this.disposed) return;
    const url = this.kind === 'browser' ? browserUrl : devicesUrl;
    const ws = new WebSocket(url(this.room));
    ws.binaryType = 'arraybuffer';
    this.socket = ws;
    ws.onopen = () => ws.send(devicesAuthMessage());
    ws.onmessage = (event: MessageEvent<string | ArrayBuffer>) => {
      if (this.socket !== ws) return;
      if (typeof event.data === 'string') this.message(JSON.parse(event.data));
      else void this.frame(ws, event.data);
    };
    ws.onclose = () => {
      if (this.socket !== ws) return;
      this.socket = null;
      this.onrelease();
      this.watched = null;
      this.dialog = null;
      // A connection refused before any state is tried less often.
      const refused = !this.connected;
      this.connected = false;
      if (this.disposed) return;
      void refreshSimulator();
      this.retry = setTimeout(() => this.connect(), refused ? 4000 : 1000);
    };
  }

  private message(m: { t: string; [key: string]: any }): void {
    switch (m.t) {
      case 'state': {
        const state = m as unknown as DeviceState;
        this.state = { ...state, profiles: { ...PROFILES, ...state.profiles } };
        if (!this.connected) this.error = '';
        this.connected = true;
        (this.kind === 'browser' ? browser : simulator).enabled = state.enabled;
        const has = (id: number | null | undefined) => state.devices.some((d) => d.id === id);
        if (has(this.wanted)) {
          this.current = this.wanted;
          this.wanted = null;
        } else if (!has(this.current)) {
          const last = shown.get(this.key);
          this.current = has(last) ? last! : (state.devices[0]?.id ?? null);
        }
        if (this.current !== null) shown.set(this.key, this.current);
        this.rewatch();
        break;
      }
      case 'opened':
        this.wanted = m.id;
        if (this.state?.devices.some((d) => d.id === m.id)) {
          this.wanted = null;
          this.show(m.id);
        }
        break;
      case 'error':
        this.error = m.message;
        break;
      case 'hit':
        this.onhit(m.n, m.text);
        break;
      case 'cleared':
        this.cleared = true;
        clearTimeout(this.clearedTimer);
        this.clearedTimer = setTimeout(() => (this.cleared = false), 1800);
        break;
      case 'copied':
        this.oncopied(m.text);
        break;
      case 'dialog':
        if (m.id === this.watched) this.dialog = m as unknown as DeviceDialog;
        break;
      case 'dialog_closed':
        if (this.dialog?.id === m.id) this.dialog = null;
        break;
    }
  }

  /** Draws a frame and acknowledges it: the server sends the next one then. */
  private async frame(ws: WebSocket, data: ArrayBuffer): Promise<void> {
    const id = new Uint8Array(data, 0, 1)[0];
    try {
      if (id !== this.watched || !this.canvas) return;
      const image = await createImageBitmap(new Blob([new Uint8Array(data, 1)], { type: 'image/jpeg' }));
      const canvas = this.canvas;
      if (id === this.watched && canvas) {
        if (canvas.width !== image.width || canvas.height !== image.height) {
          canvas.width = image.width;
          canvas.height = image.height;
        }
        canvas.getContext('2d')?.drawImage(image, 0, 0);
      }
      image.close();
    } catch {
      // A frame that cannot be decoded is skipped.
    } finally {
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ t: 'ack', id }));
    }
  }
}
