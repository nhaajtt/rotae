// A wheel of glass, drawn over pictures. The pictures go into two layers, the file as it was and the file as
// it came out, and the glass bends whichever layer lies under each of its wedges.
const QUAD = `#version 300 es
in vec2 at; uniform vec4 box; uniform vec2 size; out vec2 uv;
void main() { uv = at; vec2 p = (box.xy + at * box.zw) / size; gl_Position = vec4(p.x * 2. - 1., 1. - p.y * 2., 0., 1.); }`;
const PAINT = `#version 300 es
precision highp float; in vec2 uv; uniform sampler2D pic; uniform vec2 soft; out vec4 ink;
void main() { vec4 c = texture(pic, uv); float a = c.a;
  if (soft.x > 0.) a *= smoothstep(0., soft.x, uv.y);
  ink = vec4(c.rgb * a, a); }`;
const FULL = `#version 300 es
in vec2 at; void main() { gl_Position = vec4(at * 2. - 1., 0., 1.); }`;
const LOOK = `#version 300 es
precision highp float;
uniform sampler2D was, came, traced, mark;
uniform vec2 size, hub, axis; uniform vec3 ground; uniform vec4 photo;
uniform float dpr, R, turn, N, hero, hot, lift, fan, spread, seam, bad, wide, core;
out vec4 ink;
const float PI = 3.14159265;
const vec3 LIGHT = vec3(.953), GREEN = vec3(.22, .435, .247);
const vec2 NAME = vec2(.712, .395);

vec2 uv(vec2 p) { return vec2(p.x / size.x, 1. - p.y / size.y); }
float lod = 0.;
vec3 A(vec2 p) { return textureLod(was, uv(p), lod).rgb; }
vec4 B4(vec2 p) { return textureLod(came, uv(p), lod); }
vec3 B(vec2 p) { vec4 c = B4(p); return c.rgb + ground * (1. - c.a); }

// What each of the eight actions on the first wheel makes of the photo.
vec3 action(int k, vec2 p) {
  if (k == 0) return texture(traced, uv(p)).rgb;
  if (k == 1) { vec4 c = B4(p); return c.rgb + GREEN * (1. - c.a); }
  if (k == 2) { float m = texture(mark, p / 340.).a; return mix(A(p), vec3(1.), m * .78); }
  if (k == 3) { vec2 q = hub + (p - hub) * 2.; vec2 i = (q - photo.xy) / photo.zw;
    return i.x < 0. || i.y < 0. || i.x > 1. || i.y > 1. || q.x < 0. || q.y < 0. || q.x > size.x || q.y > size.y ? LIGHT : A(q); }
  if (k == 4) { vec2 q = abs(p - hub - vec2(0., R * .65)), e = abs((p - photo.xy) / photo.zw - NAME);
    return (q.x < R * .16 && q.y < R * .075) || (e.x < .075 && e.y < .028) ? vec3(0.) : A(p); }
  if (k == 5) return A(p);
  if (k == 6) return A(hub * 2. - p);
  vec4 c = B4(p); return c.rgb + LIGHT * (1. - c.a);
}

vec3 under(vec2 p, int k, float side) {
  vec3 plain = mix(A(p), B(p), side);
  return hero > 0. ? mix(plain, action(k, p), hero) : plain;
}

void main() {
  vec2 p = vec2(gl_FragCoord.x, size.y * dpr - gl_FragCoord.y) / dpr;
  vec2 d = p - hub; float dist = length(d), r = dist / max(R, .001);
  float step_ = 2. * PI / N, th = atan(d.x, -d.y) - turn;
  float n = floor(th / step_ + .5), phi = th - n * step_;
  int k = int(mod(n + N * 8., N));
  float middle = n * step_ + turn;

  // the ground outside the wheel: results behind it, originals ahead
  float gone = seam * (1. - step(0., dot(d, axis)));
  vec3 col = mix(A(p), gone > 0. ? B(p) : A(p), gone);

  // one wedge opening like a fan over everything
  bool fanned = false;
  if (spread > 0.) {
    float away = abs(mod(th - fan * step_ + PI, 2. * PI) - PI), reach = mix(R, length(size) * 1.1, spread * spread);
    float edge = mix(step_ * .5, PI + .05, smoothstep(0., .75, spread));
    if (away < edge && dist < reach) { fanned = true; k = int(fan); middle = fan * step_ + turn; col = action(k, p); }
  }

  if (R > 1. && r < 1.7) {
    // the shadow the wheel throws, and the light it gathers inside it
    float s = length(d - R * vec2(.035, .085)) / R - 1.;
    float shade = .42 * exp(-max(s, 0.) * 9.) * smoothstep(1.7, 1., r) + .22 * exp(-max(r - 1., 0.) * 34.);
    col *= 1. - shade * vec3(1., .94, .9);
    float g = exp(-pow((r - 1.075) * 15., 2.)) * pow(max(dot(normalize(d + .001), normalize(vec2(.42, .9))), 0.), 5.);
    col += g * .34 * vec3(1., .98, .9);
  }

  float aa = 1.2 / max(R, 1.);
  if (r < 1. + aa && R > 1.) {
    vec2 out_ = d / max(dist, .001);
    float isHot = hot >= 0. && k == int(hot) ? lift : 0.;
    vec2 ray = vec2(sin(middle), -cos(middle)), along = vec2(-ray.y, ray.x);

    // the shape of the glass, as slopes
    vec2 slope = vec2(0.);
    float edgeDist = r * sin(step_ * .5 - abs(phi)), face = sign(phi);
    float groove = 1. - smoothstep(0., .03, edgeDist);
    bool inHub = r < core;
    if (!inHub) {
      slope += along * face * groove * .85;
      slope += ray * (.05 + .07 * isHot) + d / R * .10;
      slope -= out_ * (1. - smoothstep(0., .035, r - core)) * .8;
    } else {
      slope += d / R * .35;
      slope += out_ * smoothstep(core - .035, core, r) * .9;
      groove = 0.;
    }
    float lip = smoothstep(.925, 1., r);
    slope += out_ * lip * lip * 1.5;

    lod = clamp(length(slope) - .25, 0., 1.2) * 2.4;
    float side = seam * smoothstep(.22, -.22, dot(inHub ? out_ * 0. : ray, axis));
    vec2 bend = -slope * R * .34;
    vec3 c;
    if (inHub) {
      vec3 sum = vec3(0.);
      for (int i = 0; i < 8; i++) { float a = float(i) * .785; sum += under(p + bend + vec2(cos(a), sin(a)) * R * .05, k, side); }
      c = mix(sum / 8., vec3(.955, .967, .958), .86);
    } else {
      float split = .035 + .05 * max(groove, lip);
      c.r = under(p + bend * (1. - split), k, side).r;
      c.g = under(p + bend, k, side).g;
      c.b = under(p + bend * (1. + split), k, side).b;
    }

    // light: a window up on the left, a darker room on the other side
    vec2 lamp = normalize(vec2(-.55, -.83));
    float lit = dot(slope, lamp), power = length(slope);
    c += vec3(1.) * smoothstep(.25, 1.35, lit) * .62;
    c *= 1. - smoothstep(.15, 1.3, -lit) * .40;
    c += vec3(1.) * pow(max(dot(normalize(slope + .0001), lamp), 0.), 24.) * smoothstep(.5, 1., power) * .5;
    if (!inHub) {
      float w = dot(d / R, normalize(vec2(.8, .6))) + .28;
      c += vec3(1.) * (smoothstep(.0, .012, w) - smoothstep(.2, .212, w) + .6 * (smoothstep(.25, .262, w) - smoothstep(.3, .312, w))) * .055 * smoothstep(.98, .8, r);
    }
    // the edge of thick glass is green, and bright where it turns away
    c *= mix(vec3(1.), vec3(.80, .93, .89), smoothstep(.9, 1., r) * .8);
    c += vec3(.93, 1., .98) * smoothstep(.978, .995, r) * (.26 + .34 * max(dot(out_, lamp), 0.));
    if (!inHub) c *= vec3(.955, .985, .97);
    if (hot >= 0.) c = mix(c * mix(1., .88, lift), c * 1.05, isHot);
    if (bad > 0.) {
      c = mix(c, c * vec3(1.06, .86, .84), bad * .55);
      c = mix(c, vec3(.89, .13, .09), bad * smoothstep(.952, .968, r) * .92);
    }
    col = mix(c, col, smoothstep(1. - aa, 1. + aa, r));
  }
  ink = vec4(col, 1.);
}`;

