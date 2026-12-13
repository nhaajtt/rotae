// The wheel of glass. It bends whatever lies behind it: the screen under the dragged file, or the
// picture in the main window. Only the wheel and its shadow are drawn; the rest stays see-through.

/** Most wedges (and most options in the outer ring) the wheel can have. */
const MOST = 16;

const FLAT = `#version 300 es
in vec2 at; void main() { gl_Position = vec4(at, 0., 1.); }`;

const LOOK = `#version 300 es
precision highp float;
uniform sampler2D behind;
uniform vec2 size, hub; uniform vec3 ground;
uniform float dpr, R, turn, N, core, bad, seen, M;
uniform vec4 ring;
uniform float heat[${MOST}], warm[${MOST}];
out vec4 ink;
const float PI = 3.14159265;
const vec2 LAMP = vec2(-.5524, -.8336);

vec3 look(vec2 p, float lod) { return textureLod(behind, vec2(p.x / size.x, p.y / size.y), lod).rgb; }
vec4 over(vec4 a, vec4 b) { return a + b * (1. - a.a); }

// What is seen through a piece of glass with this slope, with its colours spread a little.
vec3 through(vec2 p, vec2 slope, float spread) {
  if (seen < .5) return ground;
  vec2 bend = -slope * R * .34;
  float lod = clamp(length(slope) - .25, 0., 1.2) * 2.4;
  return vec3(look(p + bend * (1. - spread), lod).r, look(p + bend, lod).g, look(p + bend * (1. + spread), lod).b);
}

// A window up on the left, a darker room on the other side.
vec3 light(vec3 c, vec2 slope) {
  float lit = dot(slope, LAMP), power = length(slope);
  c += smoothstep(.25, 1.35, lit) * .62;
  c *= 1. - smoothstep(.15, 1.3, -lit) * .40;
  return c + pow(max(dot(normalize(slope + .0001), LAMP), 0.), 24.) * smoothstep(.5, 1., power) * .5;
}

// Picked glass gets brighter and the rest steps back.
vec3 picked(vec3 c, float own, float any) { return mix(c * mix(1., .72, any), c * 1.1 + .03, own); }

vec4 outer(vec2 d, float dist) {
  float mid = (ring.z + ring.w) * .5, thick = (ring.w - ring.z) * .5;
  if (thick < 1.) return vec4(0.);
  float away = mod(atan(d.x, -d.y) - ring.x + PI, 2. * PI) - PI;
  vec2 q = vec2(abs(away) * mid, abs(dist - mid)) - vec2(ring.y * mid, thick) + 20.;
  float edge = length(max(q, 0.)) + min(max(q.x, q.y), 0.) - 20.;
  float shade = .26 * exp(-max(edge, 0.) / R * 16.) * smoothstep(.5 * R, 0., edge);
  vec4 shadow = vec4(0., 0., 0., shade);
  if (edge > 1.2) return shadow;
  vec2 out_ = d / max(dist, .001), side = vec2(-out_.y, out_.x) * sign(away);
  vec2 n = q.x > 0. && q.y > 0. ? normalize(q) : (q.x > q.y ? vec2(1., 0.) : vec2(0., 1.));
  vec2 normal = side * n.x + out_ * n.y * sign(dist - mid);
  float lip = smoothstep(-15., 0., edge);
  float share = 2. * ring.y / M, f = (away + ring.y) / share, k = clamp(floor(f), 0., M - 1.);
  float cut = fract(f) - .5, groove = (1. - smoothstep(0., 4.5, (.5 - abs(cut)) * share * dist)) * step(edge, -9.);
  float own = warm[int(k)], any = 0.;
  for (int i = 0; i < ${MOST}; i++) any = max(any, warm[i]);
  vec2 slope = normal * lip * lip * 1.5 + vec2(-out_.y, out_.x) * sign(cut) * groove * .85 + d / R * .07;
  vec3 c = picked(light(through(hub + d, slope, .035 + .05 * max(groove, lip)), slope), own, any);
  c *= mix(vec3(1.), vec3(.80, .93, .89), lip * .7);
  c += vec3(.93, 1., .98) * smoothstep(-3., 0., edge) * .34;
  float cover = (1. - smoothstep(-1.2, 1.2, edge)) * smoothstep(0., .35, (ring.w - ring.z) / R * 2.);
  return over(vec4(c, 1.) * cover * mix(.86, 1., seen), shadow);
}

void main() {
  vec2 p = vec2(gl_FragCoord.x, size.y * dpr - gl_FragCoord.y) / dpr;
  vec2 d = p - hub; float dist = length(d), r = dist / max(R, .001);
  if (R < 2.) { ink = vec4(0.); return; }
  vec4 under = outer(d, dist);

  // the shadow the wheel throws, and the light it gathers inside it
  float s = length(d - R * vec2(.035, .085)) / R - 1.;
  float shade = .42 * exp(-max(s, 0.) * 9.) * smoothstep(1.7, 1., r) + .22 * exp(-max(r - 1., 0.) * 34.);
  float g = .34 * exp(-pow((r - 1.075) * 15., 2.)) * pow(max(dot(normalize(d + .001), vec2(.4227, .9058)), 0.), 5.);
  under = over(vec4(vec3(g), g), over(vec4(0., 0., 0., shade), under));

  float aa = 1.2 / R;
  if (r >= 1. + aa) { ink = under; return; }

  vec2 out_ = d / max(dist, .001);
  float step_ = 2. * PI / N, th = atan(d.x, -d.y) - turn, n = floor(th / step_ + .5), phi = th - n * step_;
  int k = int(mod(n + N * 8., N));
  float middle = n * step_ + turn, own = heat[k], any = 0.;
  for (int i = 0; i < ${MOST}; i++) any = max(any, heat[i]);
  vec2 ray = vec2(sin(middle), -cos(middle)), along = vec2(-ray.y, ray.x);

  // the shape of the glass, as slopes
  float groove = 1. - smoothstep(0., .03, r * sin(step_ * .5 - abs(phi))), lip = smoothstep(.925, 1., r);
  vec2 slope; vec3 c;
  if (r < core) {
    groove = 0.;
    slope = d / R * .35 + out_ * smoothstep(core - .035, core, r) * .9;
    vec3 sum = vec3(0.);
    for (int i = 0; i < 8; i++) { float a = float(i) * .785; sum += through(p + vec2(cos(a), sin(a)) * R * .05, slope, 0.); }
    c = light(mix(sum / 8., vec3(.955, .967, .958), .88), slope);
  } else {
    slope = along * sign(phi) * groove * .85 + ray * (.05 + .10 * own) + d / R * .10;
    slope -= out_ * (1. - smoothstep(0., .035, r - core)) * .8;
    slope += out_ * lip * lip * 1.5;
    c = light(through(p, slope, .035 + .05 * max(groove, lip)), slope);
    float w = dot(d / R, vec2(.8, .6)) + .28;
    c += (smoothstep(.0, .012, w) - smoothstep(.2, .212, w) + .6 * (smoothstep(.25, .262, w) - smoothstep(.3, .312, w))) * .055 * smoothstep(.98, .8, r);
  }
  // the edge of thick glass is green, and bright where it turns away
  c *= mix(vec3(1.), vec3(.80, .93, .89), smoothstep(.9, 1., r) * .8);
  c += vec3(.93, 1., .98) * smoothstep(.978, .995, r) * (.26 + .34 * max(dot(out_, LAMP), 0.));
  if (r >= core) c = picked(c * vec3(.955, .985, .97), own, any);
  c = mix(c, c * vec3(1.06, .86, .84), bad * .55);
  c = mix(c, vec3(.80, .12, .09), bad * smoothstep(.952, .968, r) * .92);
  ink = over(vec4(min(c, 1.), 1.) * (1. - smoothstep(1. - aa, 1. + aa, r)) * mix(.86, 1., seen), under);
}`;

