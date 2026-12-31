<script lang="ts">
  // The simulated phone's screen: its picture, framed in the desktop panel,
  // and the input sent back to it (touch, wheel, keyboard, paste). With
  // `desktop` it is the room browser's page: a full mouse and keyboard, and
  // gestures for a finger.
  import { onMount, type Snippet } from 'svelte';
  import { cssColor, frameOf, hostOf, isDark, fitsMessage, type ProfileId } from './deviceFrame';
  import { DesktopInput } from './desktopInput';
  import type { DeviceLink } from './devices.svelte';

  let {
    link,
    phone = false,
    keyboardOpen = $bindable(false),
    empty,
    desktop = false,
    onaddress = () => {},
  }: {
    link: DeviceLink;
    phone?: boolean;
    keyboardOpen?: boolean;
    /** Shown while there is no device. */
    empty: Snippet;
    desktop?: boolean;
    /** Ctrl+L in the browser's page. */
    onaddress?: () => void;
  } = $props();

  const ZERO_WIDTH = '\u200b';
  const KEYS = ['Backspace', 'Tab', 'Enter', 'Escape', 'ArrowLeft', 'ArrowUp', 'ArrowRight', 'ArrowDown', 'Delete', 'Home', 'End'];

  let stage: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let field: HTMLInputElement;
  let safe: HTMLDivElement;
  let space = $state({ width: 0, height: 0 });

  const device = $derived(link.device);
  const view = $derived(device ? frameOf(device, link.state?.profiles ?? {}, phone, space) : null);
  const host = $derived(device ? hostOf(device.url) : '');

  // ----- the phone's own size, lent to the device ------------------------------

  /** Devices given a fixed profile from this phone, which keep it. */
  const fixed = new Set<number>();
  let lent = '';
  let later: ReturnType<typeof setTimeout> | undefined;

  const typing = () => !!window.visualViewport && window.visualViewport.height < window.innerHeight - 120;

  function ownSize() {
    const box = stage.getBoundingClientRect();
    const inset = getComputedStyle(safe);
    return {
      w: box.width,
      h: box.height,
      dpr: window.devicePixelRatio,
      inset: {
        top: parseFloat(inset.paddingTop) || 0,
        bottom: typing() ? 0 : parseFloat(inset.paddingBottom) || 0,
      },
    };
  }

  function lendSize(reveal = false) {
    const d = link.device;
    if (!d) return;
    const custom = ownSize();
    if (!custom.w || !custom.h) return;
    const next = JSON.stringify([d.id, custom]);
    if (next === lent && !reveal) return;
    lent = next;
    link.send({ t: 'profile', profile: 'screen', standalone: d.standalone, reveal, custom });
  }

  /** Changes the device's profile or PWA mode, as picked in the controls. */
  export function setProfile(profile: ProfileId, standalone: boolean) {
    const d = link.device;
    // Only a phone has a size to lend, and the browser's page has no profile.
    if (!d || profile === 'desktop' || (profile === 'screen' && !phone)) return;
    if (profile === 'screen') {
      fixed.delete(d.id);
      lent = '';
    } else {
      fixed.add(d.id);
    }
    const custom = profile === 'screen' ? ownSize() : null;
    link.send({ t: 'profile', profile, standalone, reveal: false, custom });
  }

  /** The browser's page takes the size of the view last shown or resized. */
  function sizePage() {
    const d = link.device;
    // A keyboard opened for the address, not for the page, changes nothing.
    if (!d || (typing() && document.activeElement !== field)) return;
    const box = stage.getBoundingClientRect();
    const size = { w: Math.round(box.width), h: Math.round(box.height), dpr: window.devicePixelRatio };
    if (!size.w || !size.h) return;
    const next = JSON.stringify([d.id, size]);
    if (next === lent) return;
    lent = next;
    link.send({ t: 'size', ...size, reveal: typing() });
  }

  function resized() {
    const box = stage.getBoundingClientRect();
    space = { width: box.width, height: box.height };
    if (desktop) {
      clearTimeout(later);
      later = setTimeout(sizePage, 120);
      return;
    }
    const d = link.device;
    if (!phone || !d || d.profile !== 'screen') return;
    clearTimeout(later);
    later = setTimeout(() => {
      // A keyboard opened for a field of the app, not of the device, changes nothing.
      if (typing() && document.activeElement !== field) return;
      lendSize(typing());
    }, 120);
  }

  // ----- touch -------------------------------------------------------------------

  const points = new Map<number, { x: number; y: number; id: number }>();
  let moving = false;
  let hits = 0;
  let released = true;
  let answer: boolean | null = null;
  let startY = 0;
  let tapped = false;

  function at(e: { clientX: number; clientY: number; pointerId: number }) {
    const box = canvas.getBoundingClientRect();
    const scale = view?.scale ?? 1;
    return { x: (e.clientX - box.left) / scale, y: (e.clientY - box.top) / scale, id: e.pointerId % 1000 };
  }

  const touch = (kind: string, list = [...points.values()]) => link.send({ t: 'touch', kind, points: list });

  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    // Is it a text field? Asked now, because iPhone opens the keyboard only
    // while the finger lifts.
    if (phone && !points.size) {
      released = false;
      answer = null;
      startY = e.clientY;
      const p = at(e);
      link.send({ t: 'hit', n: ++hits, x: p.x, y: p.y });
    }
    if (!phone) canvas.focus();
    canvas.setPointerCapture(e.pointerId);
    points.set(e.pointerId, at(e));
    touch('touchStart');
  }

  function move(e: PointerEvent) {
    if (!points.has(e.pointerId)) return;
    points.set(e.pointerId, at(e));
    if (moving) return;
    moving = true;
    requestAnimationFrame(() => {
      moving = false;
      if (points.size) touch('touchMove');
    });
  }

  function up(e: PointerEvent) {
    released = true;
    tapped = Math.abs(e.clientY - startY) < 12;
    if (phone && tapped) keyboard();
    // While other fingers stay down, name the one that lifted: Chrome releases
    // the points a touchEnd lists, and all of them when it lists none.
    if (points.delete(e.pointerId)) touch('touchEnd', points.size ? [at(e)] : []);
  }

  function cancel() {
    answer = null;
    released = false;
    if (!points.size) return;
    points.clear();
    touch('touchCancel', []);
  }

  // ----- the browser's page ----------------------------------------------------------

  const page = new DesktopInput({
    send: (message) => link.send(message),
    // Without the finger's id: `id` in a message names the device.
    at: (e) => {
      const { x, y } = at(e);
      return { x, y };
    },
    onaddress: () => onaddress(),
    textAsInput: () => phone,
  });
  let composing = false;

  function pointerDown(e: PointerEvent) {
    if (!desktop) return down(e);
    e.preventDefault();
    canvas.setPointerCapture(e.pointerId);
    // A mouse types here at once; a finger only on a text field.
    if (e.pointerType !== 'touch') focusPage();
    if (!page.down(e)) return;
    released = false;
    tapped = false;
    answer = null;
    const p = at(e);
    link.send({ t: 'hit', n: ++hits, x: p.x, y: p.y });
  }

  function pointerUp(e: PointerEvent) {
    if (!desktop) return up(e);
    const tap = page.up(e);
    if (e.pointerType !== 'touch') return;
    released = true;
    tapped = tap;
    // A scroll or a long press leaves the keyboard as it is.
    if (tap) keyboard();
    else hits++;
  }

  function focusPage() {
    if (document.activeElement === field) return;
    reset();
    field.focus({ preventScroll: true });
  }

  function release() {
    if (desktop) page.releaseAll();
  }

  // ----- keyboard ------------------------------------------------------------------

  function keyboard() {
    if (answer === null) return;
    if (answer) openKeyboard();
    else field.blur();
  }

  /** The field always holds one character, so that Backspace is seen. */
  const reset = () => (field.value = ZERO_WIDTH);

  function openKeyboard() {
    reset();
    field.focus({ preventScroll: true });
  }

  export function focusScreen() {
    if (desktop) focusPage();
    else canvas.focus();
  }

  export function closeKeyboard() {
    field.blur();
  }

  export function toggleKeyboard(open: boolean) {
    if (open) openKeyboard();
    else field.blur();
  }

  function sendText(text: string) {
    if (!text) return;
    if (fitsMessage({ id: link.current, t: 'text', text })) link.send({ t: 'text', text });
    else link.error = 'The text is too long.';
  }

  function backspace() {
    if (!desktop) return link.send({ t: 'key', key: 'Backspace' });
    const stroke = { key: 'Backspace', code: 'Backspace', vk: 8, location: 0, mods: 0, repeat: false };
    link.send({ t: 'stroke', down: true, ...stroke });
    link.send({ t: 'stroke', down: false, ...stroke });
  }

  function input(e: Event) {
    const event = e as InputEvent;
    // Safari's last input of a composition comes before it ends, unmarked.
    if (event.isComposing || (desktop && composing)) return;
    const erased = desktop
      ? event.inputType.startsWith('delete') && event.inputType.endsWith('Backward')
      : event.inputType === 'deleteContentBackward';
    if (erased) backspace();
    else sendText(field.value.replace(ZERO_WIDTH, ''));
    reset();
  }

  function composed(e: CompositionEvent) {
    composing = false;
    sendText(e.data);
    reset();
  }

  /** A hardware keyboard on the desktop. Shift+Tab leaves the screen. */
  function key(e: KeyboardEvent) {
    if (e.metaKey || e.ctrlKey || e.isComposing || (e.key === 'Tab' && e.shiftKey)) return;
    if (e.key.length === 1) sendText(e.key);
    else if (KEYS.includes(e.key)) link.send({ t: 'key', key: e.key });
    else return;
    e.preventDefault();
  }

  function paste(e: ClipboardEvent) {
    if (document.activeElement !== canvas && document.activeElement !== field) return;
    e.preventDefault();
    sendText(e.clipboardData?.getData('text') ?? '');
  }

  onMount(() => {
    link.canvas = canvas;
    link.onhit = (n, text) => {
      if (n !== hits) return;
      answer = text;
      if (released) keyboard();
    };
    link.onwatch = (id) => {
      lent = '';
      if (desktop) sizePage();
      // On a phone, a device takes this screen's size when it is shown.
      else if (phone && !fixed.has(id)) lendSize();
    };
    link.onrelease = release;
    const observer = new ResizeObserver(resized);
    observer.observe(stage);
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const p = at({ clientX: e.clientX, clientY: e.clientY, pointerId: 0 });
      if (desktop) page.wheel(e, p);
      else link.send({ t: 'wheel', x: p.x, y: p.y, dx: e.deltaX, dy: e.deltaY });
    };
    // iPhone may allow the keyboard only here.
    const lifted = () => {
      if ((phone || desktop) && tapped) keyboard();
    };
    canvas.addEventListener('wheel', wheel, { passive: false });
    canvas.addEventListener('touchend', lifted);
    return () => {
      release();
      link.onrelease = () => {};
      clearTimeout(later);
      observer.disconnect();
      canvas.removeEventListener('wheel', wheel);
      canvas.removeEventListener('touchend', lifted);
      link.canvas = null;
    };
  });
