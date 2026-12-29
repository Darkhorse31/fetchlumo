const REDUCED_MOTION_QUERY = window.matchMedia('(prefers-reduced-motion: reduce)');
const IS_MOBILE = () => window.innerWidth <= 768;

function hasWebGLSupport() {
  try {
    const testCanvas = document.createElement('canvas');
    return !!(
      window.WebGLRenderingContext &&
      (testCanvas.getContext('webgl2') || testCanvas.getContext('webgl'))
    );
  } catch (e) {
    return false;
  }
}

function getThemeColors() {
  const isLight = document.documentElement.getAttribute('data-theme') === 'light';
  return {
    isLight,
    cyan: isLight ? 0x008b99 : 0x00e6f0,
    teal: isLight ? 0x00525c : 0x007a85,
    accentWarm: isLight ? 0x0284c7 : 0x38bdf8,
    core: isLight ? 0x0f172a : 0xf8fafc,
    slab: isLight ? 0x1e293b : 0x0f172a,
    wireOpacity: isLight ? 0.45 : 0.65,
    glassOpacity: isLight ? 0.22 : 0.26,
    ringOpacity: isLight ? 0.16 : 0.22
  };
}

function createFileBlockShape(THREE) {
  const w = 0.85;
  const h = 1.12;
  const cut = 0.34;
  const shape = new THREE.Shape();
  shape.moveTo(-w, -h);
  shape.lineTo(w, -h);
  shape.lineTo(w, h - cut);
  shape.lineTo(w - cut, h);
  shape.lineTo(-w, h);
  shape.closePath();
  return shape;
}