/** Everything a drawing needs; a wheel hands over the parts it uses. */
const PLAIN = { x: 0, y: 0, r: 0, turn: 0, n: 8, core: 0.36, heat: [], warm: [], bad: 0, ring: { mid: 0, half: 0, from: 0, to: 0, n: 1 } };
const padded = (list) => Float32Array.from({ length: MOST }, (_, i) => list[i] || 0);

class Glass {
  constructor(canvas) {
    this.canvas = canvas;
    this.gl = canvas.getContext('webgl2', { alpha: true, premultipliedAlpha: true, antialias: false, powerPreference: 'high-performance' });
    if (!this.gl) throw new Error('no WebGL 2');
    this.build();
    // the graphics driver can restart while the window waits: build everything again
    canvas.addEventListener('webglcontextlost', (e) => e.preventDefault());
    canvas.addEventListener('webglcontextrestored', () => {
      this.build();
      if (this.picture) this.behind(this.picture, this.ground);
      if (this.last) this.draw(this.last);
    });
  }

  build() {
    const { gl } = this;
    const program = gl.createProgram();
    for (const [kind, text] of [[gl.VERTEX_SHADER, FLAT], [gl.FRAGMENT_SHADER, LOOK]]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, text);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new Error(gl.getShaderInfoLog(shader));
      gl.attachShader(program, shader);
    }
    gl.bindAttribLocation(program, 0, 'at');
    gl.linkProgram(program);
    gl.useProgram(program);
    this.at = new Proxy({}, { get: (seen, name) => (seen[name] ??= gl.getUniformLocation(program, name)) });
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    for (const [k, v] of [[gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE], [gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([214, 214, 213, 255]));
    gl.generateMipmap(gl.TEXTURE_2D);
    this.seen = false;
  }

  /** What lies behind the whole canvas: an image or a canvas, or nothing (the glass turns milky). */
  behind(picture, ground = [0.953, 0.953, 0.953]) {
    const { gl } = this;
    Object.assign(this, { picture, ground, seen: !!picture });
    if (!picture) return;
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, picture);
    gl.generateMipmap(gl.TEXTURE_2D);
  }

