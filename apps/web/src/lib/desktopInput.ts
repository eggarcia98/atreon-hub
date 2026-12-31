// Mouse, keyboard and touch input for the room browser's page, turned into
// the stream's `mouse`, `stroke`, `wheel` and `copy` messages. Everything held
// down is remembered, so that it can be let go when focus or the pointer is
// lost.

type Point = { x: number; y: number };

type Message = { t: string; [key: string]: unknown };

export type DesktopInputHost = {
  send: (message: Message) => void;
  /** A pointer position in the page's own pixels. */
  at: (e: { clientX: number; clientY: number; pointerId: number }) => Point;
  /** Moves to the address bar. */
  onaddress: () => void;
  /** Printable keys arrive as input events: an on-screen keyboard. */
  textAsInput: () => boolean;
};

/** The DOM's `buttons` bits, which Chrome takes as they are. */
const BUTTONS = [
  [1, 'left'],
  [2, 'right'],
  [4, 'middle'],
] as const;

type Button = (typeof BUTTONS)[number][1];

/** Clicks closer than this, in time and distance, count together. */
const CLICK_MS = 500;
const CLICK_PX = 4;
/** A finger held still this long presses; further than this, it drags. */
const LONG_PRESS_MS = 500;
const SLOP_PX = 10;

const MODIFIERS = ['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'CapsLock'];

type Stroke = { key: string; code: string; vk: number; location: number };

const mac = /Mac|iPhone|iPad/.test(navigator.platform);

type Keys = { altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean };

/** Alt 1, Ctrl 2, Meta 4, Shift 8. The page runs on Linux, so Cmd is Ctrl. */
function modifiers(e: Keys): number {
  const ctrl = e.ctrlKey || (mac && e.metaKey);
  const meta = !mac && e.metaKey;
  return (e.altKey ? 1 : 0) | (ctrl ? 2 : 0) | (meta ? 4 : 0) | (e.shiftKey ? 8 : 0);
}

export class DesktopInput {
  // Mouse.
  private held = 0;
  private position: Point = { x: 0, y: 0 };
  private readonly clicks: Record<Button, number> = { left: 1, right: 1, middle: 1 };
  private last = { button: '', time: 0, x: 0, y: 0, count: 0 };
  private move: Message | null = null;
  private scroll: { x: number; y: number; dx: number; dy: number } | null = null;
  private frame = 0;
  // Touch: one finger at a time.
  private finger: {
    id: number;
    mode: 'press' | 'held' | 'scroll' | 'drag' | 'none';
    x: number;
    y: number;
    start: Point;
    last: Point;
    timer: ReturnType<typeof setTimeout>;
  } | null = null;
  // Keyboard.
  private readonly keys = new Map<string, Stroke>();

  constructor(private readonly host: DesktopInputHost) {}

  // ----- pointer -------------------------------------------------------------

  /** Returns whether a finger started a gesture here. */
  down(e: PointerEvent): boolean {
    if (e.pointerType !== 'touch') {
      this.position = this.host.at(e);
      this.sync(e);
      return false;
    }
    if (this.finger) {
      // A second finger ends the gesture.
      this.endGesture();
      return false;
    }
    const start = this.host.at(e);
    this.finger = {
      id: e.pointerId,
      mode: 'press',
      x: e.clientX,
      y: e.clientY,
      start,
      last: start,
      timer: setTimeout(() => {
        if (this.finger?.mode === 'press') this.finger.mode = 'held';
      }, LONG_PRESS_MS),
    };
    return true;
  }

  moved(e: PointerEvent): void {
    if (e.pointerType === 'touch') {
      this.drag(e);
      return;
    }
    // A button pressed elsewhere and dragged here is not the page's.
    if (!this.held && e.buttons) return;
    this.position = this.host.at(e);
    // A second button pressed or released arrives as a move.
    if (this.held && (e.buttons & 7) !== this.held) this.sync(e);
    else this.queueMove(modifiers(e));
  }

  /** Returns whether a finger tapped. */
  up(e: PointerEvent): boolean {
    if (e.pointerType !== 'touch') {
      this.position = this.host.at(e);
      this.sync(e);
      return false;
    }
    const finger = this.finger;
    if (!finger || finger.id !== e.pointerId) return false;
    clearTimeout(finger.timer);
    this.finger = null;
    const mods = modifiers(e);
    if (finger.mode === 'press' || finger.mode === 'held') {
      const button = finger.mode === 'press' ? 'left' : 'right';
      this.position = finger.start;
      this.mouse('move', 'none', mods, 0);
      this.press(button, e.timeStamp, finger.x, finger.y, mods);
      this.release(button, mods);
    } else if (finger.mode === 'drag') {
      this.position = this.host.at(e);
      this.release('left', mods);
    } else {
      this.flush();
    }
    return finger.mode === 'press';
  }

  /** The browser took the pointer away, or capture ended. */
  lost(e: PointerEvent): void {
    if (e.pointerType === 'touch') {
      if (this.finger?.id !== e.pointerId) return;
      this.endGesture();
      this.finger = null;
    } else {
      this.releaseButtons();
    }
  }

  wheel(e: WheelEvent, p: Point): void {
    // Some browsers count lines or pages, not pixels.
    const unit = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 800 : 1;
    this.host.send({ t: 'wheel', x: p.x, y: p.y, dx: e.deltaX * unit, dy: e.deltaY * unit, mods: modifiers(e) });
  }

  private drag(e: PointerEvent): void {
    const finger = this.finger;
    if (!finger || finger.id !== e.pointerId || finger.mode === 'none') return;
    const far = Math.hypot(e.clientX - finger.x, e.clientY - finger.y) > SLOP_PX;
    const p = this.host.at(e);
    if (finger.mode === 'press') {
      if (!far) return;
      clearTimeout(finger.timer);
      finger.mode = 'scroll';
    } else if (finger.mode === 'held') {
      if (!far) return;
      finger.mode = 'drag';
      this.position = finger.start;
      this.mouse('move', 'none', 0, 0);
      this.press('left', e.timeStamp, finger.x, finger.y, 0);
    }
    if (finger.mode === 'drag') {
      this.position = p;
      this.queueMove(0);
    } else {
      this.scroll ??= { ...finger.start, dx: 0, dy: 0 };
      this.scroll.dx += finger.last.x - p.x;
      this.scroll.dy += finger.last.y - p.y;
      this.schedule();
    }
    finger.last = p;
  }

  private endGesture(): void {
    if (!this.finger) return;
    clearTimeout(this.finger.timer);
    if (this.finger.mode === 'drag') this.releaseButtons();
    this.finger.mode = 'none';
  }

  /** Sends what changed between the buttons held and the event's. */
  private sync(e: PointerEvent): void {
    const mods = modifiers(e);
    for (const [bit, button] of BUTTONS) {
      if (e.buttons & bit && !(this.held & bit)) this.press(button, e.timeStamp, e.clientX, e.clientY, mods);
      else if (!(e.buttons & bit) && this.held & bit) this.release(button, mods);
    }
  }

  private press(button: Button, time: number, x: number, y: number, mods: number): void {
    const last = this.last;
    const again =
      last.button === button && time - last.time <= CLICK_MS && Math.hypot(x - last.x, y - last.y) <= CLICK_PX;
    const count = again ? Math.min(last.count + 1, 3) : 1;
    this.last = { button, time, x, y, count };
    this.clicks[button] = count;
    this.held |= BUTTONS.find((b) => b[1] === button)![0];
    this.flush();
    this.mouse('down', button, mods, count);
  }

  private release(button: Button, mods: number): void {
    this.flush();
    this.held &= ~BUTTONS.find((b) => b[1] === button)![0];
    this.mouse('up', button, mods, this.clicks[button]);
  }

  private releaseButtons(): void {
    for (const [bit, button] of BUTTONS) if (this.held & bit) this.release(button, 0);
  }

  private mouse(kind: 'move' | 'down' | 'up', button: Button | 'none', mods: number, clicks: number): void {
    this.host.send({ t: 'mouse', kind, ...this.position, button, buttons: this.held, clicks, mods });
  }

  /** At most one move for each frame of the screen. */
  private queueMove(mods: number): void {
    const button = BUTTONS.find(([bit]) => this.held & bit)?.[1] ?? 'none';
    this.move = { t: 'mouse', kind: 'move', ...this.position, button, buttons: this.held, clicks: 0, mods };
    this.schedule();
  }

  private schedule(): void {
    this.frame ||= requestAnimationFrame(() => this.flush());
  }

  private flush(): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    if (this.move) this.host.send(this.move);
    this.move = null;
    if (this.scroll) this.host.send({ t: 'wheel', ...this.scroll, mods: 0 });
    this.scroll = null;
  }

  // ----- keyboard ------------------------------------------------------------

  keydown(e: KeyboardEvent): void {
    // The app's shortcuts stay out; the keys that close a tab are caught earlier.
    e.stopPropagation();
    // Composing: the text arrives as input events.
    if (e.isComposing || e.keyCode === 229 || ['Dead', 'Process', 'Unidentified'].includes(e.key)) return;
    const altGr = e.getModifierState('AltGraph');
    const ctrl = !altGr && (e.ctrlKey || (mac && e.metaKey));
    const meta = !mac && e.metaKey;
    const letter = /^[a-z]$/i.test(e.key) ? e.key.toLowerCase() : e.code.startsWith('Key') ? e.code.slice(3).toLowerCase() : '';
    // Left to this browser, whose `paste` event brings the text.
    if ((ctrl && !e.altKey && letter === 'v') || (e.shiftKey && e.key === 'Insert')) return;
    const printable = [...e.key].length === 1;
    // AltGr, and Option on a Mac, type characters.
    const types = printable && !ctrl && !meta && (!e.altKey || mac || altGr);
    if (types && this.host.textAsInput()) return;
    e.preventDefault();

    const plain = !e.altKey && !meta;
    if (e.key === 'F5' || (ctrl && plain && letter === 'r')) {
      if (!e.repeat) this.host.send({ t: 'reload' });
      return;
    }
    if (ctrl && plain && !e.shiftKey && letter === 'l') {
      this.host.onaddress();
      return;
    }
    if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      this.host.send({ t: e.key === 'ArrowLeft' ? 'back' : 'forward' });
      return;
    }
    // Asked before the key acts, so that a cut still has its selection.
    if (ctrl && plain && !e.shiftKey && (letter === 'c' || letter === 'x')) this.host.send({ t: 'copy' });

    const command = mac && e.key === 'Meta';
    const stroke: Stroke = {
      key: command ? 'Control' : e.key,
      code: command ? e.code.replace('Meta', 'Control') : e.code,
      vk: command ? 17 : e.keyCode,
      location: e.location,
    };
    const mods = types ? modifiers(e) & 8 : modifiers(e);
    const text = types ? e.key : e.key === 'Enter' && !ctrl && !meta ? '\r' : undefined;
    this.host.send({ t: 'stroke', down: true, ...stroke, mods, repeat: e.repeat, text });
    // A Mac sends no keyup for a key pressed with Cmd: both go at once.
    if ((ctrl || meta) && !MODIFIERS.includes(e.key)) {
      this.host.send({ t: 'stroke', down: false, ...stroke, mods, repeat: false });
    } else {
      this.keys.set(e.code || e.key, stroke);
    }
  }

  keyup(e: KeyboardEvent): void {
    e.stopPropagation();
    const id = e.code || e.key;
    const stroke = this.keys.get(id);
    if (stroke) {
      e.preventDefault();
      this.keys.delete(id);
      this.host.send({ t: 'stroke', down: false, ...stroke, mods: modifiers(e), repeat: false });
    }
    // Keys released while Cmd was down sent nothing either.
    if (mac && e.key === 'Meta') this.releaseKeys();
  }

  releaseKeys(): void {
    for (const stroke of this.keys.values()) {
      this.host.send({ t: 'stroke', down: false, ...stroke, mods: 0, repeat: false });
    }
    this.keys.clear();
  }

  /** Lets go of every key and button. */
  releaseAll(): void {
    this.endGesture();
    this.finger = null;
    this.releaseButtons();
    this.releaseKeys();
    this.flush();
  }
}