function createHeroScene(THREE, container, pauseBtn, onContextLost) {
  const canvas = document.createElement('canvas');
  canvas.className = 'hero-three-canvas';
  canvas.setAttribute('aria-hidden', 'true');
  container.insertBefore(canvas, container.firstChild);

  let renderer;
  try {
    renderer = new THREE.WebGLRenderer({
      canvas,
      alpha: true,
      antialias: !IS_MOBILE(),
      powerPreference: 'high-performance'
    });
  } catch (e) {
    canvas.remove();
    onContextLost();
    return null;
  }

  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(40, 1, 0.1, 100);
  camera.position.set(0, 0.25, 6.2);

  const colors = getThemeColors();

  const ambientLight = new THREE.AmbientLight(0xffffff, 0.9);
  scene.add(ambientLight);

  const keyLight = new THREE.DirectionalLight(colors.cyan, 2.4);
  keyLight.position.set(4, 5, 6);
  scene.add(keyLight);

  const rimLight = new THREE.DirectionalLight(colors.accentWarm, 1.6);
  rimLight.position.set(-5, -3, 3);
  scene.add(rimLight);

  const pointLight = new THREE.PointLight(colors.cyan, 1.8, 12);
  pointLight.position.set(0, 0, 1.5);
  scene.add(pointLight);

  const assemblyGroup = new THREE.Group();
  scene.add(assemblyGroup);

  const blockShape = createFileBlockShape(THREE);
  const slabGeo = new THREE.ExtrudeGeometry(blockShape, {
    depth: 0.36,
    bevelEnabled: true,
    bevelSegments: 3,
    steps: 1,
    bevelSize: 0.06,
    bevelThickness: 0.06
  });
  slabGeo.center();

  const slabMat = new THREE.MeshPhysicalMaterial({
    color: colors.cyan,
    emissive: colors.teal,
    emissiveIntensity: 0.22,
    roughness: 0.18,
    metalness: 0.15,
    transparent: true,
    opacity: colors.glassOpacity,
    side: THREE.DoubleSide
  });
  const slabMesh = new THREE.Mesh(slabGeo, slabMat);
  assemblyGroup.add(slabMesh);

  const slabWireGeo = new THREE.EdgesGeometry(slabGeo, 18);
  const slabWireMat = new THREE.LineBasicMaterial({
    color: colors.cyan,
    transparent: true,
    opacity: 0.9
  });
  const slabWire = new THREE.LineSegments(slabWireGeo, slabWireMat);
  slabWire.scale.setScalar(1.01);
  assemblyGroup.add(slabWire);

  const innerLayers = [];
  const layerGeo = new THREE.BoxGeometry(1.18, 0.2, 0.22);
  const layerMat = new THREE.MeshStandardMaterial({
    color: colors.core,
    emissive: colors.teal,
    emissiveIntensity: 0.7,
    roughness: 0.25,
    metalness: 0.65
  });
  for (let i = 0; i < 4; i++) {
    const layer = new THREE.Mesh(layerGeo, layerMat);
    layer.position.set(0, -0.62 + i * 0.4, 0);
    assemblyGroup.add(layer);
    innerLayers.push(layer);
  }

  const rings = [];
  const ringConfigs = [
    { r: 2.05, tube: 0.014, rx: Math.PI * 0.38, ry: 0.2 },
    { r: 2.55, tube: 0.012, rx: -Math.PI * 0.32, ry: -0.35 }
  ];
  const ringMat = new THREE.MeshBasicMaterial({
    color: colors.cyan,
    transparent: true,
    opacity: colors.ringOpacity
  });
  ringConfigs.forEach((rc) => {
    const rGeo = new THREE.TorusGeometry(rc.r, rc.tube, 8, 72);
    const rMesh = new THREE.Mesh(rGeo, ringMat);
    rMesh.rotation.set(rc.rx, rc.ry, 0);
    scene.add(rMesh);
    rings.push(rMesh);
  });

  const streamCount = 6;
  const curves = [];
  const guideMat = new THREE.LineBasicMaterial({
    color: colors.teal,
    transparent: true,
    opacity: 0.35
  });

  for (let s = 0; s < streamCount; s++) {
    const angle = (s / streamCount) * Math.PI * 2 + 0.3;
    const startR = 3.85;
    const midR = 2.2;
    const yStart = ((s % 3) - 1) * 1.35;
    const yTarget = ((s % 4) - 1.5) * 0.38;
    const p0 = new THREE.Vector3(Math.cos(angle) * startR, yStart, Math.sin(angle) * startR * 0.65);
    const p1 = new THREE.Vector3(Math.cos(angle + 0.55) * midR, yStart * 0.45, Math.sin(angle + 0.55) * midR * 0.7);
    const p2 = new THREE.Vector3(Math.cos(angle + 0.9) * 0.75, yTarget, Math.sin(angle + 0.9) * 0.35);
    const p3 = new THREE.Vector3(0, yTarget, 0);

    const curve = new THREE.CatmullRomCurve3([p0, p1, p2, p3]);
    curves.push(curve);

    const pts = curve.getPoints(36);
    const guideGeo = new THREE.BufferGeometry().setFromPoints(pts);
    const guideLine = new THREE.Line(guideGeo, guideMat);
    scene.add(guideLine);
  }

  const packetsPerStream = IS_MOBILE() ? 7 : 11;
  const totalPackets = streamCount * packetsPerStream;
  const pktGeo = new THREE.BoxGeometry(0.24, 0.085, 0.085);
  const pktMat = new THREE.MeshStandardMaterial({
    color: colors.cyan,
    emissive: colors.cyan,
    emissiveIntensity: 0.55,
    roughness: 0.2,
    metalness: 0.4
  });
  const packets = new THREE.InstancedMesh(pktGeo, pktMat, totalPackets);
  scene.add(packets);

  const packetData = [];
  for (let s = 0; s < streamCount; s++) {
    for (let k = 0; k < packetsPerStream; k++) {
      packetData.push({
        stream: s,
        progress: k / packetsPerStream,
        speed: 0.24 + (s % 3) * 0.05
      });
    }
  }

  const dummy = new THREE.Object3D();
  const posVec = new THREE.Vector3();
  const tanVec = new THREE.Vector3();
  let pointerX = 0;
  let pointerY = 0;
  let isVisible = true;
  let isPaused = false;
  let rafId = null;
  let contextLost = false;
  const clock = new THREE.Clock();

  function resize() {
    const rect = container.getBoundingClientRect();
    const w = Math.max(rect.width, 200);
    const h = Math.max(rect.height, 200);
    renderer.setSize(w, h, false);
    const aspect = w / h;
    camera.aspect = aspect;
    camera.fov = aspect < 1.15 ? 46 : 38;
    camera.position.z = aspect < 1.15 ? 5.6 : 5.2;
    camera.updateProjectionMatrix();
    renderFrame(0);
  }

  function updateTheme() {
    const c = getThemeColors();
    keyLight.color.setHex(c.cyan);
    rimLight.color.setHex(c.accentWarm);
    pointLight.color.setHex(c.cyan);
    slabMat.color.setHex(c.cyan);
    slabMat.emissive.setHex(c.teal);
    slabMat.opacity = c.glassOpacity;
    slabWireMat.color.setHex(c.cyan);
    layerMat.color.setHex(c.core);
    layerMat.emissive.setHex(c.teal);
    ringMat.color.setHex(c.cyan);
    ringMat.opacity = c.ringOpacity;
    guideMat.color.setHex(c.teal);
    pktMat.color.setHex(c.cyan);
    pktMat.emissive.setHex(c.cyan);
    renderFrame(0);
  }

  function renderFrame(dt) {
    if (contextLost) return;

    const reduced = REDUCED_MOTION_QUERY.matches;
    const elapsed = clock.getElapsedTime();

    if (!reduced && !isPaused && dt > 0) {
      assemblyGroup.rotation.y += dt * 0.32;
      assemblyGroup.rotation.x = Math.sin(elapsed * 0.5) * 0.1;
      rings[0].rotation.z += dt * 0.18;
      rings[1].rotation.z -= dt * 0.14;
    } else if (reduced) {
      assemblyGroup.rotation.set(0.08, -0.38, 0);
    }

    for (let i = 0; i < totalPackets; i++) {
      const d = packetData[i];
      if (!reduced && !isPaused && dt > 0) {
        d.progress += dt * d.speed;
        if (d.progress > 1) d.progress -= 1;
      }
      const t = reduced ? 0.88 : d.progress;
      const curve = curves[d.stream];
      curve.getPointAt(t, posVec);
      curve.getTangentAt(t, tanVec);
      dummy.position.copy(posVec);
      dummy.lookAt(posVec.clone().add(tanVec));
      const scale = reduced ? 0.9 : Math.sin(t * Math.PI) * 1.15;
      dummy.scale.set(scale, scale, scale);
      dummy.updateMatrix();
      packets.setMatrixAt(i, dummy.matrix);
    }
    packets.instanceMatrix.needsUpdate = true;

    const targetCamX = reduced || isPaused ? 0 : pointerX * 0.4;
    const targetCamY = (reduced || isPaused ? 0.2 : 0.25 + pointerY * 0.25);
    camera.position.x += (targetCamX - camera.position.x) * 0.08;
    camera.position.y += (targetCamY - camera.position.y) * 0.08;
    camera.lookAt(0, 0, 0);

    renderer.render(scene, camera);
  }

  function loop() {
    if (!isVisible || document.hidden || REDUCED_MOTION_QUERY.matches || isPaused || contextLost) {
      rafId = null;
      return;
    }
    const dt = Math.min(clock.getDelta(), 0.05);
    renderFrame(dt);
    rafId = requestAnimationFrame(loop);
  }

  function start() {
    if (REDUCED_MOTION_QUERY.matches || isPaused) {
      renderFrame(0);
      return;
    }
    if (!rafId && isVisible && !document.hidden && !contextLost) {
      clock.getDelta();
      rafId = requestAnimationFrame(loop);
    }
  }

  function stop() {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
  }

  if (pauseBtn) {
    pauseBtn.addEventListener('click', () => {
      isPaused = !isPaused;
      pauseBtn.setAttribute('aria-pressed', String(isPaused));
      pauseBtn.textContent = isPaused ? 'Play' : 'Pause';
      if (isPaused) {
        stop();
        renderFrame(0);
      } else {
        start();
      }
    });
  }

  container.addEventListener('pointermove', (e) => {
    const rect = container.getBoundingClientRect();
    pointerX = ((e.clientX - rect.left) / rect.width) * 2 - 1;
    pointerY = -(((e.clientY - rect.top) / rect.height) * 2 - 1);
  }, { passive: true });

  canvas.addEventListener('webglcontextlost', (e) => {
    e.preventDefault();
    contextLost = true;
    stop();
    onContextLost();
  });

  canvas.addEventListener('webglcontextrestored', () => {
    contextLost = false;
    start();
  });

  const visObserver = new IntersectionObserver((entries) => {
    isVisible = entries[0].isIntersecting;
    if (isVisible) start();
    else stop();
  }, { threshold: 0.05 });
  visObserver.observe(container);

  const resizeObserver = new ResizeObserver(() => {
    resize();
  });
  resizeObserver.observe(container);

  resize();
  start();

  return { updateTheme, start, stop, resize };
}

