/**
 * ⭐ **3D 模型场景**（`model` 档，2026-12-19，issue #1616）—— `ModelView.svelte` 的脏活全在这里。
 *
 * ## 为什么用 three.js（不借 `<model-viewer>`）
 *
 * 煊 2026-12-19 问：「网格线 / 坐标轴 / 导航 / 缩放 / 光照 / 环境 —— 是不是要求太高？
 * 有没有开源 viewer 包可以借？」
 *
 * 答案是 **three.js 本身就是那个开源 viewer 包**，上面这些全是它自带的零件：
 *
 * | 需求 | 零件 | 来源 |
 * |---|---|---|
 * | 网格线 | `GridHelper` | three 核心 |
 * | 坐标轴 | `AxesHelper`（红 X / 绿 Y / 蓝 Z） | three 核心 |
 * | 旋转 / 平移 / 缩放 | `OrbitControls`（左键转、右键平移、滚轮缩放、方向键平移） | `three/addons/controls` |
 * | 环境光 / 反射（IBL） | `RoomEnvironment` + `PMREMGenerator`（**程序化生成，不落 HDR 文件**） | `three/addons/environments` |
 * | 方向光 | `HemisphereLight` + `DirectionalLight` | three 核心 |
 *
 * ⚠️ **不用 Google 的 `<model-viewer>`**：它自带 shadow DOM + 为商品页设计的样式，
 * 右栏那六百来像素的小容器不好掰；而且它内部也是 three，等于多套一层壳。
 *
 * ## 解码器（Draco / KTX2 / Meshopt）
 *
 * 现实里的 `.glb` 常被压缩过：Draco（几何）、KTX2/Basis（贴图）、Meshopt（几何）。
 * three 的对应 loader 要额外的 wasm/js 解码器 —— **不用我们配路径**：
 * 实测 three 0.187 的 `DRACOLoader` / `KTX2Loader` 把默认解码器 URL 写成了
 * `new URL('../libs/…', import.meta.url)`，Vite 会把它们当资源依赖打包
 * （`dist/assets/` 里能看到 `draco_decoder-*.wasm` / `basis_transcoder-*.js`）。
 *
 * ⚠️ 所以**不要**再 `setDecoderPath` / `setTranscoderPath` 指到 `public/…`：
 * 那会绕过这套打包（改成运行时相对 HTTP 路径），还得多囤一份解码器文件。
 * （最初照 pdf.js 的 cmaps 写了 `sync-three-assets.mjs`；装上 three 0.187 后
 *  实测它自带 URL 解析 ⇒ 删了。）
 *
 * Meshopt 是 import 进来的 wasm 模块（自带 base64），不用额外文件。
 *
 * ## 口径：只有 `.glb`
 *
 * 单文件容器（JSON + BIN 在一个 buffer 里）。`.gltf` 是 JSON + 外部 `.bin` / 贴图，
 * 我们只拿得到被 show 的那一份文件的字节 —— 相对 URI 拉不到，所以 `.gltf` 不进这张表。
 */

import * as THREE from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { DRACOLoader } from "three/addons/loaders/DRACOLoader.js";
import { KTX2Loader } from "three/addons/loaders/KTX2Loader.js";
import { MeshoptDecoder } from "three/addons/libs/meshopt_decoder.module.js";
import { t } from "$lib/i18n/index.svelte";

/** 挂好之后的把手：`ModelView` 的操作按钮 / 卸载都走它。 */
export type ModelScene = {
  setGrid(on: boolean): void;
  setAxes(on: boolean): void;
  resetView(): void;
  dispose(): void;
};

/**
 * 读一个 CSS token 的**算出来的**颜色。
 *
 * ⚠️ `getComputedStyle(host).getPropertyValue("--x")` 返回的是**声明值原文**
 * （`light-dark(#b8b8c2, #3a3a45)`），不是算好的颜色 —— 直接喂给 `THREE.Color`
 * 会解析失败退回白色（实测：深色下网格白得刺眼）。
 * 拿一个不可见的探针元素让浏览器自己把 `var(--x)` 算成 `rgb(...)`。
 */
