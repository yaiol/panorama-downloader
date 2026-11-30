// The library map: the panoramas of a folder as points, one of them selected. Run through `document::eval` by `library_view.rs`.
//
// The map library and its stylesheet are put in the page before this runs. The points come later, from `window.__pnLib.set([[lat, lng], …])`
// (they can be many, so they are written into a call, not sent as a message). Messages out: `{ ready }` once the map can take points,
// `{ select: index }` when a point is clicked (`-1` for the empty map), and `{ error }`.
(async () => {
  const fail = (what, e) => dioxus.send({ error: what + ': ' + String((e && (e.message || e.stack)) || e) });
  try {
    const host = document.getElementById('pn-lib-map');
    if (!host) { fail('page', 'the map box is not there'); await new Promise(() => {}); }
    if (!window.maplibregl) { fail('library', 'the map library did not start'); await new Promise(() => {}); }
    if (window.__pnLibMap) { try { window.__pnLibMap.remove(); } catch (e) {} }

    const map = new maplibregl.Map({
      container: host,
      style: 'https://tiles.openfreemap.org/styles/liberty',
      center: [2.35, 48.85],
      zoom: 3,
      attributionControl: { compact: true },
    });
    window.__pnLibMap = map;
    window.__pnFoldCredits(map);
    let reported = false;
    map.on('error', e => { if (!reported) { reported = true; fail('map', e && e.error ? e.error : e); } });
    map.addControl(new maplibregl.NavigationControl({ showCompass: false }), 'top-right');

    let points = [];
    let selected = -1;
    // The zoom a point is looked at from near.
    const NEAR = 17;
    const data = () => ({
      type: 'FeatureCollection',
      features: points.map((p, i) => ({ type: 'Feature', properties: { i, on: i === selected ? 1 : 0 }, geometry: { type: 'Point', coordinates: [p[1], p[0]] } })),
    });
    // With a panorama picked, the wheel and a pinch zoom about the middle of the map, where the pick put it, so it stays
    // there; with none, about the pointer, as usual. The + and − buttons always zoom about the middle.
    let aboutCenter = false;
    const zoomAbout = () => {
      if (aboutCenter === (selected >= 0)) return;
      aboutCenter = selected >= 0;
      [map.scrollZoom, map.touchZoomRotate].forEach(h => { h.disable(); h.enable(aboutCenter ? { around: 'center' } : {}); });
    };
    const draw = () => { zoomAbout(); const s = map.getSource('pts'); if (s) s.setData(data()); };
    // Every point in view; one point alone is looked at from near.
    const center = () => {
      if (!points.length) return;
      const b = new maplibregl.LngLatBounds();
      points.forEach(p => b.extend([p[1], p[0]]));
      map.fitBounds(b, { padding: 60, maxZoom: NEAR, duration: 400 });
    };
    window.__pnLib = {
      set: list => { points = list; selected = -1; draw(); center(); },
      select: i => {
        selected = i; draw();
        if (i >= 0 && points[i]) map.easeTo({ center: [points[i][1], points[i][0]], duration: 300 });
      },
      center,
    };

    map.on('load', () => {
      map.addSource('pts', { type: 'geojson', data: data() });
      map.addLayer({
        id: 'pts', type: 'circle', source: 'pts',
        paint: {
          'circle-radius': ['case', ['==', ['get', 'on'], 1], 9, 6],
          'circle-color': ['case', ['==', ['get', 'on'], 1], '#f08c00', '#5a4fff'],
          'circle-stroke-color': '#ffffff',
          'circle-stroke-width': 2,
        },
      });
      // The point the last single click was on. A double click goes by it: its first click has already begun to move that
      // point to the middle, away from the pointer.
      let clicked = -1;
      map.on('click', e => {
        if (e.originalEvent.detail > 1) return; // the second click of a double click
        const hit = map.queryRenderedFeatures(e.point, { layers: ['pts'] })[0];
        const i = hit ? hit.properties.i : -1;
        clicked = i;
        selected = i; draw();
        dioxus.send({ select: i });
      });
      // A double click on a point goes straight to it, from near (never further than the map already is). On the empty
      // map it stays the map's own one-step zoom.
      map.on('dblclick', e => {
        if (clicked < 0 || !points[clicked]) return;
        e.preventDefault(); // not the map's own zoom as well
        const p = points[clicked];
        // After this event, never inside it: a prevented event makes the library stop every move, the one just begun
        // included.
        setTimeout(() => map.easeTo({ center: [p[1], p[0]], zoom: Math.max(map.getZoom(), NEAR), duration: 500 }), 0);
      });
      map.on('mouseenter', 'pts', () => { map.getCanvas().style.cursor = 'pointer'; });
      map.on('mouseleave', 'pts', () => { map.getCanvas().style.cursor = ''; });
      dioxus.send({ ready: true });
    });
  } catch (e) { fail('script', e); }
})();
