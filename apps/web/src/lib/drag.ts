// Dragging a splitter: the pointer is captured by the handle, the page
// neither selects text nor lets iframes or terminals take the pointer, and
// the layout changes at most once per frame. `end` runs once, on release
// or cancel, to save the result.

export function dragSplitter(
  e: PointerEvent,
  axis: 'x' | 'y',
  move: (x: number, y: number) => void,
  end: () => void,
): void {
  if (e.button !== 0) return;
  e.preventDefault();
  const handle = e.currentTarget as HTMLElement;
  handle.setPointerCapture(e.pointerId);
  document.body.classList.add('dragging', axis === 'x' ? 'dragging-x' : 'dragging-y');
  window.getSelection()?.removeAllRanges();
  let frame = 0;
  let x = e.clientX;
  let y = e.clientY;
  const onMove = (m: PointerEvent) => {
    x = m.clientX;
    y = m.clientY;
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      move(x, y);
    });
  };
  const stop = () => {
    if (frame) {
      cancelAnimationFrame(frame);
      frame = 0;
      move(x, y);
    }
    document.body.classList.remove('dragging', 'dragging-x', 'dragging-y');
    handle.removeEventListener('pointermove', onMove);
    handle.removeEventListener('pointerup', stop);
    handle.removeEventListener('pointercancel', stop);
    handle.removeEventListener('lostpointercapture', stop);
    end();
  };
  handle.addEventListener('pointermove', onMove);
  handle.addEventListener('pointerup', stop);
  handle.addEventListener('pointercancel', stop);
  handle.addEventListener('lostpointercapture', stop);
}
