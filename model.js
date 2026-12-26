/**
 * 3D Workbench Model — Deep Screen
 * A machined dark-slate & brushed-brass persistent process supervisor console:
 * an angled PTY terminal display with status LEDs and live log bars, surmounted
 * by a hovering 3D Dynamic Execution Graph (DAG) with animated signal pulses
 * traversing on_success / on_failure continuations and a rotating policy-broker ring.
 */
export default function createModel(THREE, opts = {}) {
  const accent = opts.accent ?? 0x38bdf8;
  const group = new THREE.Group();
  group.name = 'DeepScreenModel';

  const chassisMat = new THREE.MeshStandardMaterial({
    color: 0x0f172a,
    metalness: 0.64,
    roughness: 0.34,
  });
  const panelMat = new THREE.MeshStandardMaterial({
    color: 0x1e293b,
    metalness: 0.52,
    roughness: 0.38,
  });
  const brassMat = new THREE.MeshStandardMaterial({
    color: 0xdca84e,
    metalness: 0.85,
    roughness: 0.22,
  });
  const screenMat = new THREE.MeshStandardMaterial({
    color: 0x07101d,
    emissive: accent,
    emissiveIntensity: 0.16,
    metalness: 0.18,
    roughness: 0.14,
  });
  const steelMat = new THREE.MeshStandardMaterial({
    color: 0x94a3b8,
    metalness: 0.78,
    roughness: 0.26,
  });

  // Rugged supervisor base plinth resting flush on y = 0
  const base = new THREE.Mesh(new THREE.BoxGeometry(1.06, 0.1, 0.78), chassisMat);
  base.position.set(0, 0.05, 0);
  group.add(base);

  const lowerTrim = new THREE.Mesh(new THREE.BoxGeometry(1.1, 0.028, 0.82), brassMat);
  lowerTrim.position.set(0, 0.016, 0);
  group.add(lowerTrim);

  // Angled PTY terminal console body
  const consoleGroup = new THREE.Group();
  consoleGroup.position.set(0, 0.34, 0.04);
  consoleGroup.rotation.x = -0.18;
  group.add(consoleGroup);

  const housing = new THREE.Mesh(new THREE.BoxGeometry(0.96, 0.48, 0.44), panelMat);
  consoleGroup.add(housing);

  // Brass bezel framing the terminal face
  const bezel = new THREE.Mesh(new THREE.BoxGeometry(0.9, 0.42, 0.04), brassMat);
  bezel.position.set(0, 0, 0.215);
  consoleGroup.add(bezel);

  // Recessed glowing PTY screen
  const screen = new THREE.Mesh(new THREE.BoxGeometry(0.84, 0.36, 0.045), screenMat);
  screen.position.set(0, 0, 0.22);
  consoleGroup.add(screen);

  // Top window-chrome divider bar on screen
  const chromeBar = new THREE.Mesh(
    new THREE.BoxGeometry(0.82, 0.012, 0.01),
    new THREE.MeshStandardMaterial({ color: 0x334155, roughness: 0.4, metalness: 0.4 })
  );
  chromeBar.position.set(0, 0.11, 0.246);
  consoleGroup.add(chromeBar);

  // Three status LEDs (rose, amber, emerald) matching logo.svg
  const ledColors = [0xf87171, 0xfbbf24, 0x34d399];
  const leds = ledColors.map((color, idx) => {
    const mat = new THREE.MeshStandardMaterial({
      color,
      emissive: color,
      emissiveIntensity: 0.85,
      roughness: 0.2,
    });
    const led = new THREE.Mesh(new THREE.SphereGeometry(0.019, 12, 12), mat);
    led.position.set(-0.33 + idx * 0.068, 0.145, 0.246);
    consoleGroup.add(led);
    return mat;
  });

  // Terminal prompt & animated log output bars on the screen
  const logBarMat = new THREE.MeshStandardMaterial({
    color: 0xe0f2fe,
    emissive: accent,
    emissiveIntensity: 0.82,
    roughness: 0.2,
  });
  const okBarMat = new THREE.MeshStandardMaterial({
    color: 0x34d399,
    emissive: 0x10b981,
    emissiveIntensity: 0.78,
    roughness: 0.2,
  });
  const logSpecs = [
    { x: -0.14, y: 0.055, w: 0.44, mat: logBarMat },
    { x: -0.19, y: 0.0, w: 0.34, mat: okBarMat },
    { x: -0.1, y: -0.055, w: 0.52, mat: logBarMat },
    { x: -0.22, y: -0.115, w: 0.26, mat: okBarMat },
  ];
  const logBars = logSpecs.map((spec) => {
    const bar = new THREE.Mesh(new THREE.BoxGeometry(spec.w, 0.022, 0.012), spec.mat);
    bar.position.set(spec.x, spec.y, 0.246);
    consoleGroup.add(bar);
    return bar;
  });

  // Blinking terminal cursor block at bottom-left
  const cursorMat = new THREE.MeshStandardMaterial({
    color: accent,
    emissive: accent,
    emissiveIntensity: 1.0,
    roughness: 0.15,
  });
  const cursor = new THREE.Mesh(new THREE.BoxGeometry(0.032, 0.036, 0.014), cursorMat);
  cursor.position.set(0.02, -0.115, 0.248);
  consoleGroup.add(cursor);

  // Side support pylons rising from console to frame the floating DAG
  for (const side of [-1, 1]) {
    const pylon = new THREE.Mesh(new THREE.CylinderGeometry(0.018, 0.024, 0.28, 10), steelMat);
    pylon.position.set(side * 0.38, 0.62, -0.02);
    group.add(pylon);

    const cap = new THREE.Mesh(new THREE.SphereGeometry(0.028, 12, 12), brassMat);
    cap.position.set(side * 0.38, 0.76, -0.02);
    group.add(cap);
  }

  // Hovering 3D Dynamic Execution Graph (DAG) above the supervisor console
  const dagGroup = new THREE.Group();
  dagGroup.position.set(0, 0.84, -0.02);
  group.add(dagGroup);

  // Policy / Authorization Broker brass halo ring encircling the DAG
  const policyRing = new THREE.Mesh(new THREE.TorusGeometry(0.42, 0.013, 10, 44), brassMat);
  policyRing.rotation.x = Math.PI * 0.44;
  dagGroup.add(policyRing);

  // Four DAG nodes matching logo.svg: root (sky), on_success (emerald), on_failure/HITL (amber), settled (violet)
  const nodeDefs = [
    { pos: new THREE.Vector3(-0.3, 0.0, 0.05), color: accent, radius: 0.068 },
    { pos: new THREE.Vector3(0.02, 0.13, -0.04), color: 0x34d399, radius: 0.062 },
    { pos: new THREE.Vector3(0.02, -0.12, 0.08), color: 0xf59e0b, radius: 0.062 },
    { pos: new THREE.Vector3(0.32, 0.01, -0.02), color: 0xa78bfa, radius: 0.058 },
  ];

  const dagNodes = nodeDefs.map((def) => {
    const mat = new THREE.MeshStandardMaterial({
      color: def.color,
      emissive: def.color,
      emissiveIntensity: 0.68,
      metalness: 0.28,
      roughness: 0.2,
    });
    const mesh = new THREE.Mesh(new THREE.OctahedronGeometry(def.radius, 1), mat);
    mesh.position.copy(def.pos);
    dagGroup.add(mesh);
    return { mesh, mat };
  });

  // Directed DAG continuation edges with traveling signal pulses
  const edgeDefs = [
    { from: 0, to: 1, color: 0x34d399 }, // on_success
    { from: 0, to: 2, color: 0xf59e0b }, // on_failure / HITL
    { from: 1, to: 3, color: 0x94a3b8 }, // on_settled
    { from: 2, to: 3, color: 0x94a3b8 }, // on_settled
  ];

  const pulses = edgeDefs.map((edge, idx) => {
    const start = nodeDefs[edge.from].pos;
    const end = nodeDefs[edge.to].pos;
    const dir = new THREE.Vector3().subVectors(end, start);
    const len = dir.length();

    const edgeMat = new THREE.MeshStandardMaterial({
      color: edge.color,
      emissive: edge.color,
      emissiveIntensity: 0.32,
      metalness: 0.55,
      roughness: 0.28,
    });
    const tube = new THREE.Mesh(new THREE.CylinderGeometry(0.011, 0.011, len, 8), edgeMat);
    tube.position.copy(start).addScaledVector(dir, 0.5);
    tube.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), dir.normalize());
    dagGroup.add(tube);

    const pulseMat = new THREE.MeshStandardMaterial({
      color: 0xffffff,
      emissive: edge.color,
      emissiveIntensity: 1.0,
      roughness: 0.15,
    });
    const pulse = new THREE.Mesh(new THREE.SphereGeometry(0.024, 10, 10), pulseMat);
    dagGroup.add(pulse);

    return { pulse, start, end, phase: idx * 0.28 };
  });

  return {
    group,
    animate(t, _dt, state = {}) {
      const speed = state.hovered || state.selected ? 1.85 : 0.75;

      // Gentle hover & sway of the execution DAG
      dagGroup.position.y = 0.84 + Math.sin(t * 1.7 * speed) * 0.028;
      dagGroup.rotation.y = Math.sin(t * 0.55 * speed) * 0.28;
      policyRing.rotation.z = t * 0.65 * speed;

      // Rotate & pulse DAG nodes
      for (let i = 0; i < dagNodes.length; i++) {
        dagNodes[i].mesh.rotation.y = t * (0.9 + i * 0.2) * speed;
        dagNodes[i].mat.emissiveIntensity = 0.52 + 0.28 * Math.sin(t * 2.4 * speed + i * 1.3);
      }

      // Signal pulses traveling along DAG edges
      for (const p of pulses) {
        const u = (t * 0.55 * speed + p.phase) % 1;
        p.pulse.position.lerpVectors(p.start, p.end, u);
      }

      // Live PTY log bar activity & blinking cursor
      for (let i = 0; i < logBars.length; i++) {
        logBars[i].scale.x = 0.72 + 0.28 * Math.sin(t * 2.2 * speed + i * 0.9);
      }
      cursorMat.emissiveIntensity = Math.sin(t * 5.0) > 0 ? 1.0 : 0.15;

      // Subtle LED heartbeat
      for (let i = 0; i < leds.length; i++) {
        leds[i].emissiveIntensity = 0.55 + 0.35 * Math.sin(t * 2.0 + i * 1.4);
      }
    },
  };
}