function tokenColor(host: HTMLElement, name: string, fallback: string): THREE.Color {
  const probe = document.createElement("span");
  probe.style.display = "none";
  probe.style.color = `var(${name})`;
  host.appendChild(probe);
  const resolved = getComputedStyle(probe).color;
  probe.remove();
  try {
    return new THREE.Color(resolved || fallback);
  } catch {
    return new THREE.Color(fallback);
  }
}

/** 好算的网格边长：约 `4 * 半径`，向上取到 1/2/5×10^n 这类整数。 */
function niceGridSize(radius: number): number {
  const raw = Math.max(radius * 4, 1e-3);
  const pow = Math.pow(10, Math.floor(Math.log10(raw)));
  return Math.ceil(raw / pow) * pow;
}

/** 把一棵子树里的 geometry / material / texture 都放掉（不 dispose 就是显存泄漏）。 */
function disposeObject(root: THREE.Object3D): void {
  root.traverse((obj) => {
    const mesh = obj as THREE.Mesh;
    if (mesh.geometry) mesh.geometry.dispose();
    const mats = Array.isArray(mesh.material)
      ? mesh.material
      : mesh.material
        ? [mesh.material]
        : [];
    for (const m of mats) {
      for (const v of Object.values(m)) {
        if (v && (v as THREE.Texture).isTexture) (v as THREE.Texture).dispose();
      }
      m.dispose();
    }
  });
}

/**
 * 在 `host` 里挂一个 3D 场景并把 `bytes`（GLB）渲染出来。
 *
 * 失败会 **throw**（空模型 / 不是 glb / WebGL 起不来）—— 调用方接住之后降级成
 * `UnsupportedView`（跟 docx 的失败同一条路），不白屏、不静默。
 */
