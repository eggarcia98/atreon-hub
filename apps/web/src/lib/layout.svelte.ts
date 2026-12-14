// The one place that decides the phone layout.
//
// Below PHONE_QUERY the app shows one view at a time: a top bar with the
// navigation drawer, the room window as a full screen, and modals as
// bottom sheets. Components read `layout.phone` in script; styles use the
// `phone` class this module keeps on <html>, written as
// `:global(html.phone) .thing { … }` in a component, or `html.phone .thing`
// in app.css. Never repeat the width in a media query: change it here.

/** Phone widths, portrait, plus phones held sideways (short and touch). */
export const PHONE_QUERY = '(max-width: 700px), (max-height: 500px) and (pointer: coarse)';

const query = window.matchMedia(PHONE_QUERY);

export const layout = $state({
  /** Whether the phone layout is in use. */
  phone: query.matches,
});

function apply() {
  layout.phone = query.matches;
  document.documentElement.classList.toggle('phone', layout.phone);
}

apply();
query.addEventListener('change', apply);

// iOS zooms the page into a text field whose text is under 16px when it
// gets focus, and leaves it zoomed. maximum-scale=1 turns that off; iOS
// still lets the user pinch to zoom. Only iOS gets it, because Android
// would block pinch zoom with it. Fields keep the design's text sizes.
const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.userAgent.includes('Macintosh') && navigator.maxTouchPoints > 1);
if (ios) {
  const meta = document.querySelector('meta[name="viewport"]');
  meta?.setAttribute('content', `${meta.getAttribute('content')}, maximum-scale=1`);
}

// The on-screen keyboard covers the bottom of the page on iOS without
// resizing it. `--keyboard` holds the covered height, so bottom sheets and
// bars can sit above the keyboard: `bottom: var(--keyboard, 0px)`.
const viewport = window.visualViewport;
if (viewport) {
  const track = () => {
    const covered = Math.max(0, window.innerHeight - viewport.height - viewport.offsetTop);
    document.documentElement.style.setProperty('--keyboard', `${Math.round(covered)}px`);
    document.documentElement.style.setProperty('--viewport-top', `${Math.round(viewport.offsetTop)}px`);
  };
  viewport.addEventListener('resize', track);
  viewport.addEventListener('scroll', track);
  track();
}
