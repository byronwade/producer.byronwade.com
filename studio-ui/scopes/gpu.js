import {CHROMA_BINS as BINS, CHROMA_GAIN as GAIN, CODES, GLOW, TO_709, sampling} from './maths.js';

// The picture is uploaded once per frame. Points are then scattered into two
// grids of counts, and everything else (traces, histogram) is read from those.
const HEAD = `#version 300 es
precision highp float;precision highp int;precision highp sampler2D;`;
const SCREEN = HEAD + `void main(){gl_Position=vec4(vec2[3](vec2(-1),vec2(3,-1),vec2(-1,3))[gl_VertexID],0,1);}`;
const COUNT = HEAD + `out float n;void main(){n=1.;}`;

// Pick a pixel from cell (i,j), offset inside the cell so fine patterns cannot line up with the grid.
// Whole-number division: rounded floats skip and repeat pixels at odd sizes.
const PICK = `uniform sampler2D picture;uniform ivec2 size,grid;
ivec3 pick(out int i){
 i=gl_VertexID%grid.x;int j=gl_VertexID/grid.x;
 vec2 inside=fract(vec2(j,i)*vec2(.61803399,.75487767))*.998;
 ivec2 at=(ivec2(i,j)*size+ivec2(inside*vec2(size)))/grid;
 return ivec3(texelFetch(picture,at,0).rgb*255.+.5);
}
int luma(ivec3 c){return 2126*c.r+7152*c.g+722*c.b;}
void put(vec2 bin,vec2 cells){gl_Position=vec4((bin+.5)/cells*2.-1.,0,1);gl_PointSize=1.;}`;

// Makes the picture match the screen: color space first, then the grade. Colors just outside the sRGB range
// are only cut off after the grade, as the browser does.
const FINISH = HEAD + `uniform sampler2D picture;uniform bool convert;uniform mat3 toScreen,gradeBy;uniform vec3 gradeAdd;out vec4 color;
void main(){vec3 c=texelFetch(picture,ivec2(gl_FragCoord.xy),0).rgb;
 if(convert){c=toScreen*mix(c/12.92,pow((c+.055)/1.055,vec3(2.4)),greaterThan(c,vec3(.04045)));vec3 a=abs(c);
  c=sign(c)*mix(a*12.92,1.055*pow(a,vec3(1./2.4))-.055,greaterThan(a,vec3(.0031308)));}
 color=vec4(floor(clamp(gradeBy*c+gradeAdd,0.,1.)*255.+.5)/255.,1);}`;

// The same curve as glow() in maths.js.
const GLOW_CURVE = `uniform float brightness;
float glow(float share,float slope){return pow(clamp(1.+log(share)/slope,${GLOW.floor.toFixed(3)},1.),1./brightness);}`;

const LEVELS = HEAD + PICK + `uniform int channel,columns;
void main(){int i;ivec3 c=pick(i);
 int code=channel==0?(luma(c)+5000)/10000:c[channel-1];
 put(vec2(i*columns/grid.x,channel*${CODES}+code),vec2(columns,${CODES * 4}));}`;

// Whole-number rounding of 128 + chroma * gain, so both engines land in the same bin.
const CHROMA = HEAD + PICK + `
int bin(int d,int k){return (d*${GAIN}+128*k+k/2)/k;}
void main(){int i;ivec3 c=pick(i);int y=luma(c);
 put(vec2(bin(10000*c.b-y,${255 * 18556}),bin(10000*c.r-y,${255 * 15748})),vec2(${BINS}));}`;

const HISTOGRAM = HEAD + `uniform sampler2D levels;uniform int columns;out vec4 n;
float at(int x,int y){return texelFetch(levels,ivec2(x,y),0).r;}
void main(){n=vec4(0);int y=int(gl_FragCoord.x);
 for(int x=0;x<columns;x++)n+=vec4(at(x,y),at(x,y+${CODES}),at(x,y+${CODES * 2}),at(x,y+${CODES * 3}));}`;

