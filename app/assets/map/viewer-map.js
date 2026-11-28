// The viewer's small map: where the panorama stands (a dot) and which way the viewer looks (a cone).
// Run through `document::eval` by `viewer.rs` after the map library, with `const at = [lat, lng]` written in front of it.
// The viewer's script calls `window.__pnViewMap(bearing, angle)` after every drawing; `bearing` is null when the
// picture's direction is unknown, and the cone is then left out.
(() => {
  const box = document.getElementById('pn-viewer-map');
  if (!box) return;
  const where = [at[1], at[0]];
  const map = new maplibregl.Map({ container: box, style: 'https://tiles.openfreemap.org/styles/positron', center: where, zoom: 16, attributionControl: { compact: true } });
  window.__pnFoldCredits(map);
  const eye = document.createElement('div');
  eye.className = 'pn-viewer-eye';
  eye.innerHTML = '<svg width="96" height="96" viewBox="-48 -48 96 96"><path/><circle r="6.5"/></svg>';
  const marker = new maplibregl.Marker({ element: eye, rotationAlignment: 'map', pitchAlignment: 'map' }).setLngLat(where).addTo(map);
  const cone = eye.querySelector('path');
  const R = 42;

  const show = (bearing, angle) => {
    if (!box.isConnected) {
      map.remove();
      if (window.__pnViewMap === show) window.__pnViewMap = null;
      return;
    }
    if (bearing === null) { cone.setAttribute('d', ''); return; }
    if (angle >= 359) {
      cone.setAttribute('d', `M ${-R} 0 A ${R} ${R} 0 1 1 ${R} 0 A ${R} ${R} 0 1 1 ${-R} 0 Z`);
    } else {
      // Drawn looking north; the marker is then turned to the bearing.
      const half = angle * Math.PI / 360, x = R * Math.sin(half), y = -R * Math.cos(half);
      cone.setAttribute('d', `M 0 0 L ${-x} ${y} A ${R} ${R} 0 ${angle > 180 ? 1 : 0} 1 ${x} ${y} Z`);
    }
    marker.setRotation(bearing);
  };
  window.__pnViewMap = show;
  if (window.__pnView) window.__pnView.tell();
})();
