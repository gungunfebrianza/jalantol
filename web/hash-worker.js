'use strict';
// Incremental SHA-256 off the main thread. WebCrypto cannot hash in pieces and is
// missing on plain HTTP, which is how a share is usually opened over Tailscale.
const K = new Int32Array([
  0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
  0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
  0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
  0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
  0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
  0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
  0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
  0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2
]);

function sha256() {
  const H = new Int32Array([0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19]);
  const W = new Int32Array(64), tail = new Uint8Array(64);
  let used = 0, total = 0;
  function compress(p, at) {
    for (let i = 0; i < 16; i++, at += 4) W[i] = (p[at] << 24) | (p[at+1] << 16) | (p[at+2] << 8) | p[at+3];
    for (let i = 16; i < 64; i++) {
      const a = W[i-15], b = W[i-2];
      W[i] = (W[i-16] + W[i-7] + (((a >>> 7) | (a << 25)) ^ ((a >>> 18) | (a << 14)) ^ (a >>> 3)) +
        (((b >>> 17) | (b << 15)) ^ ((b >>> 19) | (b << 13)) ^ (b >>> 10))) | 0;
    }
    let a = H[0], b = H[1], c = H[2], d = H[3], e = H[4], f = H[5], g = H[6], h = H[7];
    for (let i = 0; i < 64; i++) {
      const t1 = (h + (((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7))) +
        ((e & f) ^ (~e & g)) + K[i] + W[i]) | 0;
      const t2 = ((((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10))) +
        ((a & b) ^ (a & c) ^ (b & c))) | 0;
      h = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b; b = a; a = (t1 + t2) | 0;
    }
    H[0] += a; H[1] += b; H[2] += c; H[3] += d; H[4] += e; H[5] += f; H[6] += g; H[7] += h;
  }
  return {
    update(data) {
      total += data.length;
      let at = 0;
      if (used) {
        at = Math.min(64 - used, data.length);
        tail.set(data.subarray(0, at), used);
        used += at;
        if (used < 64) return;
        compress(tail, 0);
        used = 0;
      }
      for (; at + 64 <= data.length; at += 64) compress(data, at);
      tail.set(data.subarray(at));
      used = data.length - at;
    },
    hex() {
      const end = new Uint8Array(used < 56 ? 64 : 128);
      end.set(tail.subarray(0, used));
      end[used] = 0x80;
      const view = new DataView(end.buffer);
      view.setUint32(end.length - 8, Math.floor(total / 0x20000000));
      view.setUint32(end.length - 4, (total % 0x20000000) * 8);
      for (let at = 0; at < end.length; at += 64) compress(end, at);
      return Array.from(H, v => (v >>> 0).toString(16).padStart(8, '0')).join('');
    }
  };
}

const CHUNK = 4 * 1024 * 1024;
onmessage = async ({data: file}) => {
  try {
    const hash = sha256();
    for (let at = 0; at < file.size; at += CHUNK) {
      hash.update(new Uint8Array(await file.slice(at, at + CHUNK).arrayBuffer()));
      postMessage({done: Math.min(file.size, at + CHUNK)});
    }
    postMessage({hash: hash.hex()});
  } catch {
    postMessage({hash: null});
  }
};