// Clipping looks at every source pixel, in blocks that are then added together.
const CLIP = HEAD + `uniform sampler2D picture;uniform ivec2 size;uniform ivec2 limits;
layout(location=0) out vec4 low;layout(location=1) out vec4 high;
void main(){low=high=vec4(0);ivec2 at=ivec2(gl_FragCoord.xy)*8;
 for(int y=0;y<8;y++)for(int x=0;x<8;x++){ivec2 p=at+ivec2(x,y);
  if(p.x>=size.x||p.y>=size.y)continue;
  ivec3 c=ivec3(texelFetch(picture,p,0).rgb*255.+.5);
  bvec3 l=lessThanEqual(c,ivec3(limits.x)),h=greaterThanEqual(c,ivec3(limits.y));
  low+=vec4(l,any(l));high+=vec4(h,any(h));}}`;
const SUM = HEAD + `uniform sampler2D a,b;uniform ivec2 size;
layout(location=0) out vec4 low;layout(location=1) out vec4 high;
void main(){low=high=vec4(0);ivec2 at=ivec2(gl_FragCoord.xy)*32;
 for(int y=0;y<32;y++)for(int x=0;x<32;x++){ivec2 p=at+ivec2(x,y);
  if(p.x>=size.x||p.y>=size.y)continue;low+=texelFetch(a,p,0);high+=texelFetch(b,p,0);}}`;

// Each screen pixel adds up exactly the bins it covers, so thin lines survive small panes.
const TRACE = HEAD + GLOW_CURVE + `uniform sampler2D levels;uniform int channel,columns;uniform vec2 origin,area;
uniform ivec2 grid;uniform vec4 ink;out vec4 color;
void main(){vec2 p=gl_FragCoord.xy-origin,cells=vec2(columns,${CODES});
 vec2 a=floor(p)/area*cells,b=(floor(p)+1.)/area*cells;
 float sum=0.,span=0.;ivec2 m=ivec2(a),n=min(ivec2(ceil(b)),ivec2(cells));
 for(int x=m.x;x<n.x;x++){
  float w=min(b.x,float(x+1))-max(a.x,float(x));
  int samples=((x+1)*grid.x+columns-1)/columns-(x*grid.x+columns-1)/columns;
  span+=w*float(samples*grid.y);
  for(int y=m.y;y<n.y;y++)sum+=w*(min(b.y,float(y+1))-max(a.y,float(y)))*texelFetch(levels,ivec2(x,channel*${CODES}+y),0).r;
 }
 float share=sum/max(span,1e-6)/min(1.,b.y-a.y);
 float strength=share>0.?glow(share,${GLOW.level.toFixed(1)})*ink.a:0.;
 color=vec4(ink.rgb*strength,strength);}`;

const DOTS = HEAD + GLOW_CURVE + `uniform sampler2D chroma;uniform vec2 origin,area;uniform float total,scale,spot;uniform vec4 ink;out vec4 color;
void main(){vec2 p=(gl_FragCoord.xy-origin)/area-.5;
 float cell=float(${BINS})/area.x/scale;vec2 at=p*float(${BINS})/scale+128.5;
 float reach=max(spot*cell,.75),strength=0.;ivec2 m=ivec2(floor(at-reach)),n=ivec2(floor(at+reach));
 for(int y=max(m.y,0);y<=min(n.y,${BINS - 1});y++)for(int x=max(m.x,0);x<=min(n.x,${BINS - 1});x++){
  float share=texelFetch(chroma,ivec2(x,y),0).r/total;if(share<=0.)continue;
  float d=length(vec2(x,y)+.5-at)/reach;
  strength=max(strength,glow(share*50.,${GLOW.dot.toFixed(1)})*smoothstep(1.15,.55,d));}
 strength*=ink.a;color=vec4(ink.rgb*strength,strength);}`;