  size(w, h, dpr = devicePixelRatio || 1) {
    Object.assign(this, { w, h });
    const [W, H] = [Math.max(1, Math.round(w * dpr)), Math.max(1, Math.round(h * dpr))];
    if (this.canvas.width !== W || this.canvas.height !== H) Object.assign(this.canvas, { width: W, height: H });
  }

  draw(wheel) {
    const { gl, at } = this;
    const v = { ...PLAIN, ...wheel, ring: wheel.ring || PLAIN.ring };
    this.last = wheel;
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.uniform2f(at.size, this.w, this.h);
    gl.uniform2f(at.hub, v.x, v.y);
    gl.uniform3f(at.ground, ...(this.ground || [0.953, 0.953, 0.953]));
    gl.uniform4f(at.ring, v.ring.mid, v.ring.half, v.ring.from, v.ring.to);
    gl.uniform1fv(at['heat'], padded(v.heat));
    gl.uniform1fv(at['warm'], padded(v.warm));
    for (const [name, x] of Object.entries({ dpr: this.canvas.width / this.w, R: v.r, turn: v.turn, N: v.n, core: v.core, bad: v.bad, M: v.ring.n, seen: this.seen ? 1 : 0 })) gl.uniform1f(at[name], x);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }
}

/** The same wheel as plain paper: for "Reduce transparency" and computers without WebGL. */
class Paper {
  constructor(canvas) {
    this.canvas = canvas;
    this.pen = canvas.getContext('2d');
  }

  behind() {}

  size(w, h, dpr = devicePixelRatio || 1) {
    Object.assign(this, { w, h, dpr });
    Object.assign(this.canvas, { width: Math.max(1, Math.round(w * dpr)), height: Math.max(1, Math.round(h * dpr)) });
  }

  draw(wheel) {
    const { pen, dpr } = this;
    const v = { ...PLAIN, ...wheel, ring: wheel.ring || PLAIN.ring };
    pen.setTransform(dpr, 0, 0, dpr, 0, 0);
    pen.clearRect(0, 0, this.w, this.h);
    if (v.r < 2) return;
    pen.translate(v.x, v.y);
    const slice = (from, to, a, b, fill) => {
      if (to - from < 1) return;
      const top = -Math.PI / 2;
      const gap = 1.5 / ((from + to) / 2);
      pen.beginPath();
      pen.arc(0, 0, to, top + a + gap, top + b - gap);
      pen.arc(0, 0, from, top + b - gap, top + a + gap, true);
      pen.closePath();
      pen.fillStyle = fill;
      pen.fill();
    };
    const tone = (h) => `rgb(${[243, 243, 243].map((c, i) => Math.round(c + ([196, 195, 194][i] - c) * (h || 0))).join(' ')})`;
    pen.shadowColor = 'rgb(0 0 0 / 0.3)';
    pen.shadowBlur = 24 * dpr;
    pen.shadowOffsetY = 8 * dpr;
    pen.beginPath();
    pen.arc(0, 0, v.r, 0, 2 * Math.PI);
    pen.fillStyle = v.bad ? '#b3261e' : '#c4c3c2';
    pen.fill();
    pen.shadowColor = 'transparent';
    const step = (2 * Math.PI) / v.n;
    for (let i = 0; i < v.n; i++) slice(v.r * v.core, v.r - (v.bad ? 4 : 1), (i - 0.5) * step + v.turn, (i + 0.5) * step + v.turn, tone(v.heat[i]));
    for (let i = 0; i < v.ring.n; i++) {
      const share = (2 * v.ring.half) / v.ring.n;
      const a = v.ring.mid - v.ring.half + i * share;
      slice(v.ring.from, v.ring.to, a, a + share, tone(v.warm[i]));
    }
    pen.beginPath();
    pen.arc(0, 0, v.r * v.core, 0, 2 * Math.PI);
    pen.fillStyle = '#fff';
    pen.fill();
  }
}

/** Glass when the computer can draw it and the user wants it, paper otherwise. */
export function makeGlass(canvas, plain = false) {
  if (!plain) {
    try {
      return new Glass(canvas);
    } catch {
      // no WebGL 2 here: a canvas that failed to give one can still be drawn on as paper
      if (canvas.parentNode) {
        const fresh = canvas.cloneNode();
        canvas.replaceWith(fresh);
        return new Paper(fresh);
      }
    }
  }
  return new Paper(canvas);
}