</script>

<svelte:document onpaste={paste} />
<svelte:window onblur={release} />

<div class="stage" class:desktop class:typing={desktop && !phone && keyboardOpen} bind:this={stage}>
  {#if !device}<div class="empty">{@render empty()}</div>{/if}
  <div
    class="device"
    class:framed={view?.framed}
    class:ios={view?.ios}
    hidden={!device}
    style={device && view
      ? `width:${device.w}px;height:${view.height}px;transform:translate(-50%,-50%) scale(${view.scale})`
      : undefined}
  >
    {#if device && view}
      <div
        class="sys"
        class:over={device.under}
        aria-hidden="true"
        style={device.under
          ? undefined
          : `height:${view.top}px;${view.app ? `background:${cssColor(device.color)};color:${isDark(device.color) ? '#fff' : '#111'}` : ''}`}
      >
        {#if view.framed}
          <span class="time">9:41</span>
          <div class="island"></div>
          {#if !view.ios && !view.app}<div class="address" style="top:56px">{host}</div>{/if}
        {/if}
      </div>
    {/if}
    <!-- The device takes keys and touches of its own. -->
    <!-- svelte-ignore a11y_no_interactive_element_to_noninteractive_role -->
    <canvas
      bind:this={canvas}
      tabindex="0"
      role="application"
      aria-label={desktop
        ? 'Browser screen. Keys typed here go to the page; Ctrl+L moves to the address.'
        : 'Device screen. Keys typed here go to the device; Shift+Tab leaves.'}
      style={device ? `width:${device.w}px;height:${device.h}px` : undefined}
      onpointerdown={pointerDown}
      onpointermove={(e) => (desktop ? page.moved(e) : move(e))}
      onpointerup={pointerUp}
      onpointercancel={(e) => (desktop ? page.lost(e) : cancel())}
      onlostpointercapture={(e) => desktop && page.lost(e)}
      oncontextmenu={(e) => desktop && e.preventDefault()}
      onmousedown={(e) => desktop && e.preventDefault()}
      onfocus={() => desktop && !phone && focusPage()}
      onkeydown={(e) => !desktop && key(e)}
    ></canvas>
    {#if device && view}
      <div class="sys" aria-hidden="true" style="height:{view.bottom}px;{view.app ? `background:${cssColor(device.bg)}` : ''}">
        {#if view.framed}
          {#if view.ios && !view.app}<div class="address" style="top:12px">{host}</div>{/if}
          <div class="home" style:background={view.app && isDark(device.bg) ? '#fff' : '#111'}></div>
        {/if}
      </div>
    {/if}
  </div>
</div>
<div class="safe" bind:this={safe} aria-hidden="true"></div>
<input
  class="field"
  bind:this={field}
  type="text"
  tabindex="-1"
  autocapitalize="off"
  autocomplete="off"
  autocorrect="off"
  spellcheck="false"
  aria-label={desktop ? 'Browser keyboard. Ctrl+L moves to the address.' : 'Device keyboard'}
  oninput={input}
  oncompositionstart={() => (composing = true)}
  oncompositionend={composed}
  onkeydown={(e) => {
    if (desktop) page.keydown(e);
    else if (e.key === 'Enter' && !e.isComposing) link.send({ t: 'key', key: 'Enter' });
  }}
  onkeyup={(e) => desktop && page.keyup(e)}
  onfocus={() => (keyboardOpen = true)}
  onblur={() => {
    keyboardOpen = false;
    composing = false;
    release();
  }}
/>

<style>
  .stage {
    flex: 1;
    min-height: 0;
    position: relative;
    overflow: hidden;
    background: var(--sunken);
  }

  .empty {
    padding: 40px 20px;
    color: var(--ink-3);
    text-align: center;
    overflow-wrap: anywhere;
  }

  .device {
    position: absolute;
    left: 50%;
    top: 50%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: #fff;
    color: #111;
  }

  .device[hidden] {
    display: none;
  }

  /* The drawn phone: the device's own colours, not the app's. */
  .device.framed {
    border-radius: 42px;
    box-shadow:
      0 0 0 2px #4a4e56,
      0 0 0 11px #0b0c0e,
      0 0 0 13px #8d9199,
      0 18px 40px -8px oklch(0.24 0.02 255 / 35%);
  }

  .device.framed.ios {
    border-radius: 55px;
  }

  canvas {
    display: block;
    flex-shrink: 0;
    touch-action: none;
    outline: 0;
  }

  canvas:focus-visible {
    outline: 3px solid var(--accent);
    outline-offset: -3px;
  }

  .desktop canvas {
    user-select: none;
    -webkit-user-select: none;
    -webkit-touch-callout: none;
  }

  /* Keys go to the page. */
  .typing canvas {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  .sys {
    position: relative;
    flex: none;
    background: #f3f3f6;
    font: 600 16px var(--font-ui);
  }

  .over {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    z-index: 2;
    background: none;
    color: #fff;
    pointer-events: none;
  }

  .time {
    position: absolute;
    left: 44px;
    top: 19px;
  }

  .island {
    position: absolute;
    left: 50%;
    top: 14px;
    width: 24px;
    height: 24px;
    border-radius: 12px;
    background: #000;
    transform: translateX(-50%);
  }

  .ios .island {
    top: 11px;
    width: 124px;
    height: 36px;
    border-radius: 18px;
  }

  .address {
    position: absolute;
    left: 16px;
    right: 16px;
    height: 44px;
    line-height: 44px;
    padding: 0 14px;
    border-radius: 22px;
    background: #e2e3e8;
    color: #111;
    font-weight: 400;
    text-align: center;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .home {
    position: absolute;
    bottom: 8px;
    left: 50%;
    z-index: 2;
    width: 136px;
    height: 5px;
    border-radius: 3px;
    transform: translateX(-50%);
    pointer-events: none;
  }

  .field {
    position: fixed;
    left: 0;
    top: 0;
    width: 1px;
    height: 1px;
    padding: 0;
    border: 0;
    opacity: 0;
    font-size: 16px;
    pointer-events: none;
  }

  .safe {
    position: fixed;
    visibility: hidden;
    padding: env(safe-area-inset-top) 0 env(safe-area-inset-bottom);
  }

  /* Phone: the device is the screen, over the app's own colour. */
  :global(html.phone) {
    .stage {
      background: var(--device-page, var(--canvas));
    }

    .field {
      min-height: 0;
    }
  }
</style>
