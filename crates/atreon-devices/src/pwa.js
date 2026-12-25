// Chrome cannot emulate display-mode, so scripts are told; CSS @media (display-mode) is not covered.
((ios) => {
  const real = window.matchMedia.bind(window);
  window.matchMedia = (q) => real(String(q).replace(/\(\s*display-mode\s*:\s*([\w-]+)\s*\)/g, (_, v) => v === 'standalone' ? '(min-width: 0px)' : '(max-width: 0px)'));
  if (ios) Object.defineProperty(navigator, 'standalone', { get: () => true });
})