export async function mountModelScene(host: HTMLElement, bytes: ArrayBuffer): Promise<ModelScene> {
  let renderer: THREE.WebGLRenderer;
  try {
    renderer = new THREE.WebGLRenderer({
      antialias: true,
      alpha: true,
      powerPreference: "high-performance",
    });
  } catch {
    throw new Error(t().modelViewer.webglFailed);
  }

  const canvas = renderer.domElement;
  canvas.tabIndex = 0;
  canvas.style.display = "block";
  canvas.style.width = "100%";
  canvas.style.height = "100%";
  host.appendChild(canvas);

  const width = Math.max(host.clientWidth, 1);
  const height = Math.max(host.clientHeight, 1);
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  renderer.setSize(width, height, false);
  renderer.toneMapping = THREE.NeutralToneMapping;

  const scene = new THREE.Scene();
  // 透明底 —— 容器底色由 CSS token 给（跟浅色 / 深色主题一起变）
  scene.background = null;

  /**
   * ⭐ 环境光（IBL）：`RoomEnvironment` 是一间程序化的「摄影棚」——
   * 不读任何 HDR 文件，PMREM 一次烘成环境贴图。
   *
   * 为什么不用裸 AmbientLight：均匀环境光会把明暗差糊平（见 threejs-lighting），
   * 而 IBL 是**有方向的**（顶亮、侧暗、地面反射），PBR 金属 / 粗糙面才立得起来。
   */
  const pmrem = new THREE.PMREMGenerator(renderer);
  const envRT = pmrem.fromScene(new RoomEnvironment(), 0.04);
  scene.environment = envRT.texture;
  pmrem.dispose();

  // 方向光 + 半球光：给不吃 IBL 的老材质（Lambert / Phong）垫底，顺手加一点主光投影感
  const hemi = new THREE.HemisphereLight(0xffffff, 0x444444, 0.6);
  scene.add(hemi);
  const key = new THREE.DirectionalLight(0xffffff, 1.6);
  key.position.set(3, 5, 4);
  scene.add(key);

  // ── 加载 GLB ──────────────────────────────────────────────
  // 解码器走 three 自带的默认 URL（见文件头）—— 不设 setDecoderPath / setTranscoderPath
  const loader = new GLTFLoader();
  const draco = new DRACOLoader();
  loader.setDRACOLoader(draco);
  const ktx2 = new KTX2Loader();
  ktx2.detectSupport(renderer);
  loader.setKTX2Loader(ktx2);
  loader.setMeshoptDecoder(MeshoptDecoder);

  let gltf;
  try {
    gltf = await loader.parseAsync(bytes, "");
  } catch (e) {
    // 失败也要把刚建起来的 GPU 侧资源收干净，再原样抛给调用方
    draco.dispose();
    ktx2.dispose();
    envRT.dispose();
    renderer.dispose();
    canvas.remove();
    throw e;
  }
  draco.dispose();
  ktx2.dispose();

  const root = gltf.scene;
  let meshCount = 0;
  root.traverse((o) => {
    if ((o as THREE.Mesh).isMesh) meshCount++;
  });
  if (meshCount === 0) {
    disposeObject(root);
    envRT.dispose();
    renderer.dispose();
    canvas.remove();
    throw new Error(t().modelViewer.noMesh);
  }
  scene.add(root);

  // ── 包围盒 → 相机 / 网格 / 控制器的尺度 ─────────────────────
  const box = new THREE.Box3().setFromObject(root);
  const size = box.getSize(new THREE.Vector3());
  const center = box.getCenter(new THREE.Vector3());
  const radius = Math.max(size.length() / 2, 1e-3);

  const fov = 40;
  const camera = new THREE.PerspectiveCamera(fov, width / height, radius / 200, radius * 200);
  /** 默认视角方向：右前上方 3/4 视角（能同时看到顶面和两个侧面）。 */
  const viewDir = new THREE.Vector3(1, 0.7, 1.3).normalize();

  /** 把整颗包围球装进视口需要的距离（横向 / 纵向 fov 取小的那个）。 */
  function fitDistance(): number {
    const vFov = THREE.MathUtils.degToRad(fov);
    const hFov = 2 * Math.atan(Math.tan(vFov / 2) * camera.aspect);
    const half = Math.min(vFov, hFov) / 2;
    return (radius / Math.sin(half)) * 1.12;
  }

  const controls = new OrbitControls(camera, canvas);
  controls.enableDamping = true;
  controls.dampingFactor = 0.08;
  controls.screenSpacePanning = true;
  controls.minDistance = radius * 0.05;
  controls.maxDistance = radius * 50;
  // 方向键平移交给 OrbitControls（它自己的 keydown 监听挂在 canvas 上）
  controls.listenToKeyEvents(canvas);

  /** 有东西变了、下一帧要重画（on-demand 渲染，见下方循环）。 */
  let dirty = true;

  function resetView(): void {
    camera.position.copy(center).addScaledVector(viewDir, fitDistance());
    controls.target.copy(center);
    controls.update();
    dirty = true;
  }
  resetView();

  // ── 网格 / 坐标轴 ─────────────────────────────────────────
  let gridOn = false;
  let axesOn = false;
  let grid: THREE.GridHelper | null = null;
  let axes: THREE.AxesHelper | null = null;

  function killGrid(): void {
    if (!grid) return;
    scene.remove(grid);
    grid.geometry.dispose();
    (grid.material as THREE.Material).dispose();
    grid = null;
  }
  function killAxes(): void {
    if (!axes) return;
    scene.remove(axes);
    axes.geometry.dispose();
    (axes.material as THREE.Material).dispose();
    axes = null;
  }

  /**
   * 网格：尺寸随模型尺度走（大模型不铺一张米粒大的网、小模型不铺一张天那么大的）。
   * 高度放在 `box.min.y`（模型脚下），x/z 对齐模型中心。
   */
  function buildGrid(): void {
    const gSize = niceGridSize(radius);
    const gridColor = tokenColor(host, "--border-hi", "#3a3a45");
    const centerColor = tokenColor(host, "--text-4", "#6b6b75");
    grid = new THREE.GridHelper(gSize, 20, centerColor, gridColor);
    grid.position.set(center.x, box.min.y, center.z);
    scene.add(grid);
  }

  /** 坐标轴：放在世界原点（模型自己的原点），长度按模型尺度给。 */
  function buildAxes(): void {
    axes = new THREE.AxesHelper(radius * 1.2);
    scene.add(axes);
  }

  function setGrid(on: boolean): void {
    gridOn = on;
    killGrid();
    if (on) buildGrid();
    dirty = true;
  }
  function setAxes(on: boolean): void {
    axesOn = on;
    killAxes();
    if (on) buildAxes();
    dirty = true;
  }

  // 主题切换 ⇒ 网格颜色跟着换（重建 helper；坐标轴是固定 RGB 不跟主题）
  const themeMo = new MutationObserver(() => {
    if (!gridOn) return;
    killGrid();
    buildGrid();
    dirty = true;
  });
  themeMo.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme", "class", "style"],
  });

  // ── 键盘：W/S 前进后退 · A/D 左右 · Q/E 上下（方向键由 OrbitControls 管）──
  function panBy(dx: number, dy: number): void {
    camera.updateMatrix();
    const right = new THREE.Vector3().setFromMatrixColumn(camera.matrix, 0);
    const up = new THREE.Vector3().setFromMatrixColumn(camera.matrix, 1);
    const off = right.multiplyScalar(dx).add(up.multiplyScalar(dy));
    camera.position.add(off);
    controls.target.add(off);
  }

  function dollyBy(factor: number): void {
    const dir = camera.position.clone().sub(controls.target);
    const d = THREE.MathUtils.clamp(
      dir.length() * factor,
      controls.minDistance,
      controls.maxDistance,
    );
    dir.setLength(d);
    camera.position.copy(controls.target).add(dir);
  }

  function onKeyDown(e: KeyboardEvent): void {
    // 不抢修饰键组合（Ctrl+C 之类）
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key.toLowerCase();
    const step = camera.position.distanceTo(controls.target) * 0.08;
    let handled = true;
    switch (k) {
      case "w": // 前进（推近）
        dollyBy(0.88);
        break;
      case "s": // 后退（拉远）
        dollyBy(1 / 0.88);
        break;
      case "a":
        panBy(-step, 0);
        break;
      case "d":
        panBy(step, 0);
        break;
      case "q":
        panBy(0, -step);
        break;
      case "e":
        panBy(0, step);
        break;
      default:
        handled = false;
    }
    if (handled) {
      e.preventDefault();
      dirty = true;
    }
  }
  canvas.addEventListener("keydown", onKeyDown);

  /** 双击复位（不做动画 —— 一次性跳回去，想看哪儿再拖）。 */
  function onDblClick(): void {
    resetView();
  }
  canvas.addEventListener("dblclick", onDblClick);

  // ── 改尺寸 ────────────────────────────────────────────────
  function resize(): void {
    const w = host.clientWidth;
    const h = host.clientHeight;
    if (w < 1 || h < 1) return;
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    dirty = true;
  }
  const ro = new ResizeObserver(resize);
  ro.observe(host);

  // ── 渲染循环：只在有变化时真画（控件在拖 / 阻尼在衰减 / 改了设置）──
  let disposed = false;
  let raf = 0;
  function loop(): void {
    if (disposed) return;
    raf = requestAnimationFrame(loop);
    const moved = controls.update();
    if (moved || dirty) {
      dirty = false;
      renderer.render(scene, camera);
    }
  }
  raf = requestAnimationFrame(loop);

  function dispose(): void {
    if (disposed) return;
    disposed = true;
    cancelAnimationFrame(raf);
    ro.disconnect();
    themeMo.disconnect();
    canvas.removeEventListener("keydown", onKeyDown);
    canvas.removeEventListener("dblclick", onDblClick);
    controls.stopListenToKeyEvents();
    controls.dispose();
    killGrid();
    killAxes();
    disposeObject(root);
    envRT.dispose();
    renderer.dispose();
    canvas.remove();
  }

  return {
    setGrid,
    setAxes,
    resetView,
    dispose,
  };
}