function createAccentWidget(THREE, slot) {
  const type = slot.getAttribute('data-accent');
  const canvas = document.createElement('canvas');
  canvas.className = 'section-accent-canvas';
  canvas.setAttribute('aria-hidden', 'true');
  slot.appendChild(canvas);

  let renderer;
  try {
    renderer = new THREE.WebGLRenderer({
      canvas,
      alpha: true,
      antialias: !IS_MOBILE(),
      powerPreference: 'low-power'
    });
  } catch (e) {
    canvas.remove();
    return null;
  }

  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(38, 1, 0.1, 30);
  camera.position.set(0, 0, 4.2);

  const colors = getThemeColors();
  const ambient = new THREE.AmbientLight(0xffffff, 0.9);
  scene.add(ambient);

  const keyLight = new THREE.DirectionalLight(colors.cyan, 2.0);
  keyLight.position.set(3, 4, 4);
  scene.add(keyLight);

  let geo;
  if (type === 'icosahedron') {
    geo = new THREE.IcosahedronGeometry(1.05, 0);
  } else if (type === 'torus') {
    geo = new THREE.TorusGeometry(0.82, 0.28, 16, 40);
  } else {
    geo = new THREE.BoxGeometry(1.28, 1.28, 1.28, 2, 2, 2);
  }

  const glassMat = new THREE.MeshPhysicalMaterial({
    color: colors.cyan,
    emissive: colors.teal,
    emissiveIntensity: 0.2,
    roughness: 0.18,
    metalness: 0.15,
    transparent: true,
    opacity: colors.glassOpacity,
    side: THREE.DoubleSide
  });
  const mesh = new THREE.Mesh(geo, glassMat);
  scene.add(mesh);

  const wireMat = new THREE.LineBasicMaterial({
    color: colors.cyan,
    transparent: true,
    opacity: colors.wireOpacity
  });
  const wire = new THREE.LineSegments(new THREE.EdgesGeometry(geo, 15), wireMat);
  wire.scale.setScalar(1.02);
  mesh.add(wire);

  let isVisible = false;
  let rafId = null;
  let contextLost = false;
  const clock = new THREE.Clock();

  function resize() {
    const rect = slot.getBoundingClientRect();
    const w = Math.max(rect.width, 80);
    const h = Math.max(rect.height, 80);
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    renderFrame(0);
  }

  function updateTheme() {
    const c = getThemeColors();
    keyLight.color.setHex(c.cyan);
    glassMat.color.setHex(c.cyan);
    glassMat.emissive.setHex(c.teal);
    glassMat.opacity = c.glassOpacity;
    wireMat.color.setHex(c.cyan);
    wireMat.opacity = c.wireOpacity;
    renderFrame(0);
  }

  function renderFrame(dt) {
    if (contextLost) return;
    if (!REDUCED_MOTION_QUERY.matches && dt > 0) {
      mesh.rotation.x += dt * 0.35;
      mesh.rotation.y += dt * 0.5;
    } else if (REDUCED_MOTION_QUERY.matches) {
      mesh.rotation.set(0.45, 0.65, 0);
    }
    renderer.render(scene, camera);
  }

  function loop() {
    if (!isVisible || document.hidden || REDUCED_MOTION_QUERY.matches || contextLost) {
      rafId = null;
      return;
    }
    const dt = Math.min(clock.getDelta(), 0.05);
    renderFrame(dt);
    rafId = requestAnimationFrame(loop);
  }

  function start() {
    if (REDUCED_MOTION_QUERY.matches) {
      renderFrame(0);
      return;
    }
    if (!rafId && isVisible && !document.hidden && !contextLost) {
      clock.getDelta();
      rafId = requestAnimationFrame(loop);
    }
  }

  function stop() {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
  }

  canvas.addEventListener('webglcontextlost', (e) => {
    e.preventDefault();
    contextLost = true;
    stop();
  });

  canvas.addEventListener('webglcontextrestored', () => {
    contextLost = false;
    start();
  });

  const observer = new IntersectionObserver((entries) => {
    isVisible = entries[0].isIntersecting;
    if (isVisible) start();
    else stop();
  }, { threshold: 0.05 });
  observer.observe(slot);

  const resizeObserver = new ResizeObserver(() => {
    resize();
  });
  resizeObserver.observe(slot);

  resize();

  return { updateTheme, start, stop, resize };
}

