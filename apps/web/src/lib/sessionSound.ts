import type { Run, RunAttention } from './api';

export function trackAttention() {
  let previous: Record<string, RunAttention> | undefined;
  // A terminal bell can arrive before quiescence produces the Review badge.
  const bellBeforeReview = new Set<string>();
  let lastFallback = new Set<string>();
  return {
    update(current: Record<string, RunAttention>): { notify: boolean; ended: string[] } {
      const prior = previous;
      previous = current;
      if (!prior) return { notify: false, ended: [] };
      let notify = false;
      const fallback = new Set<string>();
      for (const [id, run] of Object.entries(current)) {
        const before = prior[id];
        const bell = run.bells > (before?.bells ?? 0);
        const waiting = run.activity === 'waiting';
        if (bell) {
          if (!waiting || !lastFallback.has(id)) notify = true;
          if (!waiting) bellBeforeReview.add(id);
        }
        if (waiting && before?.activity !== 'waiting' && !bell && !bellBeforeReview.has(id)) {
          notify = true;
          fallback.add(id);
        }
        if (waiting || (run.activity === 'idle' && before?.activity === 'working' && !bell)) {
          bellBeforeReview.delete(id);
        }
      }
      const ended = Object.keys(prior).filter((id) => !Object.hasOwn(current, id));
      for (const id of ended) bellBeforeReview.delete(id);
      lastFallback = fallback;
      return { notify, ended };
    },
    reset() {
      previous = undefined;
      bellBeforeReview.clear();
      lastFallback.clear();
    },
  };
}

export function isAgentExitForReview(run: Pick<Run, 'console' | 'state'>): boolean {
  return !run.console && (run.state === 'succeeded' || run.state === 'failed');
}

/** A short chime synthesized locally, after the browser allows playback. */
export function sessionChime(enabled: () => boolean) {
  let audio: AudioContext | undefined;

  function unlock(event: Event) {
    if (!event.isTrusted || !enabled() || audio?.state === 'running') return;
    try {
      audio ??= new AudioContext();
      void audio.resume().catch(() => {});
    } catch {
      // The browser may not provide Web Audio.
    }
  }

  window.addEventListener('click', unlock, true);
  window.addEventListener('keydown', unlock, true);
  window.addEventListener('pointerup', unlock, true);
  // The Settings checkbox has updated the preference when change bubbles.
  window.addEventListener('change', unlock);

  return {
    play() {
      if (!enabled() || audio?.state !== 'running') return;
      const start = audio.currentTime;
      for (const [delay, frequency] of [[0, 523.25], [0.12, 659.25]]) {
        const at = start + delay;
        const tone = audio.createOscillator();
        const volume = audio.createGain();
        tone.frequency.value = frequency;
        volume.gain.setValueAtTime(0, at);
        volume.gain.linearRampToValueAtTime(0.09, at + 0.02);
        volume.gain.exponentialRampToValueAtTime(0.001, at + 0.22);
        tone.connect(volume).connect(audio.destination);
        tone.onended = () => { tone.disconnect(); volume.disconnect(); };
        tone.start(at);
        tone.stop(at + 0.22);
      }
    },
    stop() {
      window.removeEventListener('click', unlock, true);
      window.removeEventListener('keydown', unlock, true);
      window.removeEventListener('pointerup', unlock, true);
      window.removeEventListener('change', unlock);
      if (audio) void audio.close().catch(() => {});
      audio = undefined;
    },
  };
}
