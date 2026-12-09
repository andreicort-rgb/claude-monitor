// Sons de "prompt terminado", gerados na hora (Web Audio), sem arquivos.
(() => {
  let ctx = null;
  function ac() {
    ctx = ctx || new (window.AudioContext || window.webkitAudioContext)();
    if (ctx.state === 'suspended') ctx.resume();
    return ctx;
  }
  // nota com ataque curto e decaimento exponencial
  function tone(c, out, { f, f2, type = 'sine', at = 0, dur = 0.4, peak = 0.5, attack = 0.008 }) {
    const o = c.createOscillator();
    const g = c.createGain();
    const t = c.currentTime + at;
    o.type = type;
    o.frequency.setValueAtTime(f, t);
    if (f2) o.frequency.exponentialRampToValueAtTime(f2, t + dur * 0.8);
    g.gain.setValueAtTime(0.0001, t);
    g.gain.exponentialRampToValueAtTime(peak, t + attack);
    g.gain.exponentialRampToValueAtTime(0.0001, t + dur);
    o.connect(g).connect(out);
    o.start(t);
    o.stop(t + dur + 0.05);
  }
  const SOUNDS = {
    chime: (c, o) => { tone(c, o, { f: 880, dur: 0.6 }); tone(c, o, { f: 1318.5, at: 0.12, dur: 0.8, peak: 0.4 }); },
    drop: (c, o) => { tone(c, o, { f: 1400, f2: 520, dur: 0.28, peak: 0.6 }); },
    chord: (c, o) => { [523.25, 659.25, 783.99].forEach((f, i) => tone(c, o, { f, type: 'triangle', at: i * 0.07, dur: 0.7, peak: 0.32 })); },
    pop: (c, o) => { tone(c, o, { f: 620, f2: 380, type: 'square', dur: 0.09, peak: 0.25 }); tone(c, o, { f: 940, at: 0.08, dur: 0.12, peak: 0.2 }); },
    soft: (c, o) => { tone(c, o, { f: 523.25, dur: 1.1, peak: 0.35, attack: 0.09 }); tone(c, o, { f: 783.99, at: 0.18, dur: 1.2, peak: 0.25, attack: 0.12 }); },
  };
  window.MONITOR_SOUNDS = [['none', 'Sem som'], ['chime', 'Sino'], ['drop', 'Gota'], ['chord', 'Acorde'], ['pop', 'Pop'], ['soft', 'Suave']];
  window.playMonitorSound = (name, volume = 60) => {
    const fn = SOUNDS[name];
    if (!fn) return;
    try {
      const c = ac();
      const out = c.createGain();
      out.gain.value = Math.max(0, Math.min(100, volume)) / 100 * 0.6;
      out.connect(c.destination);
      fn(c, out);
    } catch (e) { console.error('som', e); }
  };
})();
