// The panorama viewer: a 360° picture (equirectangular) looked at in one of four ways. Drag to turn, wheel to zoom.
// Run through `document::eval` by `viewer.rs`, which writes in front of it `const pictureAddress = "data:…"` (the picture)
// and `const centreHeading = 123.4 | null` (the compass direction the picture's middle looks at).
// Messages out: `{ zoom }` (0..1) after every change of zoom or of view, `{ error }` when the picture or the graphics are
// not usable. Messages in: the calls on `window.__pnView`. The small map is told where the view points through
// `window.__pnViewMap(bearing, angle)` (`map/viewer-map.js`).
(async () => {
  const canvas = document.getElementById('pn-viewer-canvas');
  if (!canvas) return;
  const gl = canvas.getContext('webgl');
  if (!gl) { dioxus.send({ error: 'webgl' }); return; }

  const compile = (type, code) => { const s = gl.createShader(type); gl.shaderSource(s, code); gl.compileShader(s); return s; };
  const program = gl.createProgram();
  gl.attachShader(program, compile(gl.VERTEX_SHADER, 'attribute vec2 p; varying vec2 v; void main(){ v = p; gl_Position = vec4(p, 0.0, 1.0); }'));
  // Each pixel finds the direction it looks in; the direction is turned by pitch and yaw and picks the point of the picture.
  //   mode 0  default       a normal lens at the centre of the sphere
  //   mode 1  flat          the picture itself, unrolled
  //   mode 2  little planet  stereographic, looking down: the ground becomes a ball, the sky surrounds it
  //   mode 3  crystal ball  the sphere seen from just outside it: its far side shows through, round as a glass ball
  // `scale` is the one number zoom changes in each mode.
  gl.attachShader(program, compile(gl.FRAGMENT_SHADER, `
    precision highp float;
    varying vec2 v;
    uniform sampler2D tex;
    uniform int mode;
    uniform float yaw, pitch, scale, aspect;
    const float PI = 3.14159265;
    const float AWAY = 1.15;
    const vec3 DARK = vec3(0.067);
    vec3 look(vec3 d) {
      float cp = cos(pitch), sp = sin(pitch);
      d = vec3(d.x, d.y * cp + d.z * sp, -d.y * sp + d.z * cp);
      float cy = cos(yaw), sy = sin(yaw);
      d = vec3(d.x * cy + d.z * sy, d.y, -d.x * sy + d.z * cy);
      float u = fract(atan(d.x, d.z) / (2.0 * PI) + 0.5);
      float w = 0.5 - asin(clamp(d.y, -1.0, 1.0)) / PI;
      return texture2D(tex, vec2(u, w)).rgb;
    }
    void main() {
      vec2 p = vec2(v.x * aspect, v.y);
      vec3 colour = DARK;
      if (mode == 0) {
        colour = look(normalize(vec3(p * scale, 1.0)));
      } else if (mode == 1) {
        // scale = half the height the picture takes (1 = the window's half height); it is twice as wide as high.
        float x = p.x / (4.0 * scale), y = -p.y / (2.0 * scale);
        float w = 0.5 + y - pitch / PI;
        if (abs(x) <= 0.5 && w >= 0.0 && w <= 1.0) colour = texture2D(tex, vec2(fract(x + 0.5 + yaw / (2.0 * PI)), w)).rgb;
      } else if (mode == 2) {
        vec2 q = p * scale;
        float r2 = dot(q, q);
        colour = look(vec3(2.0 * q, 1.0 - r2) / (1.0 + r2));
      } else {
        // scale = the ball's radius on screen.
        vec2 q = p / scale;
        float r = length(q);
        if (r < 1.0) {
          float edge = tan(asin(1.0 / AWAY));
          vec3 ray = normalize(vec3(q * edge, 1.0));
          float b = -AWAY * ray.z;
          float far = -b + sqrt(max(b * b - (AWAY * AWAY - 1.0), 0.0));
          vec3 seen = look(vec3(0.0, 0.0, -AWAY) + far * ray);
          // Glass: darker towards the rim, a soft light spot at the upper left, a smooth outline.
          seen *= 1.0 - 0.45 * pow(r, 4.0);
          seen += 0.22 * pow(max(0.0, 1.0 - 2.4 * length(q - vec2(-0.42, 0.48))), 2.0);
          colour = mix(seen, DARK, smoothstep(0.99, 1.0, r));
        }
      }
      gl_FragColor = vec4(colour, 1.0);
    }`));
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) { dioxus.send({ error: 'shader' }); return; }
  gl.useProgram(program);
  const buffer = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  const at = gl.getAttribLocation(program, 'p');
  gl.enableVertexAttribArray(at);
  gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
  const u = name => gl.getUniformLocation(program, name);

  // Per view: its number in the shader, `scale` fully zoomed out and fully zoomed in, the scale it opens with, and the
  // pitch it opens with.
  const VIEWS = {
    default: { mode: 0, out: Math.tan(55 * Math.PI / 180), in: Math.tan(12.5 * Math.PI / 180), start: 1, pitch: 0 },
    flat: { mode: 1, out: 1, in: 8, start: 1, pitch: 0 },
    planet: { mode: 2, out: 4.5, in: 0.8, start: 1.7, pitch: -Math.PI / 2 },
    ball: { mode: 3, out: 0.6, in: 2.6, start: 0.92, pitch: 0 },
  };
  const state = { name: 'default', yaw: 0, pitch: 0, zoom: {}, rotating: false, ready: false };
  for (const [name, view] of Object.entries(VIEWS)) state.zoom[name] = Math.log(view.start / view.out) / Math.log(view.in / view.out);
  const clamp = (x, low, high) => Math.max(low, Math.min(high, x));
  const scaleNow = () => {
    const view = VIEWS[state.name];
    const scale = view.out * Math.pow(view.in / view.out, state.zoom[state.name]);
    // The flat picture fully zoomed out fits the window, however narrow it is.
    return state.name === 'flat' ? scale * Math.min(1, aspect() / 2) : scale;
  };
  const aspect = () => Math.max(1, canvas.clientWidth) / Math.max(1, canvas.clientHeight);

  // Where the view points on the ground and how wide it sees, for the small map.
  const pointing = () => {
    const degrees = 180 / Math.PI, scale = scaleNow();
    let angle = 360;
    if (state.name === 'default') angle = 2 * Math.atan(scale * aspect()) * degrees;
    else if (state.name === 'flat') angle = 360 * Math.min(1, aspect() / (2 * scale));
    else if (state.name === 'planet' && state.pitch > -1) angle = Math.min(360, 4 * Math.atan(scale * aspect()) * degrees);
    else if (state.name === 'ball') angle = 300;
    const bearing = centreHeading === null ? null : (((centreHeading + state.yaw * degrees) % 360) + 360) % 360;
    return [bearing, angle];
  };
  const tellMap = () => { if (window.__pnViewMap) window.__pnViewMap(...pointing()); };

  const draw = () => {
    if (!canvas.isConnected || !state.ready) return;
    const ratio = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(canvas.clientWidth * ratio)), h = Math.max(1, Math.round(canvas.clientHeight * ratio));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    if (state.name === 'flat') {
      // Up and down only as far as the picture reaches beyond the window.
      const room = Math.PI * Math.max(0, 0.5 - 1 / (2 * scaleNow()));
      state.pitch = clamp(state.pitch, -room, room);
    }
    gl.viewport(0, 0, w, h);
    gl.uniform1i(u('mode'), VIEWS[state.name].mode);
    gl.uniform1f(u('yaw'), state.yaw);
    gl.uniform1f(u('pitch'), state.pitch);
    gl.uniform1f(u('scale'), scaleNow());
    gl.uniform1f(u('aspect'), w / h);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    tellMap();
  };

  const setZoom = z => {
    state.zoom[state.name] = clamp(z, 0, 1);
    dioxus.send({ zoom: state.zoom[state.name] });
    draw();
  };

  // Automatic rotation: a slow turn to the right, paused while the picture is held.
  let from = null, last = 0;
  const turn = now => {
    if (!state.rotating || !canvas.isConnected) return;
    if (!from && last) { state.yaw += (now - last) / 1000 * (8 * Math.PI / 180); draw(); }
    last = now;
    requestAnimationFrame(turn);
  };

  window.__pnView = {
    zoom: setZoom,
    zoomBy: step => setZoom(state.zoom[state.name] + step),
    projection: name => {
      if (!VIEWS[name]) return;
      state.name = name;
      state.pitch = VIEWS[name].pitch;
      setZoom(state.zoom[name]);
    },
    rotate: on => {
      if (on === state.rotating) return;
      state.rotating = on;
      last = 0;
      if (on) requestAnimationFrame(turn);
    },
    tell: tellMap,
    // What is on screen, as a JPEG address. Drawn again first: the graphics keep the picture only until it is shown.
    snapshot: () => { draw(); return canvas.toDataURL('image/jpeg', 0.92); },
  };

  const image = new Image();
  image.onerror = () => dioxus.send({ error: 'picture' });
  image.onload = () => {
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB, gl.RGB, gl.UNSIGNED_BYTE, image);
    // Not a power of two: no repeat and no mipmaps; the shader wraps the horizontal coordinate itself.
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    state.ready = true;
    setZoom(state.zoom[state.name]);
  };
  image.src = pictureAddress;

  canvas.addEventListener('pointerdown', e => { from = [e.clientX, e.clientY]; canvas.setPointerCapture(e.pointerId); canvas.style.cursor = 'grabbing'; });
  const release = () => { from = null; canvas.style.cursor = 'grab'; };
  canvas.addEventListener('pointerup', release);
  canvas.addEventListener('pointercancel', release);
  canvas.addEventListener('pointermove', e => {
    if (!from) return;
    const dx = e.clientX - from[0], dy = e.clientY - from[1];
    from = [e.clientX, e.clientY];
    const height = Math.max(1, canvas.clientHeight), scale = scaleNow();
    // Dragging moves the picture with the pointer: the view turns the other way.
    if (state.name === 'flat') {
      // The picture is `scale` window heights high and twice as wide: a drag moves exactly with it.
      state.yaw -= dx / (2 * scale * height) * 2 * Math.PI;
      state.pitch += dy / (scale * height) * Math.PI;
    } else {
      // Radians per pixel at the middle of the window.
      const per = (state.name === 'default' ? 2 * scale : state.name === 'planet' ? 4 * scale : 5 / scale) / height;
      state.yaw -= dx * per;
      const low = state.name === 'planet' ? -Math.PI / 2 : -1.5;
      state.pitch = clamp(state.pitch + dy * per, low, 1.5);
    }
    draw();
  });
  canvas.addEventListener('wheel', e => {
    e.preventDefault();
    if (e.deltaY !== 0) setZoom(state.zoom[state.name] - Math.sign(e.deltaY) * 0.05);
  }, { passive: false });
  new ResizeObserver(draw).observe(canvas);
  canvas.style.cursor = 'grab';
})();
