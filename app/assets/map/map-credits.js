// A map's credit is shown the first time that map appears, then folds behind its (i) button five seconds after the map
// has loaded (the library folds it sooner when the map is dragged). From then on, for as long as the app runs, that map
// appears with its (i) button only. The credit must be seen once without a click, so it does not count as seen before the
// five seconds are over with the map still on screen, or the map has been dragged, or the button clicked. A click on (i)
// opens it again; once the button has been clicked, nothing folds it by itself.
// Run once after the map library (`map.rs`); each map script calls this right after making its map.
window.__pnCreditsSeen = window.__pnCreditsSeen || new Set();
window.__pnFoldCredits = map => {
  const box = map.getContainer();
  const credits = box.querySelector('.maplibregl-ctrl-attrib');
  if (!credits) return;
  // Marked as the compact one and closed: the library then never opens it by itself.
  const fold = () => {
    credits.classList.add('maplibregl-compact');
    credits.classList.remove('maplibregl-compact-show');
    credits.removeAttribute('open');
  };
  if (window.__pnCreditsSeen.has(box.id)) { fold(); return; }
  const seen = () => window.__pnCreditsSeen.add(box.id);
  let clicked = false;
  credits.querySelector('summary').addEventListener('click', () => { clicked = true; seen(); });
  map.once('drag', seen);
  map.once('load', () => setTimeout(() => {
    if (!box.isConnected) return;
    seen();
    if (!clicked) fold();
  }, 5000));
};
