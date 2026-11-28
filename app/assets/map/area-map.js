// The area map: a base map, and a polygon the user draws on it. Run through `document::eval` by `map.rs`.
//
// The map library and its stylesheet are put in the page before this runs (`map.rs`): they are too big to send as messages.
// `init` (`{ labels, corners, path, street, width }`) is defined in front of this script by `map.rs`. Messages out, after every
// change: `{ path, corners, streets }` (points as `[lat, lng]`; `streets` is null unless the path follows the streets, then
// 'finding', 'failed' or the route's points), and `{ error }`.
(async () => {
  // Whatever goes wrong is sent to the app as `{ error }`, which shows it under the map.
  const fail = (what, e) => dioxus.send({ error: what + ': ' + String((e && (e.message || e.stack)) || e) });
  window.addEventListener('error', ev => fail('script', ev.error || ev.message));
  try {
  const host = document.getElementById('pn-map');
  if (!host) { fail('page', 'the map box is not there'); await new Promise(() => {}); }
  if (!window.maplibregl) { fail('library', 'the map library did not start'); await new Promise(() => {}); }
  if (window.__pnMap) { try { window.__pnMap.remove(); } catch (e) {} }

  // Corners are kept as [lng, lat], the order the map wants.
  let pts = (init.corners || []).map(c => [c[1], c[0]]);
  // A path is an open line searched along a strip of `width` metres; otherwise the points are a closed polygon.
  let isPath = !!init.path;
  let width = init.width || 40;
  // A street path: the points are routed along the streets. `legs` is the way from each point to the next (null while none
  // is known); `fresh` says it belongs to the points as they are now.
  let isStreet = isPath && !!init.street;
  let legs = null;
  let fresh = false;
  const map = new maplibregl.Map({
    container: host,
    style: 'https://tiles.openfreemap.org/styles/liberty',
    center: pts.length ? pts[0] : [2.35, 48.85],
    zoom: pts.length ? 13 : 4,
    doubleClickZoom: false,
    // The routing service asks for its credit and a link to correct the map.
    attributionControl: { compact: true, customAttribution: '<a href="https://routing.openstreetmap.de/about.html">OSRM / FOSSGIS</a> | <a href="https://www.openstreetmap.org/fixthemap">' + init.labels.fixMap + '</a>' },
  });
  window.__pnMap = map;
  window.__pnFoldCredits(map);
  let reported = false;
  map.on('error', e => { if (!reported) { reported = true; fail('map', e && e.error ? e.error : e); } });
  map.addControl(new maplibregl.NavigationControl({ showCompass: false }), 'top-right');

  const send = streets => dioxus.send({ path: isPath, corners: pts.map(p => [p[1], p[0]]), streets });
  // The legs of a route as one line: each leg starts where the one before it ends.
  const joined = list => list.flatMap((leg, i) => (i ? leg.slice(1) : leg));
  // The point half way along a line.
  const halfway = line => {
    const lengths = line.slice(1).map((b, i) => Math.hypot((b[0] - line[i][0]) * Math.cos(b[1] * Math.PI / 180), b[1] - line[i][1]));
    let left = lengths.reduce((sum, l) => sum + l, 0) / 2;
    for (let i = 0; i < lengths.length; i++) {
      if (left <= lengths[i]) {
        const t = lengths[i] ? left / lengths[i] : 0;
        return [line[i][0] + t * (line[i + 1][0] - line[i][0]), line[i][1] + t * (line[i + 1][1] - line[i][1])];
      }
      left -= lengths[i];
    }
    return line[0];
  };
  const shape = () => {
    const features = [];
    const line = !isStreet ? pts : legs ? joined(legs) : [];
    if (isPath && line.length >= 2) features.push({ type: 'Feature', properties: { k: 'band' }, geometry: { type: 'LineString', coordinates: line } });
    if (!isPath && pts.length >= 3) features.push({ type: 'Feature', properties: { k: 'fill' }, geometry: { type: 'Polygon', coordinates: [[...pts, pts[0]]] } });
    if (line.length >= 2) features.push({ type: 'Feature', properties: { k: 'edge' }, geometry: { type: 'LineString', coordinates: line.length >= 3 && !isPath ? [...line, line[0]] : line } });
    // A path, straight or along the streets, has a first and a last point, each in its own colour; a polygon has neither.
    const endOf = i => !isPath ? '' : i === 0 ? 'start' : i === pts.length - 1 ? 'finish' : '';
    pts.forEach((p, i) => features.push({ type: 'Feature', properties: { k: 'corner', i, end: endOf(i) }, geometry: { type: 'Point', coordinates: p } }));
    // A small button in the middle of each edge: a click splits the edge in two by adding a corner there.
    const mid = (i, at) => features.push({ type: 'Feature', properties: { k: 'mid', i }, geometry: { type: 'Point', coordinates: at } });
    if (isStreet) {
      if (legs && fresh) legs.forEach((leg, i) => mid(i, halfway(leg)));
    } else {
      const edges = pts.length >= 3 && !isPath ? pts.length : pts.length - 1;
      for (let i = 0; i < edges; i++) {
        const a = pts[i], b = pts[(i + 1) % pts.length];
        mid(i, [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]);
      }
    }
    return { type: 'FeatureCollection', features };
  };
  const draw = () => { const s = map.getSource('area'); if (s) s.setData(shape()); bandWidth(); };
  // The strip's width in metres, drawn as a line whose pixel width follows the zoom.
  const bandWidth = () => {
    if (!map.getLayer || !map.getLayer('area-band')) return;
    const lat = pts.length ? pts[0][1] : 0;
    const px0 = width / (78271.517 * Math.max(Math.cos(lat * Math.PI / 180), 0.01));
    map.setPaintProperty('area-band', 'line-width', ['interpolate', ['exponential', 2], ['zoom'], 0, px0, 24, px0 * 16777216]);
  };
  window.__pnWidth = m => { width = m; bandWidth(); };

  // A route has far more points than a strip some metres wide needs: those within 2 m of the line through their neighbours go.
  const thin = line => {
    if (line.length < 3) return line;
    const ky = 111320, kx = ky * Math.cos(line[0][1] * Math.PI / 180);
    const keep = new Set([0, line.length - 1]);
    const todo = [[0, line.length - 1]];
    while (todo.length) {
      const [a, b] = todo.pop();
      const ax = line[a][0] * kx, ay = line[a][1] * ky, dx = line[b][0] * kx - ax, dy = line[b][1] * ky - ay;
      let far = 2, at = -1;
      for (let i = a + 1; i < b; i++) {
        const px = line[i][0] * kx - ax, py = line[i][1] * ky - ay;
        const t = dx || dy ? Math.max(0, Math.min(1, (px * dx + py * dy) / (dx * dx + dy * dy))) : 0;
        const d = Math.hypot(px - t * dx, py - t * dy);
        if (d > far) { far = d; at = i; }
      }
      if (at >= 0) { keep.add(at); todo.push([a, at], [at, b]); }
    }
    return line.filter((_, i) => keep.has(i));
  };
  // The streets between the points come from the routing server of FOSSGIS (OpenStreetMap data, no key), walking, so that a
  // one-way street is no detour. Its rule: one request a second at the most.
  const ROUTER = 'https://routing.openstreetmap.de/routed-foot/route/v1/driving/';
  const key = () => pts.map(p => p[0].toFixed(6) + ',' + p[1].toFixed(6)).join(';');
  let change = 0;
  let dragging = null;
  // Every change of the points ends here: they are drawn and told to the app, and a street path then asks for its streets.
  const changed = async () => {
    const mine = ++change;
    fresh = false;
    if (!isStreet || pts.length < 2) { legs = null; draw(); send(null); return; }
    // The last route is kept in the page: a map opened again does not ask for it again.
    const found = () => { fresh = true; draw(); send(joined(legs).map(p => [p[1], p[0]])); };
    if (window.__pnRoute && window.__pnRoute.key === key()) { legs = window.__pnRoute.legs; found(); return; }
    draw(); send('finding');
    // An answer is dropped when the points have changed since, or are being dragged, or this map is gone.
    const stale = () => mine !== change || dragging !== null || window.__pnMap !== map;
    await new Promise(done => setTimeout(done, Math.max(300, (window.__pnRouteAt || 0) + 1100 - Date.now())));
    if (stale()) return;
    window.__pnRouteAt = Date.now();
    try {
      const r = await fetch(ROUTER + key() + '?overview=false&steps=true&geometries=geojson&continue_straight=false', { signal: AbortSignal.timeout(15000) });
      const answer = await r.json();
      if (answer.code !== 'Ok') throw new Error(answer.code);
      if (stale()) return;
      legs = answer.routes[0].legs.map(leg => thin(leg.steps.flatMap(step => step.geometry.coordinates)));
      // The points move onto the streets the route uses.
      pts = answer.waypoints.map(w => w.location);
      window.__pnRoute = { key: key(), legs };
      found();
    } catch (e) {
      if (stale()) return;
      legs = null; draw(); send('failed');
    }
  };

  // The bar over the map, one welded row of the catalog's icon buttons: move (the default) and the drawing tools, then undo
  // and clear. Their words come from the app.
  let tool = 'move';
  const tools = document.createElement('div');
  tools.className = 'pn-map-tools uis-pnl';
  const svg = body => '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + body + '</svg>';
  const dot = (x, y) => '<circle cx="' + x + '" cy="' + y + '" r="2.2" fill="var(--uis-pnl-bgd)"/>';
  const ICONS = {
    move: svg('<path d="M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2"/><path d="M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2"/><path d="M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8"/><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"/>'),
    path: svg('<path d="M4 18 C8 18 8 6 12 6 S16 18 20 18"/>' + dot(4, 18) + dot(12, 6) + dot(20, 18)),
    street: svg('<circle cx="6" cy="19" r="3"/><path d="M9 19h8.5a3.5 3.5 0 0 0 0-7h-11a3.5 3.5 0 0 1 0-7H15"/><circle cx="18" cy="5" r="3"/>'),
    polygon: svg('<polygon points="12 3.5 20.5 9.5 17.5 19.5 6.5 19.5 3.5 9.5"/>' + dot(12, 3.5) + dot(20.5, 9.5) + dot(17.5, 19.5) + dot(6.5, 19.5) + dot(3.5, 9.5)),
    rect: svg('<rect x="4.5" y="6" width="15" height="12"/>' + dot(4.5, 6) + dot(19.5, 6) + dot(19.5, 18) + dot(4.5, 18)),
    undo: svg('<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>'),
    // The same broom as the catalog's "clear" icon.
    clear: svg('<path d="m16 22-1-4"/><path d="M19 14a1 1 0 0 0 1-1v-1a2 2 0 0 0-2-2h-3a1 1 0 0 1-1-1V4a2 2 0 0 0-4 0v5a1 1 0 0 1-1 1H6a2 2 0 0 0-2 2v1a1 1 0 0 0 1 1"/><path d="M19 14H5l-1.973 6.767A1 1 0 0 0 4 22h16a1 1 0 0 0 .973-1.233z"/><path d="m8 22 1-4"/>'),
  };
  const group = document.createElement('div');
  group.className = 'uis-barh-grp';
  const button = (name, act) => {
    const b = document.createElement('button');
    b.type = 'button'; b.className = 'uis-btn ico';
    b.title = init.labels[name]; b.setAttribute('aria-label', init.labels[name]); b.innerHTML = ICONS[name];
    b.onclick = act;
    group.appendChild(b);
    return b;
  };
  const buttons = {};
  const choose = name => {
    if (name !== 'move') {
      const wantPath = name === 'path' || name === 'street';
      const wantStreet = name === 'street';
      // A path and a polygon are never mixed: drawing the other one starts over. Straight and street paths share their points.
      if (wantPath !== isPath || wantStreet !== isStreet) {
        if (wantPath !== isPath) pts = [];
        isPath = wantPath;
        isStreet = wantStreet;
        legs = null;
        changed();
      }
    }
    tool = name;
    pressed();
    map.getCanvas().style.cursor = name === 'move' ? '' : 'crosshair';
  };
  const pressed = () => Object.keys(buttons).forEach(k => { buttons[k].classList.toggle('active', k === tool); buttons[k].setAttribute('aria-pressed', k === tool); });
  ['move', 'polygon', 'rect', 'path', 'street'].forEach(name => { buttons[name] = button(name, () => choose(name)); });
  pressed();
  button('undo', () => { pts.pop(); changed(); });
  button('clear', () => { pts = []; changed(); });
  tools.append(group);
  ['mousedown', 'dblclick', 'wheel', 'contextmenu'].forEach(n => tools.addEventListener(n, e => e.stopPropagation()));
  host.appendChild(tools);

  map.on('load', () => {
    map.addSource('area', { type: 'geojson', data: shape() });
    map.addLayer({ id: 'area-fill', type: 'fill', source: 'area', filter: ['==', ['get', 'k'], 'fill'], paint: { 'fill-color': '#5a4fff', 'fill-opacity': 0.18 } });
    map.addLayer({ id: 'area-band', type: 'line', source: 'area', filter: ['==', ['get', 'k'], 'band'], layout: { 'line-cap': 'round', 'line-join': 'round' }, paint: { 'line-color': '#5a4fff', 'line-opacity': 0.18, 'line-width': 4 } });
    map.addLayer({ id: 'area-edge', type: 'line', source: 'area', filter: ['==', ['get', 'k'], 'edge'], paint: { 'line-color': '#5a4fff', 'line-width': 2.5 } });
    // The start of a path is green and its end red, both ringed in white; every other point is white ringed in the line's colour.
    map.addLayer({ id: 'area-corner', type: 'circle', source: 'area', filter: ['==', ['get', 'k'], 'corner'], paint: { 'circle-radius': 6, 'circle-color': ['match', ['get', 'end'], 'start', '#16a34a', 'finish', '#dc2626', '#ffffff'], 'circle-stroke-color': ['match', ['get', 'end'], ['start', 'finish'], '#ffffff', '#5a4fff'], 'circle-stroke-width': 2.5 } });
    map.addLayer({ id: 'area-mid', type: 'circle', source: 'area', filter: ['==', ['get', 'k'], 'mid'], paint: { 'circle-radius': 4, 'circle-color': '#5a4fff', 'circle-opacity': 0.55, 'circle-stroke-color': '#ffffff', 'circle-stroke-width': 1.5 } });
    // What a click on a middle button has to hit: wider than the dot that is drawn, which is too small to aim at.
    map.addLayer({ id: 'area-mid-hit', type: 'circle', source: 'area', filter: ['==', ['get', 'k'], 'mid'], paint: { 'circle-radius': 11, 'circle-opacity': 0 } });
    bandWidth();
    if (pts.length >= 2) {
      const b = new maplibregl.LngLatBounds(pts[0], pts[0]);
      pts.forEach(p => b.extend(p));
      map.fitBounds(b, { padding: 40, animate: false });
    }
    if (isStreet) changed();
  });

  // With the polygon tool a click on empty map adds a corner; a press on a corner is the start of a drag (any tool); with the
  // rectangle tool a press-and-drag on empty map draws a rectangle, replacing the area.
  let moved = false;
  let anchor = null;
  const onCorner = point => map.queryRenderedFeatures(point, { layers: ['area-corner'] }).length > 0;
  const midAt = point => map.queryRenderedFeatures(point, { layers: ['area-mid-hit'] })[0];
  // `moved` is about one press only: it keeps the click that ends a drag from doing anything. A drag far enough sends no
  // click at all, so the next press has to clear it, or its click would be lost.
  map.on('mousedown', () => { moved = false; });
  map.on('click', e => {
    if (moved) { moved = false; return; }
    const mid = midAt(e.point);
    if (mid && !onCorner(e.point)) {
      pts.splice(mid.properties.i + 1, 0, [mid.geometry.coordinates[0], mid.geometry.coordinates[1]]);
      changed();
      return;
    }
    if (!['polygon', 'path', 'street'].includes(tool) || onCorner(e.point)) return;
    pts.push([e.lngLat.lng, e.lngLat.lat]);
    changed();
  });
  map.on('mousedown', e => {
    if (tool !== 'rect' || dragging !== null || onCorner(e.point) || midAt(e.point)) return;
    e.preventDefault();
    anchor = [e.lngLat.lng, e.lngLat.lat];
    map.dragPan.disable();
  });
  map.on('mousedown', 'area-corner', e => {
    // The left button only: a press that is stopped here would also swallow the right click that removes the point.
    if (e.originalEvent.button !== 0) return;
    e.preventDefault();
    dragging = e.features[0].properties.i;
    map.dragPan.disable();
    map.getCanvas().style.cursor = 'grabbing';
  });
  map.on('mousemove', e => {
    if (anchor) {
      moved = true;
      const [x0, y0] = anchor, x1 = e.lngLat.lng, y1 = e.lngLat.lat;
      pts = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
      draw();
      return;
    }
    if (dragging === null) return;
    moved = true;
    fresh = false;
    pts[dragging] = [e.lngLat.lng, e.lngLat.lat];
    draw();
  });
  const release = () => {
    if (anchor) {
      anchor = null;
      map.dragPan.enable();
      // A press with no drag is not a rectangle: it leaves the area as it was.
      if (moved) changed();
      return;
    }
    if (dragging === null) return;
    dragging = null;
    map.dragPan.enable();
    map.getCanvas().style.cursor = tool === 'move' ? '' : 'crosshair';
    changed();
  };
  map.on('mouseup', release);
  map.on('mouseenter', 'area-mid-hit', () => { if (dragging === null) map.getCanvas().style.cursor = 'pointer'; });
  map.on('mouseleave', 'area-mid-hit', () => { if (dragging === null) map.getCanvas().style.cursor = tool === 'move' ? '' : 'crosshair'; });
  map.on('mouseenter', 'area-corner', () => { if (dragging === null) map.getCanvas().style.cursor = 'grab'; });
  map.on('mouseleave', 'area-corner', () => { if (dragging === null) map.getCanvas().style.cursor = tool === 'move' ? '' : 'crosshair'; });
  // A right click on a corner removes it.
  map.on('contextmenu', 'area-corner', e => {
    e.preventDefault();
    pts.splice(e.features[0].properties.i, 1);
    changed();
  });

  } catch (e) {
    fail('start', e);
  }
  // Keep this script alive: the channel to the app closes when it ends.
  await new Promise(() => {});
})();
