<script lang="ts">
  // Live terminal for one run, over the terminal WebSocket.
  // The server sends a snapshot (the current screen) and then live output.
  // Only the controlling client may type and resize; others watch. When no
  // client is in control, this one takes control and focus by itself, so the
  // operator can type at once; taking it from another client stays explicit.
  // The view fills its parent, which sets the height. With `autofocus` off
  // (the console beside an agent) it takes the keyboard only when clicked.
  import { onDestroy, onMount, tick } from 'svelte';
  import { FitAddon } from '@xterm/addon-fit';
  import { Terminal, type ILink } from '@xterm/xterm';
  import '@xterm/xterm/css/xterm.css';
  import { errorMessage, pasteImage, terminalAuthMessage, terminalUrl } from './api';
  import { reconnectingTerminals } from './data.svelte';
  import { layout } from './layout.svelte';
  import Icon from './Icon.svelte';
  import { TERMINAL_THEMES, type TerminalTheme } from './terminalTheme';

  // Being in control is the normal case and shows nothing; a small notice
  // appears over the terminal for watching, actions and run outcomes.
  // `edge` rounds only the corners on that side, to join two terminals into
  // one surface.
  let {
    runId,
    onexit,
    onover,
    ongone,
    autofocus = true,
    agentInput = false,
    active = true,
    edge = 'all',
    theme = 'dark',
  }: {
    runId: string;
    onexit?: () => void;
    /** The run had already ended when the terminal attached. */
    onover?: () => void;
    /** The server no longer has the run, such as after it restarted. */
    ongone?: () => void;
    autofocus?: boolean;
    agentInput?: boolean;
    active?: boolean;
    edge?: 'all' | 'top' | 'bottom';
    theme?: TerminalTheme;
  } = $props();

  type Controller = 'me' | 'other' | null;
  type Outcome = { state: string; exit_code: number | null; exit_signal: number | null };

  let container: HTMLDivElement;
  let term: Terminal;
  let fit: FitAddon;
  let socket: WebSocket | null = null;
  let observer: ResizeObserver | null = null;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  const connection = Symbol();
  let resizeTimer: ReturnType<typeof setTimeout> | undefined;
  let disposed = false;

  let controller = $state<Controller>(null);
  let outcome = $state<Outcome | null>(null);
  let connected = $state(false);
  let ctrl = $state(false);
  let releasePending = $state(false);
  let releasedOnPhone = false;
  let fitFrame = 0;
  let canType = $derived(connected && active && controller === 'me' && !releasePending && !outcome);

  let clipboard: HTMLDialogElement;
  let screenText = $state('');
  let readingClipboard = $state(false);

  function openClipboard() {
    // Freeze the viewport so new output cannot move a native touch selection.
    const buffer = term.buffer.active;
    let text = '';
    for (let row = 0; row < term.rows; row++) {
      const line = buffer.getLine(buffer.viewportY + row);
      if (!line) break;
      if (row && !line.isWrapped) text += '\n';
      text += line.translateToString(true);
    }
    screenText = term.getSelection() || text.trimEnd();
    clipboard.showModal();
  }

  async function pasteClipboard() {
    if (!canType || readingClipboard || pasting) return;
    const sourceSocket = socket;
    const stillActive = () => !disposed && canType && socket === sourceSocket;
    readingClipboard = true;
    try {
      // Read inside the tap gesture. Never poll the device clipboard.
      const items = navigator.clipboard?.read ? await navigator.clipboard.read() : null;
      const textItem = items?.find((item) => item.types.includes('text/plain'));
      const image = items?.find((item) => item.types.includes('image/png'));
      if (!textItem && image) {
        const blob = await image.getType('image/png');
        if (stillActive()) await sendFiles([{ file: new File([blob], 'clipboard.png', { type: blob.type }) }]);
        return;
      }
      const text = textItem ? await (await textItem.getType('text/plain')).text()
        : items ? '' : await navigator.clipboard.readText();
      if (!stillActive()) return;
      if (text) {
        ctrl = false;
        term.paste(text);
        return;
      }
      notice = 'No text or image to paste.';
    } catch {
      if (!stillActive()) return;
      notice = 'Allow clipboard access to paste.';
    } finally {
      readingClipboard = false;
    }
    const message = notice;
    setTimeout(() => {
      if (notice === message) notice = '';
    }, 4000);
  }

  $effect(() => {
    if (!active) clipboard?.close();
  });

  const phoneKeys = [
    { label: 'Esc', data: '\x1b' },
    { label: 'Tab', data: '\t' },
    { label: '←', name: 'Left', arrow: 'D' },
    { label: '↑', name: 'Up', arrow: 'A' },
    { label: '↓', name: 'Down', arrow: 'B' },
    { label: '→', name: 'Right', arrow: 'C' },
    { label: 'Enter', data: '\r' },
    { label: 'y', name: 'Type y', data: 'y' },
    { label: 'n', name: 'Type n', data: 'n' },
  ];

  function phoneKey(key: (typeof phoneKeys)[number]) {
    const prefix = term.modes.applicationCursorKeysMode ? '\x1bO' : '\x1b[';
    const data = key.arrow ? (ctrl ? '\x1b[1;5' : prefix) + key.arrow : key.data;
    if (data) term.input(data, true);
  }
  let notice = $state('');
  /** Files being sent to the server, after a paste or drop. */
  let pasting = $state(0);
  let dropping = $state(false);
  /** Text the agent copied (OSC 52) that the browser would not take without a click. */
  let pendingCopy = $state<string | null>(null);
  let copiedNote = $state(false);
  /** A link the agent asked to open (`atreon open-url`), waiting for a click. */
  let pendingLink = $state<string | null>(null);

  const mac = /Mac|iPhone|iPad/.test(navigator.platform);
  /** Largest text an agent may copy at once. */
  const MAX_COPY = 1024 * 1024;
  /** Longest link an agent may ask to open, as `atreon open-url` allows. */
  const MAX_LINK = 4096;

  /**
   * Copies to this computer's clipboard. Safari and the desktop app accept
   * it only during a key press or click, so a call outside one may fail.
   */
  async function writeClipboard(text: string): Promise<boolean> {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Older path, also bound to a user action.
      const area = document.createElement('textarea');
      area.value = text;
      area.style.position = 'fixed';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      let ok = false;
      try {
        ok = document.execCommand('copy');
      } catch {
        ok = false;
      }
      area.remove();
      term?.focus();
      return ok;
    }
  }

  function flashCopied() {
    copiedNote = true;
    setTimeout(() => (copiedNote = false), 1200);
  }

  function onKey(e: KeyboardEvent): boolean {
    if (e.type !== 'keydown' || e.isComposing || e.altKey) return true;
    const combo = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
    if (agentInput && e.key === 'Enter' && e.shiftKey && !e.metaKey && !e.ctrlKey) {
      e.preventDefault();
      // Use the terminal's Alt+Enter sequence for the agent's newline binding.
      term.input('\x1b\r', true);
      return false;
    }
    if (mac && combo && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      e.preventDefault();
      // Match xterm's Home and End keys in either cursor mode.
      const prefix = term.modes.applicationCursorKeysMode ? '\x1bO' : '\x1b[';
      term.input(prefix + (e.key === 'ArrowLeft' ? 'H' : 'F'), true);
      return false;
    }
    if (!combo) return true;
    // Let the browser dispatch paste once, without xterm also sending Ctrl+V.
    const key = e.key.toLowerCase();
    if (key === 'v' || (key === 'c' && hasTouchSelection())) return false;
    // Copy a selection with the client shortcut. Without one, Ctrl+C can interrupt.
    if (key !== 'c' || !term.hasSelection()) return true;
    e.preventDefault();
    const text = term.getSelection();
    void writeClipboard(text).then((ok) => {
      if (ok) {
        term.clearSelection();
        flashCopied();
      }
    });
    return false;
  }

  /** OSC 52: an agent (Claude Code's /copy, OpenCode's selection) sets the clipboard. */
  function onOsc52(data: string): boolean {
    const [, payload] = data.split(';', 2);
    // `?` asks to read the clipboard: never answered.
    if (!payload || payload === '?' || payload.length > (MAX_COPY * 4) / 3 + 4) return true;
    let text: string;
    try {
      text = new TextDecoder().decode(fromBase64(payload));
    } catch {
      return true;
    }
    void writeClipboard(text).then((ok) => {
      if (ok) {
        flashCopied();
        pendingCopy = null;
      } else {
        pendingCopy = text;
      }
    });
    return true;
  }

  /** The link as an absolute http(s) URL, or null: nothing else is opened. */
  function webLink(text: string): string | null {
    try {
      const url = new URL(text.trim());
      return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
    } catch {
      return null;
    }
  }

  /**
   * Opens a link on this computer: a new tab in a browser; the desktop app
   * sends new windows to the default browser. Always from a click.
   */
  function openLink(text: string) {
    const url = webLink(text);
    if (url) window.open(url, '_blank', 'noopener,noreferrer');
  }

  /** Links open with Cmd+click (macOS) or Ctrl+click, as in other terminals. */
  function linkClick(e: MouseEvent): boolean {
    return mac ? e.metaKey : e.ctrlKey;
  }

  /** OSC 7717 (`atreon open-url`, the run's BROWSER): offer the link. */
  function onOpenUrl(data: string): boolean {
    if (data.length <= MAX_LINK) pendingLink = webLink(data);
    return true;
  }

  function openPendingLink() {
    if (pendingLink !== null) openLink(pendingLink);
    pendingLink = null;
    term.focus();
  }

  /** Plain http(s) URLs in the output, also when a long one wraps. */
  const URL_RE = /https?:\/\/[^\s"'<>`]+/g;

  function provideLinks(y: number, callback: (links: ILink[] | undefined) => void) {
    const buffer = term.buffer.active;
    // The logical line around row y (1-based): its first row and its text.
    let start = y - 1;
    while (start > 0 && buffer.getLine(start)?.isWrapped) start--;
    let end = y - 1;
    while (buffer.getLine(end + 1)?.isWrapped) end++;
    const cols = term.cols;
    let text = '';
    for (let row = start; row <= end; row++) {
      text += buffer.getLine(row)?.translateToString(row === end) ?? '';
    }
    const links: ILink[] = [];
    for (const match of text.matchAll(URL_RE)) {
      // Trailing punctuation usually ends the sentence, not the link.
      const url = match[0].replace(/[.,;:!?)\]}]+$/, '');
      const from = match.index;
      const to = from + url.length - 1;
      const first = { x: (from % cols) + 1, y: start + Math.floor(from / cols) + 1 };
      const last = { x: (to % cols) + 1, y: start + Math.floor(to / cols) + 1 };
      if (last.y < y || first.y > y || !webLink(url)) continue;
      links.push({
        range: { start: first, end: last },
        text: url,
        activate: (e, link) => {
          if (linkClick(e)) openLink(link);
        },
      });
    }
    callback(links.length ? links : undefined);
  }

  async function copyPending() {
    if (pendingCopy !== null && (await writeClipboard(pendingCopy))) {
      pendingCopy = null;
      flashCopied();
    }
    term.focus();
  }

  const encoder = new TextEncoder();

  function fromBase64(data: string): Uint8Array {
    const binary = atob(data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  function toBase64(bytes: Uint8Array): string {
    let binary = '';
    for (const b of bytes) binary += String.fromCharCode(b);
    return btoa(binary);
  }

  function send(message: object) {
    if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message));
  }

  function sendInput(data: string) {
    send({ type: 'input', data: toBase64(encoder.encode(data)) });
  }

  // A watching phone keeps the server's cell grid and fits its rendering
  // locally. Only the controller sends a new PTY size.
  function fitPhoneScreen() {
    const root = term?.element;
    if (!root) return;
    const screen = root.querySelector<HTMLElement>('.xterm-screen');
    const width = screen?.offsetWidth ?? 0;
    const height = screen?.offsetHeight ?? 0;
    if (!layout.phone || controller === 'me' || !width || !height || !container.clientWidth || !container.clientHeight) {
      root.style.removeProperty('zoom');
      return;
    }
    const availableWidth = container.clientWidth - 10;
    const availableHeight = container.clientHeight - 16;
    root.style.zoom = String(Math.max(0.01, Math.min(1, availableWidth / width, availableHeight / height)));
  }

  function queuePhoneFit() {
    cancelAnimationFrame(fitFrame);
    fitFrame = requestAnimationFrame(fitPhoneScreen);
  }

  /** As controller, size the remote terminal to fit this window. */
  function sendFit() {
    if (!canType || document.hidden || !container.clientWidth || !container.clientHeight) return;
    const dims = fit.proposeDimensions();
    if (!dims || !Number.isFinite(dims.cols) || !Number.isFinite(dims.rows)) return;
    const cols = Math.max(2, Math.floor(dims.cols));
    const rows = Math.max(2, Math.floor(dims.rows));
    if (cols === term.cols && rows === term.rows) return;
    term.resize(cols, rows);
    send({ type: 'resize', rows, cols });
  }

  function connect() {
    if (disposed || (layout.phone && document.hidden)) return;
    const ws = new WebSocket(terminalUrl(runId));
    socket = ws;
    let attached = false;
    ws.onopen = () => ws.send(terminalAuthMessage());
    ws.onmessage = (event) => {
      if (socket !== ws) return;
      const m = JSON.parse(event.data as string);
      switch (m.type) {
        case 'snapshot':
          attached = true;
          reconnectingTerminals.delete(connection);
          connected = true;
          notice = '';
          term.reset();
          term.resize(m.cols, m.rows);
          term.write(fromBase64(m.data));
          controller = m.controller;
          outcome = m.outcome;
          if (outcome) onover?.();
          if (!layout.phone) claimIfFree();
          queuePhoneFit();
          if (controller === 'me') {
            sendFit();
            if (!layout.phone && autofocus) term.focus();
          }
          break;
        case 'output':
          term.write(fromBase64(m.data));
          break;
        case 'resized':
          if (controller !== 'me') term.resize(m.cols, m.rows);
          queuePhoneFit();
          break;
        case 'control':
          controller = m.controller;
          releasePending = false;
          fitPhoneScreen();
          if (controller === 'me') {
            if (layout.phone && !active) releaseControl();
            else if (layout.phone) void tick().then(sendFit);
            else sendFit();
            if (!layout.phone && autofocus) term.focus();
          } else if (layout.phone) {
            ctrl = false;
          }
          if (!layout.phone) claimIfFree();
          break;
        case 'exited':
          outcome = m.outcome;
          controller = null;
          onexit?.();
          break;
        case 'error':
          notice = m.message;
          // Refused before any snapshot: the run is not live on the server.
          if (!attached) {
            reconnectingTerminals.delete(connection);
            ongone?.();
          }
          break;
      }
    };
    ws.onclose = () => {
      if (socket !== ws) return;
      connected = false;
      socket = null;
      controller = null;
      releasePending = false;
      ctrl = false;
      // Reconnect for a fresh snapshot unless the run has ended. This also
      // recovers when the server dropped us for falling behind.
      if (!disposed && !outcome) {
        if (attached) reconnectingTerminals.add(connection);
        reconnectTimer = setTimeout(connect, 1500);
      }
    };
  }

  function resumeAttachment() {
    if (!layout.phone || outcome || document.hidden) return;
    clearTimeout(reconnectTimer);
    const previous = socket;
    socket = null;
    connected = false;
    controller = null;
    releasePending = false;
    ctrl = false;
    previous?.close();
    reconnectingTerminals.add(connection);
    connect();
  }

  function releaseControl(explicit = false) {
    if (explicit) releasedOnPhone = true;
    if (controller !== 'me' || releasePending || !connected) return;
    releasePending = true;
    ctrl = false;
    term.blur();
    send({ type: 'release_control' });
  }

  function takeControl() {
    releasedOnPhone = false;
    send({ type: 'take_control' });
  }

  /**
   * The agent reads the server's clipboard and files, not this computer's.
   * So an image pasted here (from any screenshot tool), a file copied and
   * pasted, or files dropped on the terminal are saved in the room on the
   * server, and their paths are pasted instead. The agents attach images
   * given as paths and can open any other file. Text pastes are left to the
   * terminal.
   */
  /** `name` keeps a file's name; without it, an image is a screenshot. */
  type Sent = { file: File; name?: string };

  async function sendFiles(files: Sent[]) {
    if (controller !== 'me' || outcome || files.length === 0) return;
    pasting = files.length;
    notice = '';
    try {
      const sourceSocket = socket;
      const paths: string[] = [];
      for (const f of files) paths.push(await pasteImage(runId, f.file, f.name));
      if (!canType || disposed || sourceSocket !== socket) return;
      term.paste(paths.join(' '));
      term.focus();
    } catch (err) {
      notice = `Not pasted: ${errorMessage(err)}`;
      setTimeout(() => (notice = ''), 6000);
    } finally {
      pasting = 0;
    }
  }

  function onPaste(e: ClipboardEvent) {
    const data = e.clipboardData;
    if (!data) return;
    const files = Array.from(data.items)
      .filter((i) => i.kind === 'file')
      .map((i) => i.getAsFile())
      .filter((f): f is File => !!f);
    if (files.length === 0) return;
    // Captured before the terminal's own handler, so the files are not lost.
    e.preventDefault();
    e.stopImmediatePropagation();
    // A lone pasted image is a screenshot; copied files keep their names.
    const screenshot = files.length === 1 && files[0].type.startsWith('image/');
    sendFiles(files.map((file) => (screenshot ? { file } : { file, name: file.name })));
  }

  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes('Files');

  function onDragOver(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    const ok = controller === 'me' && !outcome;
    if (e.dataTransfer) e.dataTransfer.dropEffect = ok ? 'copy' : 'none';
    dropping = ok;
  }

  function onDrop(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dropping = false;
    const files: Sent[] = [];
    const folders: string[] = [];
    for (const item of Array.from(e.dataTransfer?.items ?? [])) {
      if (item.kind !== 'file') continue;
      const entry = item.webkitGetAsEntry?.();
      const f = item.getAsFile();
      if (entry?.isDirectory) folders.push(entry.name);
      else if (f) files.push({ file: f, name: f.name });
    }
    if (folders.length) {
      notice = `Folders are not sent to the agent (${folders.join(', ')}); upload them in Files.`;
      setTimeout(() => (notice = ''), 6000);
    }
    sendFiles(files);
  }

  /** Takes control when nobody has it and the run is still live. */
  function claimIfFree() {
    if (connected && controller === null && !outcome && (!layout.phone || (active && !releasedOnPhone && !document.hidden))) takeControl();
  }

  // Touch scrolling. xterm 6 scrolls only on wheel events, so a one-finger
  // drag is replayed as wheel events on the spot touched. xterm then does
  // what it does for a mouse wheel: scroll back through the output, or send
  // the scroll to an agent that draws its own screen.
  let touchY: number | null = null;
  let touchMoved = false;

  let holdTimer: ReturnType<typeof setTimeout> | undefined;
  let touchX = 0;
  let selectedByHold = false;

  function hasTouchSelection() {
    const selection = window.getSelection();
    return selection && !selection.isCollapsed && container.contains(selection.anchorNode);
  }

  function cancelHold() {
    clearTimeout(holdTimer);
    touchY = null;
  }

  function touchCaret(x: number, y: number) {
    const caret = document.caretPositionFromPoint?.(x, y);
    const range = caret ? new Range() : document.caretRangeFromPoint?.(x, y);
    if (!range) return;
    if (caret) range.setStart(caret.offsetNode, caret.offset);
    const node = range.startContainer;
    if (node.nodeType !== Node.TEXT_NODE || !container.querySelector('.xterm-rows')?.contains(node)) return;
    return { node, offset: range.startOffset };
  }

  // Leave native long presses alone. Some browsers only synthesize a
  // mouse click on release, which would focus xterm and lose the selection.
  function selectTouchedWord(x: number, y: number) {
    if (!active || hasTouchSelection()) return;
    const selection = window.getSelection();
    const position = touchCaret(x, y);
    if (!selection || !position) return;
    const { node, offset } = position;
    const text = node.textContent ?? '';
    // The caret can land immediately before the first letter.
    const atStart = offset === 0 || /\s/.test(text[offset - 1]);
    selection.collapse(node, atStart && offset < text.length ? offset + 1 : offset);
    selection.modify('move', 'backward', 'word');
    selection.modify('extend', 'forward', 'word');
    selectedByHold = !!hasTouchSelection();
  }

  // xterm moves its hidden input under a right click. On a long press
  // leave the native selection and its Copy menu on the rendered text.
  function keepTouchMenu(e: MouseEvent) {
    if (touchY !== null || (e instanceof PointerEvent && e.pointerType === 'touch')) {
      e.stopPropagation();
    }
  }

  function onTouchEnd(e: TouchEvent) {
    if ((touchMoved || selectedByHold) && e.cancelable) e.preventDefault();
    cancelHold();
  }

  function onTouchStart(e: TouchEvent) {
    touchMoved = false;
    selectedByHold = false;
    cancelHold();
    if (e.touches.length !== 1) return;
    const { clientX, clientY } = e.touches[0];
    touchX = clientX;
    touchY = clientY;
    if (e.target instanceof Element && e.target.closest('.xterm-rows')) {
      holdTimer = setTimeout(() => selectTouchedWord(clientX, clientY), 650);
    }
  }

  function onTouchMove(e: TouchEvent) {
    if (touchY === null || e.touches.length !== 1 || !(e.target instanceof Element)) return;
    const { clientX, clientY } = e.touches[0];
    if (selectedByHold) {
      const position = touchCaret(clientX, clientY);
      if (position) window.getSelection()?.extend(position.node, position.offset);
      if (e.cancelable) e.preventDefault();
      return;
    }
    if (hasTouchSelection()) return;
    const deltaY = touchY - clientY;
    if (Math.abs(touchX - clientX) >= 5 || Math.abs(deltaY) >= 5) clearTimeout(holdTimer);
    if (!touchMoved && Math.abs(deltaY) < 5) return;
    touchY = clientY;
    touchMoved = true;
    e.preventDefault();
    if (layout.phone && (term.buffer.active.type === 'normal' || !canType)) {
      if (deltaY) term.scrollLines(Math.sign(deltaY) * Math.max(1, Math.round(Math.abs(deltaY) / 16)));
      return;
    }
    e.target.dispatchEvent(
      new WheelEvent('wheel', { deltaY, deltaMode: WheelEvent.DOM_DELTA_PIXEL, clientX, clientY, bubbles: true, cancelable: true }),
    );
  }

  function onPageShow(event: PageTransitionEvent) {
    if (event.persisted) resumeAttachment();
  }

  onMount(() => {
    term = new Terminal({
      cursorBlink: true,
      scrollback: 5000,
      fontFamily: "ui-monospace, 'SF Mono', 'Cascadia Mono', 'JetBrains Mono', Menlo, monospace",
      fontSize: 13,
      lineHeight: 1.15,
      theme: TERMINAL_THEMES[theme],
      // Agents that use the mouse (OpenCode) take plain drags; Option-drag
      // (Shift-drag elsewhere) still selects text to copy.
      macOptionClickForcesSelection: true,
      // OSC 8 hyperlinks, which agents print with their own text.
      linkHandler: {
        activate: (e, text) => {
          if (linkClick(e)) openLink(text);
        },
      },
    });
    fit = new FitAddon();
    term.loadAddon(fit);
    term.open(container);
    if (layout.phone && term.textarea) term.textarea.readOnly = true;
    term.attachCustomKeyEventHandler(onKey);
    term.parser.registerOscHandler(52, onOsc52);
    term.parser.registerOscHandler(7717, onOpenUrl);
    term.registerLinkProvider({ provideLinks });
    // Captured before the terminal's own handler, so an image is not lost.
    container.addEventListener('paste', onPaste, true);
    container.addEventListener('contextmenu', keepTouchMenu, true);
    container.addEventListener('touchstart', onTouchStart, { passive: true });
    container.addEventListener('touchmove', onTouchMove, { passive: false });
    container.addEventListener('touchcancel', cancelHold);
    container.addEventListener('touchend', onTouchEnd, { passive: false });
    document.addEventListener('visibilitychange', resumeAttachment);
    window.addEventListener('pageshow', onPageShow);
    term.onData((data) => {
      if (!canType) return;
      if (ctrl) {
        ctrl = false;
        if (/^[a-z@\[\\\]\^_]$/i.test(data)) {
          data = String.fromCharCode(data.toUpperCase().charCodeAt(0) & 31);
        }
      }
      sendInput(data);
    });
    term.onBinary((data) => {
      if (!canType) return;
      const bytes = Uint8Array.from(data, (c) => c.charCodeAt(0) & 0xff);
      send({ type: 'input', data: toBase64(bytes) });
    });
    observer = new ResizeObserver(() => {
      queuePhoneFit();
      clearTimeout(resizeTimer);
      resizeTimer = setTimeout(sendFit, 150);
    });
    observer.observe(container);
    connect();
  });

  $effect(() => {
    if (term) term.options.theme = TERMINAL_THEMES[theme];
  });

  $effect(() => {
    const phone = layout.phone;
    const readOnly = phone && !canType;
    const hidden = phone && !active;
    if (!term) return;
    if (term.textarea) term.textarea.readOnly = readOnly;
    if (hidden && connected) releaseControl();
    else if (phone) claimIfFree();
    queuePhoneFit();
  });

  onDestroy(() => {
    disposed = true;
    clearTimeout(reconnectTimer);
    reconnectingTerminals.delete(connection);
    clearTimeout(resizeTimer);
    cancelAnimationFrame(fitFrame);
    observer?.disconnect();
    socket?.close();
    container?.removeEventListener('paste', onPaste, true);
    container?.removeEventListener('contextmenu', keepTouchMenu, true);
    container?.removeEventListener('touchstart', onTouchStart);
    container?.removeEventListener('touchmove', onTouchMove);
    cancelHold();
    container?.removeEventListener('touchcancel', cancelHold);
    container?.removeEventListener('touchend', onTouchEnd);
    document.removeEventListener('visibilitychange', resumeAttachment);
    window.removeEventListener('pageshow', onPageShow);
    term?.dispose();
  });
