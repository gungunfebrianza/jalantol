// Minimal offline QR code SVG encoder (ISO/IEC 18004, Versions 1-4, ECC-L,
// Byte mode). Encodes share URLs locally without any external dependency.
"use strict";
window.qrSvg = function qrSvg(text) {
  const bytes = Array.from(new TextEncoder().encode(text));
  // [version, size, dataCodewords, ecCodewords, alignmentCenter] (all single-block ECC-L)
  const specs = [
    [1, 21, 19, 7, 0],
    [2, 25, 34, 10, 18],
    [3, 29, 55, 15, 22],
    [4, 33, 80, 20, 26],
    [5, 37, 108, 26, 30],
  ];
  const spec = specs.find(([, , dc]) => bytes.length <= dc - 2);
  if (!spec) return "";
  const [, n, dataCw, ecCw, align] = spec;

  // GF(256) tables with primitive polynomial 0x11d.
  const exp = new Uint8Array(512), log = new Uint8Array(256);
  for (let i = 0, x = 1; i < 255; i++) {
    exp[i] = x; log[x] = i;
    x <<= 1; if (x & 256) x ^= 0x11d;
  }
  for (let i = 255; i < 512; i++) exp[i] = exp[i - 255];
  const mul = (a, b) => (a && b) ? exp[log[a] + log[b]] : 0;

  // Build data bit stream: Byte mode (0100), 8-bit length, payload, terminator, pad.
  const bits = [];
  const push = (val, len) => { for (let i = len - 1; i >= 0; i--) bits.push((val >> i) & 1); };
  push(0b0100, 4);
  push(bytes.length, 8);
  for (const b of bytes) push(b, 8);
  for (let i = 0; i < 4 && bits.length < dataCw * 8; i++) bits.push(0);
  while (bits.length % 8) bits.push(0);
  const data = [];
  for (let i = 0; i < bits.length; i += 8) {
    let v = 0; for (let j = 0; j < 8; j++) v = (v << 1) | bits[i + j]; data.push(v);
  }
  for (let i = 0; data.length < dataCw; i++) data.push(i % 2 ? 0x11 : 0xec);

  // Reed-Solomon generator polynomial and remainder.
  let gen = [1];
  for (let i = 0; i < ecCw; i++) {
    const next = new Array(gen.length + 1).fill(0);
    for (let j = 0; j < gen.length; j++) {
      next[j] ^= gen[j];
      next[j + 1] ^= mul(gen[j], exp[i]);
    }
    gen = next;
  }
  const rem = new Array(ecCw).fill(0);
  for (const b of data) {
    const f = b ^ rem.shift();
    rem.push(0);
    for (let j = 0; j < ecCw; j++) rem[j] ^= mul(gen[j + 1], f);
  }
  const codewords = data.concat(rem);

  // Allocate matrix: -1 = empty, 0 = white, 1 = black; fn tracks reserved modules.
  const m = Array.from({ length: n }, () => new Int8Array(n).fill(-1));
  const fn = Array.from({ length: n }, () => new Uint8Array(n));
  const set = (r, c, v, isFn = true) => {
    if (r >= 0 && r < n && c >= 0 && c < n) { m[r][c] = v ? 1 : 0; if (isFn) fn[r][c] = 1; }
  };
  const finder = (r, c) => {
    for (let dr = -1; dr <= 7; dr++) for (let dc = -1; dc <= 7; dc++) {
      const inside = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6;
      const dark = inside && (dr === 0 || dr === 6 || dc === 0 || dc === 6 || (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4));
      set(r + dr, c + dc, dark);
    }
  };
  finder(0, 0); finder(0, n - 7); finder(n - 7, 0);
  for (let i = 8; i < n - 8; i++) { set(6, i, i % 2 === 0); set(i, 6, i % 2 === 0); }
  if (align) {
    for (let dr = -2; dr <= 2; dr++) for (let dc = -2; dc <= 2; dc++)
      set(align + dr, align + dc, Math.max(Math.abs(dr), Math.abs(dc)) !== 1);
  }
  // Reserve format info + dark module.
  for (let i = 0; i < 9; i++) { if (i !== 6) { set(8, i, 0); set(i, 8, 0); } }
  for (let i = 0; i < 8; i++) { set(8, n - 1 - i, 0); set(n - 1 - i, 8, 0); }
  set(n - 8, 8, 1);

  // Place data bits in upward/downward 2-column zig-zag with Mask 0 ((r+c)%2==0).
  let bi = 0;
  for (let col = n - 1; col > 0; col -= 2) {
    if (col === 6) col--;
    const up = ((col + 1) & 2) === 0;
    for (let i = 0; i < n; i++) {
      const r = up ? n - 1 - i : i;
      for (const c of [col, col - 1]) {
        if (fn[r][c]) continue;
        const bit = bi < codewords.length * 8 ? (codewords[bi >> 3] >> (7 - (bi & 7))) & 1 : 0;
        bi++;
        set(r, c, bit ^ ((r + c) % 2 === 0 ? 1 : 0), false);
      }
    }
  }

  // Format information for ECC-L (01), Mask 0 (000): 0x77c4 (15 bits, MSB first).
  const fmt = 0x77c4;
  const bitAt = (i) => (fmt >> i) & 1;
  const coordsA = [[8, 0], [8, 1], [8, 2], [8, 3], [8, 4], [8, 5], [8, 7], [8, 8], [7, 8], [5, 8], [4, 8], [3, 8], [2, 8], [1, 8], [0, 8]];
  const coordsB = [[n - 1, 8], [n - 2, 8], [n - 3, 8], [n - 4, 8], [n - 5, 8], [n - 6, 8], [n - 7, 8], [8, n - 8], [8, n - 7], [8, n - 6], [8, n - 5], [8, n - 4], [8, n - 3], [8, n - 2], [8, n - 1]];
  for (let i = 0; i < 15; i++) {
    const v = bitAt(14 - i);
    set(coordsA[i][0], coordsA[i][1], v);
    set(coordsB[i][0], coordsB[i][1], v);
  }

  // Quiet zone = 4 modules around the matrix.
  const q = 4, total = n + q * 2;
  let path = "";
  for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) if (m[r][c]) path += `M${c + q},${r + q}h1v1h-1z`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${total} ${total}" width="168" height="168" role="img" aria-label="QR code for share address"><rect width="${total}" height="${total}" fill="#fff"/><path d="${path}" fill="#111"/></svg>`;
};
