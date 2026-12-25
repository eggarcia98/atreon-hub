// Read by the page itself: what it asks for, and the colours behind the system bars.
(() => {
  const get = (n) => [...document.querySelectorAll('meta[name="' + n + '"]')].filter((m) => !m.media || matchMedia(m.media).matches).at(-1)?.content ?? '';
  const c = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  const rgb = (v) => { if (!v) return null; c.clearRect(0, 0, 1, 1); c.fillStyle = '#fff'; c.fillStyle = v; c.fillRect(0, 0, 1, 1); const d = c.getImageData(0, 0, 1, 1).data; return d[3] < 128 ? null : [d[0], d[1], d[2]]; };
  const bg = (document.body && rgb(getComputedStyle(document.body).backgroundColor)) ?? rgb(getComputedStyle(document.documentElement).backgroundColor) ?? [255, 255, 255];
  return { cover: /viewport-fit\s*=\s*cover/.test(get('viewport')), translucent: get('apple-mobile-web-app-status-bar-style') === 'black-translucent', bg, color: rgb(get('theme-color')) ?? bg };
})()