async function initThreeScenes() {
  if (!hasWebGLSupport()) return;

  let THREE;
  try {
    THREE = await import('../vendor/three.module.min.js');
  } catch (e) {
    return;
  }

  const heroWrap = document.getElementById('hero-three-wrap');
  const pauseBtn = document.getElementById('hero-three-pause');
  const viewButtons = document.querySelectorAll('[data-hero-view]');
  const threePane = document.getElementById('hero-view-3d');
  const simPane = document.getElementById('hero-view-sim');
  const viewSwitch = document.querySelector('.hero-view-switch');

  function fallbackToSim() {
    if (threePane && simPane) {
      threePane.hidden = true;
      simPane.hidden = false;
      viewButtons.forEach((btn) => {
        const isSim = btn.getAttribute('data-hero-view') === 'sim';
        btn.classList.toggle('is-active', isSim);
        btn.setAttribute('aria-pressed', String(isSim));
        if (!isSim) btn.hidden = true;
      });
    }
  }

  const heroCtrl = heroWrap ? createHeroScene(THREE, heroWrap, pauseBtn, fallbackToSim) : null;
  if (heroCtrl && threePane && simPane) {
    threePane.hidden = false;
    simPane.hidden = true;
    if (viewSwitch) viewSwitch.hidden = false;
    viewButtons.forEach((btn) => {
      const is3D = btn.getAttribute('data-hero-view') === '3d';
      btn.classList.toggle('is-active', is3D);
      btn.setAttribute('aria-pressed', String(is3D));
    });
    heroCtrl.resize();
  }

  const accentSlots = document.querySelectorAll('.section-accent-slot[data-accent]');
  const accentCtrls = Array.from(accentSlots)
    .map((slot) => createAccentWidget(THREE, slot))
    .filter(Boolean);

  viewButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const target = btn.getAttribute('data-hero-view');
      const show3D = target === '3d';
      if (threePane) threePane.hidden = !show3D;
      if (simPane) simPane.hidden = show3D;
      viewButtons.forEach((b) => {
        const active = b.getAttribute('data-hero-view') === target;
        b.classList.toggle('is-active', active);
        b.setAttribute('aria-pressed', String(active));
      });
      if (show3D && heroCtrl) {
        heroCtrl.resize();
        heroCtrl.start();
      } else if (heroCtrl) {
        heroCtrl.stop();
      }
    });
  });

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      heroCtrl?.stop();
      accentCtrls.forEach((c) => c.stop());
    } else {
      if (!threePane?.hidden) heroCtrl?.start();
      accentCtrls.forEach((c) => c.start());
    }
  });

  REDUCED_MOTION_QUERY.addEventListener('change', () => {
    if (REDUCED_MOTION_QUERY.matches) {
      heroCtrl?.stop();
      accentCtrls.forEach((c) => c.stop());
    }
    if (!threePane?.hidden) heroCtrl?.start();
    accentCtrls.forEach((c) => c.start());
  });

  const themeObserver = new MutationObserver(() => {
    heroCtrl?.updateTheme();
    accentCtrls.forEach((c) => c.updateTheme());
  });
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['data-theme']
  });
}

function scheduleInit() {
  requestAnimationFrame(() => {
    setTimeout(initThreeScenes, 0);
  });
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', scheduleInit);
} else {
  scheduleInit();
}