export class Glass {
  constructor(canvas) {
    const gl = canvas.getContext("webgl2", { alpha: false, antialias: false, powerPreference: "high-performance" });
    if (!gl) throw new Error("no WebGL 2");
    this.canvas = canvas;
    this.gl = gl;
    const make = (vs, fs) => {
      const program = gl.createProgram();
      for (const [kind, text] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
        const shader = gl.createShader(kind);
        gl.shaderSource(shader, text);
        gl.compileShader(shader);
        if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader));
        gl.attachShader(program, shader);
      }
      gl.bindAttribLocation(program, 0, "at");
      gl.linkProgram(program);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program));
      const at = {};
      for (let i = 0; i < gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS); i++) { const { name } = gl.getActiveUniform(program, i); at[name] = gl.getUniformLocation(program, name); }
      return { program, at };
    };
    this.paint = make(QUAD, PAINT);
    this.look = make(FULL, LOOK);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    this.layers = [0, 1, 2].map(() => ({ tex: gl.createTexture(), fb: gl.createFramebuffer() }));
    this.blank = this.texture();
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([0, 0, 0, 0]));
    this.size(2, 2, 1);
  }
  texture(wrap = this.gl.CLAMP_TO_EDGE) {
    const { gl } = this, tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    for (const [k, v] of [[gl.TEXTURE_WRAP_S, wrap], [gl.TEXTURE_WRAP_T, wrap], [gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
    return tex;
  }
  /** Puts a picture, a canvas or the current frame of a video into a texture. */
  fill(tex, source, { hard = false, mips = false } = {}) {
    const { gl } = this;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
    if (hard) gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    if (mips) { gl.generateMipmap(gl.TEXTURE_2D); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR); }
  }
  size(w, h, dpr) {
    const { gl, canvas } = this, W = Math.max(2, Math.round(w * dpr)), H = Math.max(2, Math.round(h * dpr));
    if (this.w === w && this.h === h && canvas.width === W && canvas.height === H) return;
    Object.assign(this, { w, h, dpr });
    canvas.width = W;
    canvas.height = H;
    for (const { tex, fb } of this.layers) {
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, W, H, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
      for (const [k, v] of [[gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE], [gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
      if (tex === this.layers[2].tex) gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    }
  }
  /** files: [{ was, came, traced, x, y, w, h, soft }], wheel: { x, y, r, turn, n, core }, and the rest of the uniforms. */
  draw({ files, ground, wheel, axis = [1, 0], hero = 0, hot = -1, lift = 0, fan = 0, spread = 0, seam = 0, bad = 0, mark }) {
    const { gl, w, h, dpr, paint, look } = this;
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.useProgram(paint.program);
    gl.activeTexture(gl.TEXTURE0);
    gl.uniform1i(paint.at.pic, 0);
    gl.uniform2f(paint.at.size, w, h);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    ["was", "came", "traced"].forEach((name, i) => {
      if (i === 2 && hero <= 0) return;
      gl.bindFramebuffer(gl.FRAMEBUFFER, this.layers[i].fb);
      if (i === 1) gl.clearColor(0, 0, 0, 0); else gl.clearColor(...ground, 1);
      gl.clear(gl.COLOR_BUFFER_BIT);
      for (const file of files) {
        if (!file[name] || file.x > w || file.y > h || file.x + file.w < 0 || file.y + file.h < 0) continue;
        gl.bindTexture(gl.TEXTURE_2D, file[name]);
        gl.uniform4f(paint.at.box, file.x, file.y, file.w, file.h);
        gl.uniform2f(paint.at.soft, file.soft || 0, 0);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      }
    });
    gl.disable(gl.BLEND);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    for (const { tex } of this.layers.slice(0, 2)) { gl.bindTexture(gl.TEXTURE_2D, tex); gl.generateMipmap(gl.TEXTURE_2D); }
    gl.useProgram(look.program);
    const at = look.at;
    [this.layers[0].tex, this.layers[1].tex, this.layers[2].tex, mark || this.blank].forEach((tex, i) => { gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, tex); });
    gl.uniform1i(at.was, 0); gl.uniform1i(at.came, 1); gl.uniform1i(at.traced, 2); gl.uniform1i(at.mark, 3);
    gl.uniform2f(at.size, w, h); gl.uniform2f(at.hub, wheel.x, wheel.y); gl.uniform2f(at.axis, ...axis);
    gl.uniform3f(at.ground, ...ground);
    const f = files[0];
    gl.uniform4f(at.photo, f.x, f.y, f.w, f.h);
    for (const [name, value] of Object.entries({ dpr: this.canvas.width / w, R: wheel.r, turn: wheel.turn, N: wheel.n || 8, core: wheel.core ?? 0.3, hero, hot, lift, fan, spread, seam, bad })) gl.uniform1f(at[name], value);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.activeTexture(gl.TEXTURE0);
  }
}
