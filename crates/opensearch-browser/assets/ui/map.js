// Draws a saved map. The browser is asked for tiles with osSend('map_tiles:z/x/y …') and answers
// by calling mapTile; a search is asked with 'map_find:words' and answered with mapFound.
(() => {
  const box = document.getElementById('map');
  const canvas = box.querySelector('canvas');
  const pen = canvas.getContext('2d');
  const deepest = Number(box.dataset.deepest);
  const TILE = 512; // screen pixels a tile covers at its own level
  const day = {
    sea: '#a9cfe0', land: '#f4f3ee', green: '#cfe3c4', built: '#e9e6df', sand: '#f0e6c8', ice: '#ffffff',
    building: '#dcd6cb', casing: '#c9c1b2', highway: '#f2b266', major: '#fbe08d', minor: '#ffffff', path: '#b9a98f',
    rail: '#9c9c9c', border: '#a58bb0', ink: '#26302c', halo: '#ffffffd9', pin: '#a3271b',
  };
  const night = {
    sea: '#16303c', land: '#1d2522', green: '#22352a', built: '#262e2b', sand: '#3a3627', ice: '#33403c',
    building: '#313a36', casing: '#111815', highway: '#a8713a', major: '#7d6a34', minor: '#48524d', path: '#6b6252',
    rail: '#66706b', border: '#7b6588', ink: '#e8eeeb', halo: '#111815d9', pin: '#ff9384',
  };
  const dark = matchMedia('(prefers-color-scheme: dark)');
  let color = dark.matches ? night : day;

  const across = (lon) => (lon + 180) / 360;
  const down = (lat) => (1 - Math.asinh(Math.tan(lat * Math.PI / 180)) / Math.PI) / 2;
  const start = { x: across(+box.dataset.lon), y: down(+box.dataset.lat) };
  const kilometres = 40075 * Math.cos(box.dataset.lat * Math.PI / 180);
  const view = { ...start, zoom: 12 };
  let pin = null;

  const GREEN = ['park', 'forest', 'wood', 'grass', 'grassland', 'nature_reserve', 'national_park', 'protected_area', 'cemetery', 'golf_course', 'garden', 'scrub', 'meadow', 'allotments', 'village_green', 'recreation_ground', 'pitch', 'playground', 'zoo', 'farmland', 'orchard', 'wetland'];
  const area = (layer, kind) => {
    if (layer === 'water') return 'sea';
    if (layer === 'earth') return 'land';
    if (layer === 'buildings') return 'building';
    if (layer !== 'landuse' && layer !== 'landcover' && layer !== 'natural') return null;
    if (GREEN.includes(kind)) return 'green';
    if (kind === 'beach' || kind === 'sand' || kind === 'barren') return 'sand';
    if (kind === 'glacier') return 'ice';
    return 'built';
  };
  const line = (layer, kind) => {
    if (layer === 'water') return 'river';
    if (layer === 'boundaries') return 'border';
    if (layer !== 'roads' && layer !== 'transit') return null;
    if (kind === 'highway') return 'highway';
    if (kind === 'major_road' || kind === 'medium_road') return 'major';
    if (kind === 'minor_road') return 'minor';
    if (kind === 'rail') return 'rail';
    return 'path';
  };
  const AREAS = ['land', 'ice', 'built', 'green', 'sand', 'sea', 'building'];
  const LINES = ['river', 'path', 'rail', 'minor', 'major', 'highway', 'border'];
  // Screen pixels at zoom 14; roads grow as the map comes closer.
  const WIDTH = { river: 1.5, path: 1, rail: 1.2, minor: 2.4, major: 4, highway: 5, border: 1.4 };
  // Smaller numbers are written first and so keep their place.
  const RANK = { country: 0, region: 1, locality: 2, macrohood: 3, neighbourhood: 4 };

  const tiles = new Map(); // key → null while asked for, then what to draw
  const keyOf = (z, x, y) => `${z}/${x}/${y}`;

  window.mapTile = ({ z, x, y, shapes }) => {
    const tile = { areas: {}, lines: {}, names: [] };
    for (const s of shapes) {
      const kind = s.t === 3 ? area(s.l, s.k) : s.t === 2 ? line(s.l, s.k) : null;
      if (kind) {
        const group = s.t === 3 ? tile.areas : tile.lines;
        const path = (group[kind] ??= new Path2D());
        for (const g of s.g) {
          path.moveTo(g[0], g[1]);
          for (let i = 2; i < g.length; i += 2) path.lineTo(g[i], g[i + 1]);
          if (s.t === 3) path.closePath();
        }
      }
      if (s.n && s.t !== 3 && s.l !== 'boundaries') {
        const g = s.g.reduce((a, b) => (b.length > a.length ? b : a));
        const middle = Math.floor(g.length / 4) * 2;
        let turn = 0;
        if (s.t === 2) {
          const from = Math.min(middle, g.length - 4);
          turn = Math.atan2(g[from + 3] - g[from + 1], g[from + 2] - g[from]);
          if (turn > Math.PI / 2) turn -= Math.PI;
          if (turn < -Math.PI / 2) turn += Math.PI;
        }
        const rank = s.l === 'places' ? RANK[s.k] ?? 4 : s.t === 2 ? (s.k === 'minor_road' || s.k === 'path' ? 7 : 5) : 6;
        tile.names.push({ x: g[middle], y: g[middle + 1], text: s.n, turn, rank });
      }
    }
    tiles.set(keyOf(z, x, y), tile);
    draw();
  };

  const visible = () => {
    const z = Math.max(0, Math.min(deepest, Math.round(view.zoom)));
    const n = 2 ** z;
    const size = TILE * 2 ** (view.zoom - z);
    const { width, height } = box.getBoundingClientRect();
    const left = view.x * n - width / 2 / size;
    const top = view.y * n - height / 2 / size;
    const out = [];
    for (let y = Math.max(0, Math.floor(top)); y <= Math.min(n - 1, top + height / size); y++) {
      for (let x = Math.max(0, Math.floor(left)); x <= Math.min(n - 1, left + width / size); x++) {
        out.push({ z, x, y, at: [(x - left) * size, (y - top) * size], size });
      }
    }
    return out;
  };

  // The closest tile there is: this one, or a part of one from further away.
  const nearest = (t) => {
    for (let up = 0; up <= t.z; up++) {
      const tile = tiles.get(keyOf(t.z - up, t.x >> up, t.y >> up));
      if (tile && (tile.areas.land || tile.areas.sea || tile.names.length || Object.keys(tile.lines).length)) return { tile, up };
    }
    return null;
  };

  let waiting = false;
  const draw = () => {
    if (waiting) return;
    waiting = true;
    requestAnimationFrame(() => { waiting = false; paint(); });
  };

  const paint = () => {
    const { width, height } = box.getBoundingClientRect();
    const dots = window.devicePixelRatio || 1;
    if (canvas.width !== Math.round(width * dots) || canvas.height !== Math.round(height * dots)) {
      canvas.width = Math.round(width * dots);
      canvas.height = Math.round(height * dots);
    }
    pen.setTransform(dots, 0, 0, dots, 0, 0);
    pen.fillStyle = color.land;
    pen.fillRect(0, 0, width, height);
    const shown = visible();
    const missing = [];
    const names = [];
    const grow = 1.5 ** (view.zoom - 14);
    const drawn = shown.map((t) => {
      const key = keyOf(t.z, t.x, t.y);
      if (!tiles.has(key)) { tiles.set(key, null); missing.push(key); }
      const found = nearest(t);
      if (!found) return null;
      const parts = 2 ** found.up;
      const size = t.size * parts;
      const left = t.at[0] - (t.x % parts) * t.size;
      const top = t.at[1] - (t.y % parts) * t.size;
      return { t, tile: found.tile, size, left, top };
    });
    const each = (work) => {
      for (const d of drawn) {
        if (!d) continue;
        pen.save();
        pen.beginPath();
        pen.rect(d.t.at[0], d.t.at[1], d.t.size + 0.6, d.t.size + 0.6);
        pen.clip();
        pen.translate(d.left, d.top);
        pen.scale(d.size / 4096, d.size / 4096);
        work(d, 4096 / d.size);
        pen.restore();
      }
    };
    each((d) => {
      if (d.tile.areas.land || d.tile.areas.sea) {
        // Where a tile has land drawn, what is left over is sea.
        pen.fillStyle = d.tile.areas.land ? color.sea : color.land;
        pen.fillRect(-64, -64, 4224, 4224);
      }
      for (const kind of AREAS) {
        if (kind === 'building' && view.zoom < 14) continue;
        if (d.tile.areas[kind]) { pen.fillStyle = color[kind]; pen.fill(d.tile.areas[kind], 'evenodd'); }
      }
    });
    pen.lineCap = pen.lineJoin = 'round';
    for (const casing of [true, false]) {
      each((d, dot) => {
        for (const kind of LINES) {
          const path = d.tile.lines[kind];
          const road = ['minor', 'major', 'highway'].includes(kind);
          if (!path || (casing && !road)) continue;
          const wide = Math.max(kind === 'minor' ? 0.5 : 0.8, WIDTH[kind] * (road ? grow : 1));
          if (casing && wide < 2) continue;
          pen.strokeStyle = casing ? color.casing : color[kind === 'river' ? 'sea' : kind];
          pen.lineWidth = (wide + (casing ? 1.4 : 0)) * dot;
          pen.setLineDash(kind === 'border' ? [6 * dot, 4 * dot] : kind === 'path' ? [3 * dot, 2.5 * dot] : []);
          pen.stroke(path);
        }
        pen.setLineDash([]);
      });
    }
    for (const d of drawn) {
      if (!d) continue;
      for (const n of d.tile.names) {
        const x = d.left + n.x * d.size / 4096;
        const y = d.top + n.y * d.size / 4096;
        const inside = x >= d.t.at[0] && x < d.t.at[0] + d.t.size && y >= d.t.at[1] && y < d.t.at[1] + d.t.size;
        if (inside && !(n.rank >= 6 && view.zoom < 15) && !(n.rank === 5 && view.zoom < 13)) names.push({ ...n, x, y });
      }
    }
    write(names);
    if (pin) {
      const at = [(pin.x - view.x) * TILE * 2 ** view.zoom + width / 2, (pin.y - view.y) * TILE * 2 ** view.zoom + height / 2];
      pen.beginPath();
      pen.arc(at[0], at[1], 8, 0, Math.PI * 2);
      pen.lineWidth = 3;
      pen.strokeStyle = color.pin;
      pen.stroke();
    }
    scale(width, height);
    if (missing.length) for (let i = 0; i < missing.length; i += 50) osSend('map_tiles:' + missing.slice(i, i + 50).join(' '));
  };

  const write = (names) => {
    const taken = [];
    const said = new Map();
    names.sort((a, b) => a.rank - b.rank);
    pen.textAlign = 'center';
    pen.textBaseline = 'middle';
    pen.lineJoin = 'round';
    for (const n of names) {
      const tall = n.rank < 2 ? 15 : n.rank === 2 ? 14 : n.rank < 5 ? 12 : 11;
      pen.font = `${n.rank < 5 ? 600 : 500} ${tall}px ${getComputedStyle(document.body).fontFamily}`;
      const wide = pen.measureText(n.text).width;
      const c = Math.abs(Math.cos(n.turn));
      const s = Math.abs(Math.sin(n.turn));
      const half = [(wide * c + tall * s) / 2 + 4, (wide * s + tall * c) / 2 + 3];
      const near = said.get(n.text);
      if (near && Math.hypot(near.x - n.x, near.y - n.y) < 320) continue;
      if (taken.some((t) => Math.abs(t.x - n.x) < t.half[0] + half[0] && Math.abs(t.y - n.y) < t.half[1] + half[1])) continue;
      taken.push({ x: n.x, y: n.y, half });
      said.set(n.text, n);
      pen.save();
      pen.translate(n.x, n.y);
      pen.rotate(n.turn);
      pen.strokeStyle = color.halo;
      pen.lineWidth = 3;
      pen.strokeText(n.text, 0, 0);
      pen.fillStyle = color.ink;
      pen.fillText(n.text, 0, 0);
      pen.restore();
    }
  };

  // How far a length on the screen is.
  const scale = (width, height) => {
    const pixel = kilometres * 1000 / (TILE * 2 ** view.zoom);
    const metres = [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000, 500000].find((m) => m / pixel > 60) ?? 1000000;
    const long = metres / pixel;
    pen.strokeStyle = pen.fillStyle = color.ink;
    pen.lineWidth = 2;
    pen.beginPath();
    pen.moveTo(12, height - 18);
    pen.lineTo(12, height - 12);
    pen.lineTo(12 + long, height - 12);
    pen.lineTo(12 + long, height - 18);
    pen.stroke();
    pen.font = `500 11px ${getComputedStyle(document.body).fontFamily}`;
    pen.textAlign = 'center';
    pen.textBaseline = 'alphabetic';
    pen.fillText(metres < 1000 ? `${metres} m` : `${metres / 1000} km`, 12 + long / 2, height - 18);
  };

  const zoomBy = (by, at) => {
    const { width, height } = box.getBoundingClientRect();
    const to = Math.max(2, Math.min(deepest + 3, view.zoom + by));
    const [dx, dy] = at ? [at[0] - width / 2, at[1] - height / 2] : [0, 0];
    const shift = 1 / (TILE * 2 ** view.zoom) - 1 / (TILE * 2 ** to);
    view.x += dx * shift;
    view.y += dy * shift;
    view.zoom = to;
    draw();
  };
  const moveBy = (dx, dy) => {
    view.x = Math.max(0, Math.min(1, view.x + dx / (TILE * 2 ** view.zoom)));
    view.y = Math.max(0, Math.min(1, view.y + dy / (TILE * 2 ** view.zoom)));
    draw();
  };

  let held = null;
  canvas.addEventListener('pointerdown', (e) => { held = [e.clientX, e.clientY]; canvas.setPointerCapture(e.pointerId); canvas.style.cursor = 'grabbing'; });
  canvas.addEventListener('pointermove', (e) => {
    if (!held) return;
    moveBy(held[0] - e.clientX, held[1] - e.clientY);
    held = [e.clientX, e.clientY];
  });
  for (const over of ['pointerup', 'pointercancel']) canvas.addEventListener(over, () => { held = null; canvas.style.cursor = ''; });
  const inBox = (e) => { const b = canvas.getBoundingClientRect(); return [e.clientX - b.left, e.clientY - b.top]; };
  canvas.addEventListener('wheel', (e) => { e.preventDefault(); zoomBy(-Math.sign(e.deltaY) * 0.5, inBox(e)); }, { passive: false });
  canvas.addEventListener('dblclick', (e) => zoomBy(1, inBox(e)));
  canvas.addEventListener('keydown', (e) => {
    const step = { ArrowLeft: [-90, 0], ArrowRight: [90, 0], ArrowUp: [0, -90], ArrowDown: [0, 90] }[e.key];
    if (step) moveBy(...step);
    else if (e.key === '+' || e.key === '=') zoomBy(1);
    else if (e.key === '-') zoomBy(-1);
    else return;
    e.preventDefault();
  });
  for (const button of box.querySelectorAll('[data-zoom]')) button.addEventListener('click', () => zoomBy(+button.dataset.zoom));

  const list = document.getElementById('map-found');
  document.getElementById('map-find').addEventListener('submit', (e) => {
    e.preventDefault();
    const words = document.getElementById('find').value.trim();
    if (words) osSend('map_find:' + words);
  });
  window.mapFound = (found) => {
    list.replaceChildren(...found.map((f) => {
      const li = document.createElement('li');
      const go = document.createElement('button');
      go.className = 'link';
      go.textContent = f.name;
      go.addEventListener('click', () => {
        pin = { x: across(f.lon), y: down(f.lat) };
        Object.assign(view, pin, { zoom: Math.min(deepest + 1, 16) });
        draw();
        canvas.focus();
      });
      li.append(go, ' ' + f.kind.replaceAll('_', ' '));
      return li;
    }));
    if (!found.length) {
      const li = document.createElement('li');
      li.textContent = 'Nothing on this map has that name.';
      list.append(li);
    }
  };

  // Start with the whole area in view.
  const fit = box.getBoundingClientRect();
  view.zoom = Math.min(deepest, Math.log2(Math.min(fit.width, fit.height) / TILE * kilometres / (2 * box.dataset.reach)) + 1);
  new ResizeObserver(draw).observe(box);
  dark.addEventListener('change', () => { color = dark.matches ? night : day; draw(); });
})();
