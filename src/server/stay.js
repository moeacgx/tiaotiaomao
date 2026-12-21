// 每次打开停留页只画当前一跳。序号与计时由服务端给出，动画不负责导航。
(function () {
  'use strict';

  const canvas = document.querySelector('#wait canvas');
  const ctx = canvas.getContext('2d');
  if (!ctx || !window.Path2D || !window.requestAnimationFrame) return;

  const track = document.querySelector('#wait .track');
  const step = Number(track.getAttribute('aria-valuenow')) - 1;
  const total = Number(track.getAttribute('aria-valuemax'));
  const duration = Number(canvas.dataset.duration);
  const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const started = performance.now();
  const width = 1000;
  const height = 426;
  ctx.setTransform(canvas.width / width, 0, 0, canvas.height / height, 0, 0);
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  const visible = Math.min(5, total);
  if (visible === total) track.style.setProperty('--segments', total);

  const ink = '#100d21';
  const cream = '#fffdf6';
  const gold = '#ffb339';
  const stripe = '#ee8421';
  const tau = Math.PI * 2;
  const mix = (a, b, t) => a + (b - a) * t;
  const clamp = x => Math.min(1, Math.max(0, x));

  function smooth(x) {
    const t = clamp(x);
    return t * t * (3 - 2 * t);
  }

  function inkPath(d, fill, edge = ink, width = 10) {
    const shape = new Path2D(d);
    if (fill) {
      ctx.fillStyle = fill;
      ctx.fill(shape);
    }
    if (edge) {
      ctx.lineWidth = width;
      ctx.strokeStyle = edge;
      ctx.stroke(shape);
    }
    return shape;
  }

  function line(d, width, color = ink) {
    inkPath(d, null, color, width);
  }

  function solid(d, color) {
    inkPath(d, color, null);
  }

  function ellipse(x, y, rx, ry, color) {
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.ellipse(x, y, rx, ry, 0, 0, tau);
    ctx.fill();
  }

  function pivot(x, y, angle) {
    ctx.translate(x, y);
    ctx.rotate(angle);
    ctx.translate(-x, -y);
  }

  // 以原图肩背交界处为原点。头、尾、披风和前后腿各有独立的动作。

  function face(pitch, lift) {
    ctx.save();
    ctx.translate(0, lift);
    pivot(133, -40, pitch);
    inkPath('M155 -172 Q174 -223 205 -244 Q247 -216 258 -159 Z', gold);
    inkPath('M208 -229 Q233 -212 249 -170 L209 -184 Z', '#ffadad', ink, 3.5);
    solid('M207 -239 Q243 -203 251 -168 L241 -170 Q231 -206 207 -239', '#fff8e6');
    const head = 'M32 -105 Q11 -173 28 -211 Q34 -231 116 -183 C174 -206 239 -187 270 -149 C313 -94 299 -48 256 -24 C213 6 112 -1 55 -30 Q13 -50 32 -105Z';
    ctx.save();
    ctx.clip(inkPath(head, gold, null));
    solid('M17 -65 Q71 -84 141 -75 Q180 -118 186 -164 Q228 -128 251 -141 L294 -115 L311 -42 L252 10 H30Z', cream);
    solid('M18 -48 Q67 -44 125 -66 Q165 -83 186 -139 L230 -109 L275 -133 L314 -66 L282 14 L31 -3Z', cream);
    solid('M16 -99 Q62 -108 87 -82 L10 -71Z M129 -189 Q153 -182 164 -157 Q158 -153 149 -162 L114 -188Z M157 -196 Q183 -186 194 -164 Q192 -155 180 -166 L141 -195Z M191 -199 Q212 -190 220 -167 Q213 -166 201 -177 L181 -191Z', stripe);
    solid('M37 -205 Q68 -197 95 -164 L73 -156 L80 -155 Q57 -140 48 -121 Q28 -168 37 -205', '#ffacac');
    line('M38 -204 Q71 -193 95 -164 L72 -162 L80 -157 Q67 -150 58 -138', 4);
    solid('M35 -206 Q57 -202 75 -177 L49 -185 L44 -149Z', '#ffc0bc');
    ctx.restore();
    line(head, 10);
    line('M130 -110 Q147 -132 174 -116 M240 -127 Q246 -148 262 -136', 10);
    line('M70 -88 Q101 -95 137 -87 M76 -67 Q107 -77 137 -77 M85 -45 Q108 -60 137 -68 M280 -112 Q310 -130 328 -134 M281 -103 Q314 -112 334 -111 M282 -95 Q309 -95 333 -85', 4.6);
    const mouth = 'M200 -95 Q219 -90 225 -104 Q230 -95 242 -99 C242 -30 198 -39 200 -95Z';
    ctx.save();
    ctx.clip(inkPath(mouth, '#671c24', null));
    solid('M197 -75 Q227 -97 239 -53 L215 -43 L194 -64Z', '#ff9494');
    ctx.restore();
    line(mouth, 4.5);
    line('M193 -100 Q200 -89 221 -101 L225 -106 L222 -115 M225 -106 Q240 -91 246 -107', 5);
    inkPath('M212 -119 Q218 -124 230 -121 Q231 -116 222 -112 Q212 -115 212 -119Z', '#fe8d92', ink, 3);
    ctx.restore();
  }

  function tail(swing) {
    ctx.save();
    pivot(-128, 2, swing);
    const outline = 'M-144 35 Q-184 14 -187 -37 C-204 -78 -230 -110 -293 -97 C-354 -84 -353 -141 -323 -161 C-279 -195 -206 -176 -172 -126 C-149 -94 -142 -54 -104 -30 L-112 22 Z';
    ctx.save();
    ctx.clip(inkPath(outline, gold, null));
    solid('M-238 -189 Q-292 -164 -275 -85 L-369 -87 L-362 -183Z', cream);
    solid('M-219 -180 Q-275 -153 -255 -82 L-238 -85 Q-251 -138 -201 -161Z M-176 -149 Q-222 -134 -225 -74 L-201 -59 Q-207 -98 -160 -123Z M-141 -89 Q-188 -80 -189 -38 L-165 -24 Q-163 -48 -134 -58Z', stripe);
    ctx.restore();
    line(outline, 10);
    ctx.restore();
  }

  function cape(flutter, flight) {
    ctx.save();
    pivot(134, -2, flutter);
    const tip = mix(91, 35, flight);
    const fold = mix(-99, -144, flight);
    const cloth = `M140 -9 Q63 -45 21 -93 C-29 ${fold} -76 ${fold - 18} -125 ${fold + 24}
      Q-80 -83 -152 -61 Q-239 -27 -256 ${tip} Q-177 ${tip - 62} -81 4 C11 29 61 -16 140 5Z`;
    ctx.save();
    ctx.clip(inkPath(cloth, '#4196ff', null));
    solid('M-264 80 Q-184 -43 -58 -10 C26 12 80 -28 143 3 L61 40 L-242 86Z', '#1b5add');
    solid('M-77 -75 C-38 -105 -9 -64 53 -65 L78 -31 Q19 -79 -77 -75 M-61 -55 Q1 -69 89 -23 Q14 -53 -61 -55', '#1266dd');
    solid(`M-134 -110 Q-84 ${fold - 15} -25 ${fold + 15} L-70 -103 Q-96 -115 -134 -110`, '#81c5ff');
    ctx.fillStyle = '#134cd686';
    ctx.fill(capeDots);
    ctx.restore();
    line(cloth, 10);
    line('M15 -64 Q41 -46 74 -40 M-21 -56 Q4 -55 26 -42', 4.3);
    ctx.restore();
  }

  function legs(reach, hind, far, crouch) {
    const rearX = mix(-81, -215, hind) - (far ? 32 : 0);
    const rearY = mix(181 - crouch, 149, hind) - (far ? 27 * hind + 7 : 0);
    const frontX = mix(103, 256, reach) + (far ? 47 : 0);
    const frontY = mix(139 - crouch, 33, reach) - (far ? 32 * reach + 6 : 0);
    const thigh = mix(-43, -126, hind);
    const back = `Q-190 67 ${rearX - 25} ${rearY - 19}
      C${rearX - 51} ${rearY + 12} ${rearX - 14} ${rearY + 49} ${rearX + 17} ${rearY + 31}
      Q${rearX + 31} ${rearY + 28} ${rearX + 39} ${rearY + 14} Q${thigh} 128 -35 94`;
    const front = `C71 109 ${frontX - 59} ${frontY + 27} ${frontX - 19} ${frontY + 33}
      Q${frontX + 34} ${frontY + 43} ${frontX + 35} ${frontY}
      C${frontX + 36} ${frontY - 42} 170 -11 104 -9`;
    if (far) {
      inkPath(`M-154 32 ${back}`, '#f1eae4');
      inkPath(`M46 77 ${front}`, '#f1eae4');
    } else {
      // 让近侧腿、腹部和肩背共用轮廓，爪尖随链环斜度找落点。
      const body = `M-156 38 ${back} Q19 105 86 76 ${front} Q-85 -51 -136 5 Q-143 12 -156 38Z`;
      ctx.save();
      ctx.clip(inkPath(body, cream, null));
      solid('M-162 38 Q-168 5 -122 -36 L103 -34 L145 3 Q113 49 35 45 Q6 43 -34 59 Q-143 110 -162 38Z', gold);
      solid('M-135 -8 Q-131 25 -106 40 Q-137 32 -152 13 M-94 -6 Q-76 72 -62 8 M-39 6 Q-33 68 -8 6', stripe);
      ctx.restore();
      line(body, 10);
      solid('M-48 98 L-12 78 L-32 96 M90 79 L71 68 L125 68Z', ink);
      ctx.save();
      ctx.translate(rearX, rearY);
      ctx.rotate(-1.65 * (1 - hind));
      line('M-29 13 Q-20 18 -8 6 M-16 29 Q-4 27 4 17', 4.1);
      ctx.restore();
    }
    ctx.save();
    ctx.translate(frontX, frontY);
    line('M3 33 Q11 21 1 8 M22 26 Q30 14 21 4', 4.1);
    ctx.restore();
  }

  function cat(x, y, phase, air, crouch, time) {
    const reach = smooth(phase / 0.34) * smooth((1 - phase) / 0.42);
    const hind = smooth(phase / 0.29) * smooth((1 - phase) / 0.32);
    const flap = Math.sin(time * tau - 0.8);
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(0.418, 0.418);
    ctx.translate(-15, -188 + crouch * 32);
    ctx.rotate(air * (phase - 0.42) * 0.44);
    tail(0.28 * (1 - air) + 0.14 * Math.sin(tau * phase) + 0.07 * flap);
    legs(reach * 1.02, hind, true, crouch * 32);
    legs(reach, hind, false, crouch * 32);
    cape(0.065 * flap + 0.09 * Math.sin(tau * phase), air);
    face(0.055 * flap - 0.18 * air * (phase - 0.42), crouch * 12);
    inkPath('M126 -3 C129 -24 156 -15 153 2 C151 18 124 17 126 -3Z', '#ffde20', ink, 6);
    ellipse(136, -5, 3.6, 2.8, '#fff4ad');
    ctx.restore();
  }

  // 每种漫画网点只生成一次，后续绘制复用同一个路径。
  function dots(x, y, dx, dy, columns, rows, size) {
    const pattern = new Path2D();
    for (let row = 0; row < rows; row++) {
      for (let col = 0; col < columns; col++) {
        const radius = size * (1 - Math.hypot(col / columns, row / rows));
        if (radius <= 0.65) continue;
        const cx = x + (col + (row % 2) * 0.5) * dx;
        const cy = y + row * dy;
        pattern.moveTo(cx + radius, cy);
        pattern.arc(cx, cy, radius, 0, tau);
      }
    }
    return pattern;
  }

  const capeDots = dots(-60, -12, -12, -12, 13, 7, 4.5);
  const ringDots = dots(65, 28, -5, -4, 13, 7, 2.3);
  const skyDots = dots(1000, 2, -17, 16, 18, 11, 6.6);
  const edgeDots = dots(0, 322, 16, -14, 18, 15, 6.3);
  const cornerDots = dots(0, 0, 13, 11, 12, 6, 5.4);
  const floorDots = dots(1000, 426, -15, -13, 15, 8, 6.1);
  const sky = ctx.createLinearGradient(0, 0, 0, height);
  sky.addColorStop(0, '#655df9');
  sky.addColorStop(1, '#896bfa');

  function glint(x, y, size, color) {
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(size, size);
    solid('M0 -1.25Q.11 -.14 1 0Q.12 0.14 0 1.25Q-.11 0.14 -1 0Q-.12 -.14 0 -1.25Z', color);
    ctx.restore();
  }

  function scenery(time) {
    ctx.fillStyle = sky;
    ctx.fillRect(0, 0, width, height);
    ctx.fillStyle = '#3126bd91';
    ctx.fill(skyDots);
    ctx.fillStyle = '#352cc47a';
    ctx.fill(edgeDots);
    solid('M0 0H289Q190 7 100 41L149 14Q75 32 0 78Z', '#ffe344');
    ctx.fillStyle = '#f9a104a6';
    ctx.fill(cornerDots);
    solid('M0 378L161 347L99 370Q400 320 671 337Q855 345 1000 263V426H0Z', '#ffdf35');
    solid('M0 403L93 382L63 401L164 389L43 421L66 403L0 422Z', '#fff088');
    ctx.fillStyle = '#f4a00abb';
    ctx.fill(floorDots);
    const shift = 12 * Math.sin(time * tau);
    ctx.save();
    ctx.translate(-shift, 0);
    solid('M5 132L188 79L43 126L97 114L16 135Z M0 157L72 136L5 162Z M844 208L1079 152L1018 176Z M904 215L1050 190L1021 202Z', '#ffffff40');
    ctx.restore();
    const pulse = Math.cos(time * tau);
    glint(749, 73, 10 + pulse * 2, '#fff');
    glint(774, 58, 5 - pulse * 2, '#fff');
    glint(258, 73, 7 - pulse * 2, '#ffe952');
    glint(945, 218, 9 + pulse * 1.8, '#ffec61');
    glint(68, 217, 9 - pulse * 1.7, 'white');
  }

  function ring(x, y, scale, active, dip, burst) {
    ctx.save();
    ctx.translate(x, y + 23);
    ellipse(-6, 42 * scale, 80 * scale, 7.5 * scale, '#513bcddd');
    ctx.translate(0, 7 * dip);
    ctx.rotate(-0.233 + dip * 0.13);
    ctx.scale(scale * (1 + 0.075 * dip), scale * (1 - 0.26 * dip));
    const base = 'M-42 -28H42 A28 28 0 0 1 42 28H-42 A28 28 0 0 1 -42 -28Z M-39 -10 A10 10 0 0 0 -39 10 H39 A10 10 0 0 0 39 -10Z';
    ctx.save();
    ctx.translate(0, 7);
    inkPath(base, '#4e34bd', ink, 6);
    ctx.restore();
    ctx.save();
    ctx.translate(-1, -3);
    line(base, 10, active ? '#fffdf6' : '#ece8ff');
    ctx.restore();
    const body = inkPath(base, active ? '#ffdb0b' : '#b8b0ff', null);
    ctx.save();
    ctx.clip(body);
    ctx.fillStyle = active ? '#c47414' : '#6b5bd6';
    ctx.fill(ringDots);
    solid('M-67 -10 Q-54 -31 -8 -25 L-18 -20 Q-52 -25 -67 -10', active ? '#fff4a1' : '#f7f3ff');
    ctx.restore();
    line(base, 6.2);
    line('M-43 11H24', 2.6, active ? '#fff6b1' : '#e7e3ff');
    ctx.restore();
    if (burst > 0) {
      ctx.save();
      ctx.translate(x, y + 5);
      ctx.scale(scale, scale);
      ctx.globalAlpha = burst;
      for (const side of [-1, 1]) {
        ctx.save();
        ctx.scale(side, 1);
        ctx.translate(18 * (1 - burst), -14 * (1 - burst));
        const pop = 'M73 -23L89 -44 M81 -10L105 -19 M56 -36L61 -55';
        line(pop, 11, 'white');
        line(pop, 6, ink);
        glint(94, -63, 14, '#ffe342');
        ctx.restore();
      }
      ctx.restore();
    }
  }

  function arc(x0, y0, x1, y1, fraction) {
    const top = Math.min(y0, y1) - Math.min(155, (x1 - x0) * 0.57);
    ctx.setLineDash([7, 13]);
    line(`M${x0} ${y0} Q${(x0 + x1) / 2} ${top} ${x1} ${y1}`, 4.5, '#fff9');
    ctx.setLineDash([]);
    if (fraction <= 0) return;

    // 截取曲线已经走过的部分，保留圆头和白色描边。
    const endX = mix(x0, x1, fraction);
    const middleY = mix(y0, top, fraction);
    const endY = mix(middleY, mix(top, y1, fraction), fraction);
    const passed = `M${x0} ${y0} Q${(x0 + endX) / 2} ${middleY} ${endX} ${endY}`;
    line(passed, 10, '#fffdf8');
    line(passed, 5.4);
    if (fraction < 1) glint(endX, endY, 11, '#fffadd');
  }

  function streaks(x, y, angle, air) {
    if (air < 0.1) return;
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(angle);
    ctx.scale(air, 0.92);
    ctx.globalAlpha = clamp(air * 1.5);
    solid('M-121 -11Q-167 -9 -214 4Q-168 -3 -121 -11 M-137 7 Q-174 8 -204 18Z M-120 19Q-148 19 -168 29Z', ink);
    solid('M-132 -24L-180 -19L-158 -24Z M-151 39L-199 51L-175 41Z', '#fff');
    ctx.restore();
  }

  function paint(time) {
    // 起跳、抛物线腾空和落地都在同一跳的计时内完成。首尾姿势相同，方便跨页衔接。
    const phase = clamp((time - 0.085) / 0.77);
    const air = 4 * phase * (1 - phase);
    const squash = Math.sin(Math.PI * clamp(time / 0.138));
    const landing = Math.sin(Math.PI * clamp((time - 0.835) / 0.165));
    const progress = step + phase;
    track.style.setProperty('--progress', progress / total);
    scenery(time);

    // 长链路只绘制镜头内的链环，进度条和文字仍按完整跳数计算。
    const offset = Math.max(0, Math.min(progress - visible / 2, total - visible));
    const first = Math.max(0, Math.floor(offset) - 1);
    const last = Math.min(total, Math.ceil(offset + visible) + 1);
    const trackX = index => 146 + 708 * (index - offset) / visible;
    const trackY = index => 331 - 36 * (index - offset) / visible;
    const size = Math.min(1.13, 4.18 / visible);
    for (let i = first; i < last; i++) {
      arc(trackX(i), trackY(i), trackX(i + 1), trackY(i + 1), clamp(progress - i));
    }
    const burst = smooth((time - 0.79) / 0.065) * smooth((1 - time) / 0.09);
    for (let i = first; i <= last; i++) {
      let dip = 0;
      if (i === step) dip = squash;
      if (i === step + 1) dip = landing;
      ring(trackX(i), trackY(i), size, i <= progress, dip, i === step + 1 ? burst : 0);
    }

    const x = trackX(progress);
    const foot = trackY(progress) - 5 + 24 * (1 - size) - air * 91 + (squash + landing) * 13;
    streaks(x, foot - 74, (phase - 0.5) * 0.57, air);
    cat(x, foot, phase, air, squash + landing, time);
    if (step + 1 === total && time > 0.84) {
      const blink = Math.sin(Math.PI * (time - 0.84) / 0.16);
      glint(x - 119, foot - 134, blink * 23, '#ffe33b');
      glint(x + 104, foot - 156, blink * 16, 'white');
    }
  }

  function animate(now) {
    const time = still ? 1 : clamp((now - started) / duration);
    paint(time);
    if (time < 1) requestAnimationFrame(animate);
  }

  animate(started);
  canvas.hidden = false;
})();
