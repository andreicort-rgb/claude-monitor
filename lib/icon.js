// Gera o ícone do monitor (gauge laranja) em PNG e ICO, sem arquivos externos.
const zlib = require('zlib');

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc = (buf) => { let c = 0xffffffff; for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
function chunk(type, data) {
  const len = Buffer.alloc(4); len.writeUInt32BE(data.length);
  const td = Buffer.concat([Buffer.from(type), data]);
  const c = Buffer.alloc(4); c.writeUInt32BE(crc(td));
  return Buffer.concat([len, td, c]);
}

// Fundo escuro arredondado + arco de gauge laranja + ponteiro.
function makePng(size) {
  const row = size * 4 + 1;
  const raw = Buffer.alloc(row * size);
  const c = (size - 1) / 2;
  const R = size / 2;
  const ringR = size * 0.34, ringW = size * 0.1;
  const start = Math.PI * 0.75, span = Math.PI * 1.5, fill = 0.68;
  const cover = (d, edge) => Math.max(0, Math.min(1, edge - d + 0.5));
  for (let y = 0; y < size; y++) {
    raw[y * row] = 0;
    for (let x = 0; x < size; x++) {
      const dx = x - c, dy = y - c;
      const d = Math.hypot(dx, dy);
      let r = 30, g = 31, b = 36, a = cover(d, R - 0.5) * 255;
      // arco
      let ang = Math.atan2(dy, dx); if (ang < start - 1e-9) ang += Math.PI * 2;
      const t = (ang - start) / span;
      const onRing = Math.abs(d - ringR) < ringW / 2 + 0.5 ? cover(Math.abs(d - ringR), ringW / 2) : 0;
      if (onRing > 0 && t >= 0 && t <= 1) {
        const [cr, cg, cb] = t <= fill ? [217, 119, 87] : [70, 72, 80];
        r = r + (cr - r) * onRing; g = g + (cg - g) * onRing; b = b + (cb - b) * onRing;
      }
      // ponteiro
      const na = start + span * fill;
      const proj = dx * Math.cos(na) + dy * Math.sin(na);
      const perp = Math.abs(-dx * Math.sin(na) + dy * Math.cos(na));
      const nw = Math.max(1, size * 0.045);
      if (proj > -size * 0.02 && proj < ringR * 0.8) {
        const k = cover(perp, nw / 2);
        r += (240 - r) * k; g += (236 - g) * k; b += (228 - b) * k;
      }
      const hub = cover(d, size * 0.07);
      r += (240 - r) * hub; g += (236 - g) * hub; b += (228 - b) * hub;
      const o = y * row + 1 + x * 4;
      raw[o] = r; raw[o + 1] = g; raw[o + 2] = b; raw[o + 3] = a;
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0); ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; ihdr[9] = 6;
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0)),
  ]);
}

// ICO com PNGs embutidos (Windows Vista+)
function makeIco(sizes = [16, 24, 32, 48, 64, 128, 256]) {
  const pngs = sizes.map(makePng);
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0); header.writeUInt16LE(1, 2); header.writeUInt16LE(sizes.length, 4);
  let offset = 6 + 16 * sizes.length;
  const entries = sizes.map((s, i) => {
    const e = Buffer.alloc(16);
    e[0] = s >= 256 ? 0 : s; e[1] = s >= 256 ? 0 : s;
    e.writeUInt16LE(1, 4); e.writeUInt16LE(32, 6);
    e.writeUInt32LE(pngs[i].length, 8); e.writeUInt32LE(offset, 12);
    offset += pngs[i].length;
    return e;
  });
  return Buffer.concat([header, ...entries, ...pngs]);
}

module.exports = { makePng, makeIco };

if (require.main === module) {
  const fs = require('fs');
  const path = require('path');
  const dir = path.join(__dirname, '..', 'assets');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'icon.ico'), makeIco());
  fs.writeFileSync(path.join(dir, 'icon.png'), makePng(256));
  console.log('Ícones gerados em', dir);
}