export function createGpu(canvas, timing) {
  // A software renderer would be slower than the plain CPU engine, so refuse it.
  const gl = canvas.getContext('webgl2', {alpha: true, antialias: false, depth: false, failIfMajorPerformanceCaveat: true});
  if (!gl || gl.isContextLost()) return null;
  if (!gl.getExtension('EXT_color_buffer_float') || !gl.getExtension('EXT_float_blend')) return null;
  const timer = timing && gl.getExtension('EXT_disjoint_timer_query_webgl2');

  function program(vertex, fragment) {
    const p = gl.createProgram();
    for (const [type, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
      const s = gl.createShader(type);
      gl.shaderSource(s, text); gl.compileShader(s); gl.attachShader(p, s); gl.deleteShader(s);
    }
    gl.linkProgram(p);
    return {p, at: {}};
  }
  const programs = {
    finish: program(SCREEN, FINISH), levels: program(LEVELS, COUNT), chroma: program(CHROMA, COUNT), histogram: program(SCREEN, HISTOGRAM),
    clip: program(SCREEN, CLIP), sum: program(SCREEN, SUM), trace: program(SCREEN, TRACE), dots: program(SCREEN, DOTS),
  };
  for (const {p} of Object.values(programs)) {
    if (!gl.getProgramParameter(p, gl.LINK_STATUS) && !gl.isContextLost()) {
      const why = gl.getAttachedShaders(p).map(s => gl.getShaderInfoLog(s)).join('\n');
      throw Error('A scope shader did not compile. ' + why);
    }
  }
  let active;
  const use = name => { active = programs[name]; gl.useProgram(active.p); };
  const set = (name, kind, ...values) => {
    active.at[name] ??= gl.getUniformLocation(active.p, name);
    gl['uniform' + kind](active.at[name], ...values);
  };

  function texture(width, height, format) {
    const t = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, t);
    for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.NEAREST);
    for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE);
    if (format) gl.texStorage2D(gl.TEXTURE_2D, 1, format, width, height);
    return t;
  }
  function target(width, height, format, count = 1) {
    const textures = Array.from({length: count}, () => texture(width, height, format));
    const frame = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
    const slots = textures.map((t, i) => {
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0 + i, gl.TEXTURE_2D, t, 0);
      return gl.COLOR_ATTACHMENT0 + i;
    });
    gl.drawBuffers(slots);
    return {textures, frame, width, height};
  }
  const drop = t => { if (t) { t.textures.forEach(x => gl.deleteTexture(x)); gl.deleteFramebuffer(t.frame); } };
  const aim = t => { gl.bindFramebuffer(gl.FRAMEBUFFER, t.frame); gl.viewport(0, 0, t.width, t.height); };
  const bind = (t, unit = 0) => { gl.activeTexture(gl.TEXTURE0 + unit); gl.bindTexture(gl.TEXTURE_2D, t); };

  const largest = gl.getParameter(gl.MAX_TEXTURE_SIZE);
  const picture = texture();
  const chroma = target(BINS, BINS, gl.R32F);
  const histogram = target(CODES, 1, gl.RGBA32F);
  // Holds pictures that only a 2D canvas converts to screen color, such as HDR and wide-gamut video.
  const stage = document.createElement('canvas'), stageCtx = stage.getContext('2d', {alpha: false});
  let finished, levels, sums = [], size = [0, 0], grid = null, has = {};
  const reads = new Set();
  // The first picture through the canvas can keep the graphics card busy for seconds. Any readback in that time would
  // freeze the page, so nothing is read or added until this fence passes.
  let warming = null;
  gl.bindVertexArray(gl.createVertexArray());
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);   // see-through pixels count as over black
  gl.blendFunc(gl.ONE, gl.ONE);

  // Read without stalling: copy into a buffer on the graphics card, collect it once its fence passes.
  function read(items, done) {
    const buffers = items.map(([t, slot, x, y, w, h]) => {
      const buffer = gl.createBuffer(), length = w * h * 4;
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, buffer);
      gl.bufferData(gl.PIXEL_PACK_BUFFER, length * 4, gl.STREAM_READ);
      gl.bindFramebuffer(gl.FRAMEBUFFER, t.frame);
      gl.readBuffer(gl.COLOR_ATTACHMENT0 + slot);
      gl.readPixels(x, y, w, h, gl.RGBA, gl.FLOAT, 0);
      gl.readBuffer(gl.COLOR_ATTACHMENT0);
      return [buffer, length];
    });
    gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
    const job = {buffers, done, fence: gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0)};
    gl.flush();
    reads.add(job);
  }

  return {
    kind: 'gpu',
    clipEveryPixel: true,
    renderer: gl.getExtension('WEBGL_debug_renderer_info') ? gl.getParameter(0x9246) : 'unknown',
    fits: (w, h) => w <= largest && h <= largest,
    get waiting() { return reads.size + !!warming; },
    get busy() { return !!warming; },

    // color: 'screen' when the pixels already match the screen, a name in TO_709, or 'other' when only a 2D canvas can convert it.
    analyse(source, width, height, {channels, vector, everyPixel, range, color, grade}) {
      const staged = color === 'other';
      let first = false;
      if (staged) {
        first = stage.width !== width || stage.height !== height;
        if (first) { stage.width = width; stage.height = height; }
        stageCtx.drawImage(source, 0, 0, width, height);
      } else if (stage.width) stage.width = 0;
      bind(picture);
      // Throws a SecurityError when the page may not read this source. A canvas that held one stays blocked until it is resized.
      try { gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, staged ? stage : source); } catch (e) { stage.width = 0; throw e; }
      if (first) { warming = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0); gl.flush(); }
      let shown = picture;
      if (TO_709[color] || grade) {
        if (finished?.width !== width || finished.height !== height) { drop(finished); finished = target(width, height, gl.RGBA8); }
        const {rows, add} = grade || {rows: [1, 0, 0, 0, 1, 0, 0, 0, 1], add: [0, 0, 0]};
        aim(finished); bind(picture); use('finish');
        set('convert', '1i', TO_709[color] ? 1 : 0); if (TO_709[color]) set('toScreen', 'Matrix3fv', true, TO_709[color].flat());
        set('gradeBy', 'Matrix3fv', true, rows); set('gradeAdd', '3f', ...add);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        shown = finished.textures[0];
      } else { drop(finished); finished = null; }
      size = [width, height];
      grid = sampling(width, height, everyPixel);
      const points = grid.across * grid.down;
      if (levels?.width !== grid.columns) { drop(levels); levels = target(grid.columns, CODES * 4, gl.R32F); }
      has = {channels, vector};
      // Cleared even when not measured, so an older picture can never be read back.
      for (const t of [levels, chroma, histogram]) { aim(t); gl.clearBufferfv(gl.COLOR, 0, [0, 0, 0, 0]); }
      bind(shown);
      gl.enable(gl.BLEND);
      if (channels.length) {
        aim(levels);
        use('levels'); set('size', '2i', ...size); set('grid', '2i', grid.across, grid.down); set('columns', '1i', grid.columns);
        for (const c of channels) { set('channel', '1i', c); gl.drawArrays(gl.POINTS, 0, points); }
      }
      if (vector) {
        aim(chroma);
        use('chroma'); set('size', '2i', ...size); set('grid', '2i', grid.across, grid.down);
        gl.drawArrays(gl.POINTS, 0, points);
      }
      gl.disable(gl.BLEND);
      if (channels.length) {
        aim(histogram); bind(levels.textures[0]);
        use('histogram'); set('columns', '1i', grid.columns); gl.drawArrays(gl.TRIANGLES, 0, 3);
      }

      const steps = [[Math.ceil(width / 8), Math.ceil(height / 8)]];
      while (steps.at(-1)[0] > 1 || steps.at(-1)[1] > 1) steps.push(steps.at(-1).map(n => Math.ceil(n / 32)));
      if (sums.length !== steps.length || steps.some(([w, h], i) => sums[i].width !== w || sums[i].height !== h)) {
        sums.forEach(drop); sums = steps.map(([w, h]) => target(w, h, gl.RGBA32F, 2));
      }
      aim(sums[0]); bind(shown);
      use('clip'); set('size', '2i', ...size); set('limits', '2i', range.black, range.white); gl.drawArrays(gl.TRIANGLES, 0, 3);
      use('sum'); set('b', '1i', 1);
      for (let i = 1; i < sums.length; i++) {
        const from = sums[i - 1];
        aim(sums[i]); bind(from.textures[1], 1); bind(from.textures[0]);
        set('size', '2i', from.width, from.height); gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
      // The canvas cuts colors off at the sRGB range before the grade; the browser does it after.
      return {...grid, samples: points, estimated: !!grade && staged};
    },

    stats(done) {
      const end = sums.at(-1);
      read([[histogram, 0, 0, 0, CODES, 1], [end, 0, 0, 0, 1, 1], [end, 1, 0, 0, 1, 1]], ([bins, low, high]) => {
        const counts = Array.from({length: 4}, (_, c) => Float32Array.from({length: CODES}, (_, i) => bins[i * 4 + c]));
        done({histogram: counts, low: [...low], high: [...high]});
      });
    },
    // One column of the level grid, or a small square of the chroma grid.
    column(x, done) { read([[levels, 0, x, 0, 1, CODES * 4]], ([v]) => done(v.filter((_, i) => i % 4 === 0))); },
    around(x, y, r, done) {
      const a = Math.max(0, x - r), b = Math.max(0, y - r);
      read([[chroma, 0, a, b, Math.min(BINS, x + r + 1) - a, Math.min(BINS, y + r + 1) - b]],
        ([v]) => done(v.reduce((n, k, i) => i % 4 ? n : n + k, 0)));
    },
    grids(done) {
      read([[levels, 0, 0, 0, levels.width, CODES * 4], [chroma, 0, 0, 0, BINS, BINS]],
        ([a, b]) => done({levels: a.filter((_, i) => i % 4 === 0), chroma: b.filter((_, i) => i % 4 === 0)}));
    },
    collect() {
      if (warming) {
        if (gl.getSyncParameter(warming, gl.SYNC_STATUS) !== gl.SIGNALED) return;
        gl.deleteSync(warming); warming = null;
      }
      for (const job of [...reads]) {
        if (gl.getSyncParameter(job.fence, gl.SYNC_STATUS) !== gl.SIGNALED) continue;
        reads.delete(job); gl.deleteSync(job.fence);
        job.done(job.buffers.map(([buffer, length]) => {
          const out = new Float32Array(length);
          gl.bindBuffer(gl.PIXEL_PACK_BUFFER, buffer);
          gl.getBufferSubData(gl.PIXEL_PACK_BUFFER, 0, out);
          gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
          gl.deleteBuffer(buffer);
          return out;
        }));
      }
    },

    draw(views, inks, dotScale, ratio, brightness) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT);
      if (!grid) return;
      for (const v of views) {
        const y = canvas.height - v.y - v.h;
        if (v.w < 1 || v.h < 1) continue;
        gl.viewport(v.x, y, v.w, v.h);
        if (v.channel === undefined) {
          if (!has.vector) continue;
          bind(chroma.textures[0]); use('dots');
          set('total', '1f', grid.across * grid.down); set('scale', '1f', dotScale); set('spot', '1f', 2.1 * ratio);
        } else {
          if (!has.channels.includes(v.channel)) continue;
          bind(levels.textures[0]); use('trace');
          set('channel', '1i', v.channel); set('columns', '1i', grid.columns); set('grid', '2i', grid.across, grid.down);
        }
        set('origin', '2f', v.x, y); set('area', '2f', v.w, v.h); set('brightness', '1f', brightness); set('ink', '4f', ...inks[v.channel ?? 0]);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
    },
    clear() { grid = null; },

    // Bench only: time spent on the graphics card, reported later through done(ms).
    timed(work, done) {
      if (!timer) return work();
      const q = gl.createQuery();
      gl.beginQuery(timer.TIME_ELAPSED_EXT, q); work(); gl.endQuery(timer.TIME_ELAPSED_EXT);
      const check = () => {
        if (gl.isContextLost()) return;
        if (!gl.getQueryParameter(q, gl.QUERY_RESULT_AVAILABLE)) return setTimeout(check, 20);
        if (!gl.getParameter(timer.GPU_DISJOINT_EXT)) done(gl.getQueryParameter(q, gl.QUERY_RESULT) / 1e6);
        gl.deleteQuery(q);
      };
      setTimeout(check, 20);
    },
    destroy() { reads.clear(); gl.getExtension('WEBGL_lose_context')?.loseContext(); },
  };
}