</script>

<!-- Files dropped here are saved in the room and their paths pasted. -->
<div
  class="view"
  class:dropping
  class:phone={layout.phone}
  role="presentation"
  ondragover={onDragOver}
  ondragleave={() => (dropping = false)}
  ondrop={onDrop}
>
  <div class="terminal edge-{edge} {theme}" bind:this={container}></div>
  <dialog bind:this={clipboard} aria-label="Terminal clipboard" onclose={() => (screenText = '')}>
    <label>Press and hold to copy output
      <textarea readonly rows="6" value={screenText} spellcheck="false"></textarea>
    </label>
    <div class="modal-actions">
      <button onclick={() => clipboard.close()}>Close</button>
    </div>
  </dialog>
  {#snippet pasteButton()}
    <button class:keyboard={layout.phone} disabled={!canType || readingClipboard || !!pasting}
      onpointerdown={(e) => e.preventDefault()} onclick={pasteClipboard}>Paste</button>
  {/snippet}
  {#if !layout.phone && connected && !outcome}
    <div class="touch-clipboard">
      <button aria-label="Clipboard" title="Clipboard" onclick={openClipboard}><Icon name="clipboard" size={17} /></button>
      {#if controller === 'me'}{@render pasteButton()}{/if}
    </div>
  {/if}
  {#if layout.phone && connected && !outcome}
    <div class="phone-controls {theme}">
      <button class="keyboard" aria-label="Clipboard" title="Clipboard" onclick={openClipboard}><Icon name="clipboard" size={17} /></button>
      {#if controller === 'me'}
        {@render pasteButton()}
        <div class="phone-keys" role="group" aria-label="Terminal keys">
          <button disabled={!canType} aria-pressed={ctrl} onpointerdown={(e) => e.preventDefault()} onclick={() => (ctrl = !ctrl)}>Ctrl</button>
          {#each phoneKeys as key (key.label)}
            <button disabled={!canType} aria-label={key.name ?? key.label} onpointerdown={(e) => e.preventDefault()} onclick={() => phoneKey(key)}>{key.label}</button>
          {/each}
        </div>
        <button class="keyboard" aria-label="Keyboard" title="Keyboard" disabled={!canType} onclick={() => term.focus()}><Icon name="keyboard" size={17} /></button>
        <button class="lease" aria-label="Release control" disabled={!canType} onclick={() => releaseControl(true)}>Release</button>
      {:else}
        <span class="viewing" role="status">{controller === 'other' ? 'Another window has control' : 'Watching'}</span>
        <button class="lease" onclick={takeControl}>Take control</button>
      {/if}
    </div>
  {/if}
  {#if pendingLink !== null}
    <div class="float link {theme}" role="status">
      <Icon name="info" size={13} />The agent wants to open
      <span class="url" title={pendingLink}>{pendingLink}</span>
      <button class="take" onclick={openPendingLink}>Open in browser</button>
      <button class="take" onclick={() => (pendingLink = null)} aria-label="Dismiss">✕</button>
    </div>
  {/if}
  {#if pendingCopy !== null}
    <div class="float copy {theme}" role="status">
      <Icon name="info" size={13} />The agent copied text
      <button class="take" onclick={copyPending}>Copy to clipboard</button>
      <button class="take" onclick={() => (pendingCopy = null)} aria-label="Dismiss">✕</button>
    </div>
  {:else if copiedNote}
    <div class="float copy {theme}" role="status"><Icon name="check" size={13} />Copied</div>
  {/if}
  {#if outcome || (!layout.phone && connected && controller !== 'me') || notice || pasting}
    <div class="float {theme}" role="status">
      {#if pasting}
        <span class="spinner"></span>Sending {pasting === 1 ? 'file' : `${pasting} files`} to the server…
      {:else if notice}
        <span class="bad"><Icon name="alert-circle" size={13} />{notice}</span>
      {:else if outcome}
        <Icon name={outcome.state === 'succeeded' ? 'check-circle' : 'stop'} size={13} />
        Ended{outcome.exit_code !== null ? ` · exit ${outcome.exit_code}` : outcome.state !== 'succeeded' ? ` · ${outcome.state}` : ''}
      {:else}
        <Icon name="eye" size={13} />
        {controller === 'other' ? 'Another window is typing' : 'Watching'}
        <button class="take" onclick={takeControl}>Take control</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .view {
    height: 100%;
    position: relative;
  }

  .view.phone {
    display: flex;
    flex-direction: column;
  }

  .view.phone .terminal {
    flex: 1;
    min-height: 0;
    height: auto;
    border-width: 0;
    padding: 0;
  }

  .view.phone .terminal :global(.xterm) {
    padding: 10px 4px 6px 5px;
  }

  .touch-clipboard {
    display: none;
  }

  @media (any-pointer: coarse) {
    /* xterm disables hit testing on the DOM rows for mouse selection. */
    .terminal :global(.xterm .xterm-rows) {
      pointer-events: auto;
      -webkit-user-select: text;
      user-select: text;
      -webkit-touch-callout: default;
    }

    .touch-clipboard {
      display: flex;
      gap: 4px;
      position: absolute;
      top: 6px;
      right: 6px;
      z-index: 1;
    }

    .view:has(.float:not(.copy, .link)) .touch-clipboard {
      top: 48px;
    }

    .touch-clipboard button {
      min-width: 44px;
      height: 44px;
    }
  }

  dialog {
    width: min(440px, 94vw);
    max-height: calc(94dvh - var(--keyboard, 0px));
    bottom: var(--keyboard, 0px);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow-modal);
    overflow: auto;
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 40%);
  }

  dialog label {
    display: grid;
    gap: 6px;
    margin-bottom: 12px;
  }

  dialog textarea {
    width: 100%;
    font-size: 16px;
    -webkit-user-select: text;
    user-select: text;
  }

  .phone-controls {
    display: flex;
    align-items: stretch;
    min-width: 0;
    border-radius: 0 0 var(--r-md) var(--r-md);
    border-top: 1px solid var(--terminal-divider);
    background: var(--terminal-surface);
    color: var(--terminal-ink);
  }

  .phone-controls.dark,
  .terminal.dark {
    --terminal-surface: #1f2227;
    --terminal-divider: #353a42;
    --terminal-ink: #b9bfc8;
    --terminal-active: #353a42;
  }

  .phone-controls.light,
  .terminal.light {
    --terminal-surface: #fdfdfb;
    --terminal-divider: var(--line);
    --terminal-ink: var(--ink-2);
    --terminal-active: var(--chrome-hover);
  }

  .view.phone:has(.phone-controls) .terminal {
    border-radius: var(--r-md) var(--r-md) 0 0;
  }

  .viewing {
    flex: 1;
    align-self: center;
    padding-inline-start: 10px;
    font-size: var(--fs-sm);
  }

  .phone-keys {
    display: flex;
    flex: 1;
    min-width: 0;
    gap: 1px;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .phone-keys button {
    flex: 0 0 auto;
    min-width: 44px;
    padding-inline: 6px;
  }

  .phone-keys button,
  .keyboard,
  .lease {
    border: 0;
    background: transparent;
    box-shadow: none;
    color: inherit;
    font-size: var(--fs-sm);
    font-weight: 500;
  }

  .phone-keys button[aria-pressed='true'],
  .lease:active {
    background: var(--terminal-active);
  }

  .keyboard,
  .lease {
    flex-shrink: 0;
    min-width: 44px;
    padding-inline: 8px;
    border-inline-start: 1px solid var(--terminal-divider);
  }

  .view.phone .float:has(.take) {
    height: auto;
    min-height: 44px;
    max-width: calc(100% - 24px);
    border-radius: var(--r-md);
  }

  .view.phone:has(.phone-controls) .float.copy,
  .view.phone:has(.phone-controls) .float.link {
    bottom: 60px;
  }

  .view.dropping::after {
    content: '';
    position: absolute;
    inset: 4px;
    border: 2px dashed var(--accent);
    border-radius: var(--r-lg);
    pointer-events: none;
  }

  .terminal {
    height: 100%;
    padding: 10px 4px 6px 12px;
    overflow: hidden;
    /* Drags scroll the terminal (see onTouchMove), not the page. */
    touch-action: none;
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
  }

  .terminal.light {
    background: var(--terminal-surface);
  }

  .terminal.dark {
    background: var(--terminal-surface);
    border-color: var(--terminal-surface);
  }

  .terminal.edge-top {
    border-radius: var(--r-lg) var(--r-lg) 0 0;
    border-bottom: none;
  }

  .terminal.edge-bottom {
    border-radius: 0 0 var(--r-lg) var(--r-lg);
    border-top: none;
  }

  .float {
    position: absolute;
    top: 8px;
    right: 12px;
    display: flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 4px 0 10px;
    font-size: var(--fs-sm);
    border-radius: 999px;
    z-index: 2;
  }

  .float.copy {
    top: auto;
    bottom: 8px;
    padding-right: 10px;
  }

  .float.copy:has(button) {
    padding-right: 4px;
  }

  .float.link {
    top: auto;
    right: auto;
    bottom: 8px;
    left: 12px;
    max-width: calc(100% - 24px);
  }

  .float.link .url {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  }

  .float.light {
    color: var(--ink-2);
    background: oklch(1 0 0 / 92%);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-pop);
  }

  .float.dark {
    color: #b9bfc8;
    background: rgb(31 34 39 / 92%);
    border: 1px solid #353a42;
  }

  .float > :global(.icon) {
    margin-right: 0;
  }

  .float:not(:has(.take)) {
    padding-right: 10px;
  }

  .bad {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    color: var(--danger);
  }

  .take {
    height: 20px;
    padding: 0 8px;
    margin-left: 4px;
    font-size: var(--fs-sm);
    border-radius: 999px;
    border: none;
    box-shadow: none;
    background: var(--accent);
    color: white;
  }

  .take:hover {
    background: var(--accent-hover);
  }

  /* xterm paints its own viewport; keep it on the terminal surface. */
  .terminal :global(.xterm-viewport) {
    background: transparent !important;
  }
</style>
