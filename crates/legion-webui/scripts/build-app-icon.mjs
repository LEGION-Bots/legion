#!/usr/bin/env node
/**
 * 应用图标构建 —— 从**矢量源**生成 Tauri 全套位图产物。
 *
 *     node scripts/build-app-icon.mjs            # 生成（覆盖 src-tauri/icons）
 *     npm run app-icon:build
 *
 *     node scripts/build-app-icon.mjs --check    # 只比对，不改任何文件
 *     npm run app-icon:check
 *
 * ⚠️ 为什么叫 `app-icon` 而不叫 `icon`：仓库里已经有 `check:icons`
 *    （查的是 UI 里「emoji 当图标 / 手写 svg」的纪律），两者完全两回事。
 *    名字挨得太近迟早有人搞错，所以刻意拉开。
 *
 * ══════════════════════════════════════════════════════════════
 * ⭐ 单一事实源：`src-tauri/icons/legion-icon.svg`
 * ══════════════════════════════════════════════════════════════
 *
 * 这个脚本只负责**把 SVG 摊成各平台要的位图**。图标长什么样，只由那个 SVG
 * 决定 —— `src-tauri/icons/` 下的 `.png` / `.ico` / `.icns` **全是产物**，
 * 手改它们会在下次生成时被覆盖。
 *
 * ## 为什么走 `tauri icon`（而不是自己拿 canvas 光栅化）
 *
 * 它是 Tauri 官方的图标生成器：一份输入摊出 iOS / Android / Appx / ICNS /
 * ICO 全套，**尺寸清单和容器格式跟着 Tauri 自己的打包逻辑走**。自己拼
 * （比如手写 ICNS 容器）能跑，但那等于把「Tauri 认为一个 macOS 图标该有
 * 哪些尺寸」复制成一份会漂的副本。
 *
 * 而且它接受 **SVG 输入**（`resvg` 光栅化）—— 这一点是关键：小月当年导出
 * 的位图最高只到 512，而 macOS 的 `ic10` 要 1024，放大必糊。SVG 可以干净地
 * 出任意尺寸。
 *
 * ## 两个必须在这里处理的副作用
 *
 * 1. **它会顺手生成 `android/` 和 `ios/` 两个目录**（各十来个文件）。桌面
 *    项目不需要，白占仓库体积、还会让 `git status` 变脏 ⇒ 生成完删掉。
 * 2. **它不删旧文件**，只覆盖同名。所以「产物清单」必须由本脚本断言，
 *    否则哪天 Tauri 少生成一个 `Square150x150Logo.png`，打包才会在
 *    Windows Store 那边炸 —— 那时候没人会想到是这次没报错的生成。
 *
 * ## `--check` 是干什么的
 *
 * 「产物和矢量源同步吗」。它把 SVG 生成到临时目录，逐文件字节比对，**不碰
 * 工作区** —— 所以可以挂在 CI 上（`git diff` 那套是在 CI 里改工作区，脏）。
 *
 * ⚠️ 但它**没有**挂进 CI，原因是：`@tauri-apps/cli` 的依赖范围是 `^2.x`，
 *    同一个小版本升级可能换掉 PNG 编码参数 ⇒ 字节变、图没变 ⇒ 假红。
 *    假红闸门的下场是被关掉。要挂的话得先把 cli 版本钉死。
 *
 * ## ⚠️ Windows 换完图标看不到变化？
 *
 * 是**图标缓存**，不是没生效：
 *   · 资源管理器 / 任务栏读的是 `%LocalAppData%\IconCache.db` 的缓存
 *   · 已固定到任务栏的快捷方式还存着旧图标（需要「取消固定 → 重新固定」）
 *   · 得**重新打包**才算数，`tauri dev` 的窗口图标取自 `bundle.icon` 第一项，
 *     也读缓存
 * 排障：`ie4uinit.exe -show` 刷新，或者干脆改一次 exe 文件名。
 */

import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { inflateSync } from "node:zlib";

const HERE = dirname(fileURLToPath(import.meta.url));
const WEBUI = dirname(HERE); // crates/legion-webui
const ICONS = join(WEBUI, "src-tauri", "icons");
const SOURCE = join(ICONS, "legion-icon.svg");
const TAURI_CLI = join(WEBUI, "node_modules", "@tauri-apps", "cli", "tauri.js");

const CHECK = process.argv.includes("--check");
const rel = (p) => relative(WEBUI, p).replace(/\\/g, "/");

/* ── 期望的产物清单 ──
 *
 * ⚠️ 这份清单是**断言**不是说明。`tauri icon` 升级后少生成一个文件时，
 *    这里会红 —— 而不是等到某次 Windows Store 打包才发现。
 */
const EXPECTED_PNG = {
  "32x32.png": 32,
  "64x64.png": 64,
  "128x128.png": 128,
  "128x128@2x.png": 256,
  icon: 512, // `icon.png`：Tauri 给 Linux 打包用的默认图标
  "StoreLogo.png": 50, // ↓ 以下 Appx（Windows Store）
  "Square30x30Logo.png": 30,
  "Square44x44Logo.png": 44,
  "Square71x71Logo.png": 71,
  "Square89x89Logo.png": 89,
  "Square107x107Logo.png": 107,
  "Square142x142Logo.png": 142,
  "Square150x150Logo.png": 150,
  "Square284x284Logo.png": 284,
  "Square310x310Logo.png": 310,
};

/** ICO 里必须有的分辨率（Windows 任务栏 24 / 标题栏 16 / 大图标 256） */
const EXPECTED_ICO = ["16x16", "24x24", "32x32", "48x48", "64x64", "256x256"];

/**
 * ICNS 里必须有的类型。
 *
 * `ic10` = 512@2x = **1024**，是 Retina 下 Dock 放大时的唯一来源。
 * 小月导出的位图最高 512 —— 这一档只有矢量源能给，所以不能拿她的 PNG 当输入。
 */
const EXPECTED_ICNS = ["ic07", "ic08", "ic09", "ic10", "ic11", "ic12", "ic13", "ic14"];

const ICNS_MEANING = {
  ic07: "128×128",
  ic08: "256×256",
  ic09: "512×512",
  ic10: "512×512@2x (1024)",
  ic11: "16×16@2x (32)",
  ic12: "32×32@2x (64)",
  ic13: "128×128@2x (256)",
  ic14: "256×256@2x (512)",
};

/* ══════════════════════════════════════════════════════════════
   前置检查
   ══════════════════════════════════════════════════════════════ */

if (!existsSync(SOURCE)) {
  console.error(`✗ 矢量源不存在：${rel(SOURCE)}`);
  console.error("  图标的一切从它来 —— 丢了它就只能从位图反推，那是条死路。");
  process.exit(1);
}
if (!existsSync(TAURI_CLI)) {
  console.error(`✗ 找不到 Tauri CLI：${rel(TAURI_CLI)}`);
  console.error("  先 npm ci。");
  process.exit(1);
}

const svgSize = statSync(SOURCE).size;
if (svgSize < 300) {
  console.error(`✗ 矢量源只有 ${svgSize} 字节，不像一个完整图标。`);
  process.exit(1);
}

/* ── SVG 预检 ──
 *
 * ⚠️ `tauri icon` 报的错是原生的 resvg 文本：
 *
 *     SVG data parsing failed cause comment at 2:3 contains '--'
 *
 * 第 2 章第 3 列是什么没人知道，而且它不说「你的注释里有两个减号」。
 * 这个坑真踩过 —— 注释里写了个 markdown 表格分隔行。
 * ⇒ 在这里提前拦，直接告诉人怎么改。
 */
const svgText = readFileSync(SOURCE, "utf8");
const badComment = [...svgText.matchAll(/<!--([\s\S]*?)-->/g)].find((m) => m[1].includes("--"));
if (badComment) {
  const body = badComment[1];
  const at = body.indexOf("--");
  const line = body.slice(Math.max(0, at - 40), at + 20).replace(/\s+/g, " ");
  console.error("✗ SVG 注释里有连续两个减号（XML 不允许，resvg 会直接拒绝解析）。");
  console.error(`  位置附近：…${line}…`);
  console.error("  常见来源：markdown 表格分隔行、分隔线、双连字符。换成列表或全角符号。");
  process.exit(1);
}
if (!/<svg[^>]*viewBox=/.test(svgText)) {
  console.error("✗ SVG 没有 viewBox —— 光栅化成不同尺寸会错位。");
  process.exit(1);
}

/* ══════════════════════════════════════════════════════════════
   macOS 的留白 —— 全脚本唯一一处「同一份源、两种渲染」
   ══════════════════════════════════════════════════════════════
 *
 * 2026-11-21 煊：「我们的 icon 在 macOS 上要大一圈」。实测确认了：
 *
 *     仓库里 icon.icns 的 ic10（1024）：内容占画布 **100.0%**，四边留白 0
 *     Apple HIG 的规定：              内容占画布 **80.5%**（1024 里 824 居中）
 *
 * ⇒ 同一个 Dock 里，别人家的图标是画在一个四周留空的画布上，我们的是满铺，
 *    视觉尺寸就大 1/0.805 ≈ **24%**。这不是像素密度问题，是画布留白问题。
 *
 * 为什么不能直接改 SVG 留白
 * --------------------------
 * 那个 SVG 同时供给 Windows（ico / png / Appx）和 Linux（icon.png）。
 * Windows 的图标（任务栏、资源管理器）本来就是满铺习惯，统一缩到 80%
 * 反而让它在 Windows 上显小。⇒ 留白只在**生成 macOS 那一份的时候**加。
 *
 * 为什么不是「手画一个带留白的 SVG 当第二份源」
 * ----------------------------------------------
 * 那就是两个源，改一处漏一处。这里是把**同一个 svgText** 包一层
 * `translate + scale` —— 输入还是那一个文件，缩进量是算出来的。
 *
 * ⚠️ 只能缩 `icon.icns`：Linux 的 `icon.png` / Windows 的 ico 保持满画布。
 */

/** Apple HIG：1024 画布上圆角体 824×824 居中 ⇒ 内容占画布 80.47% */
const MACOS_BODY_RATIO = 824 / 1024;

/** 允许的偏差（千分位误差 + 光栅化取整；实测两档都落在 ±0.3%） */
const MACOS_BODY_TOLERANCE = 0.01;

/**
 * 把矢量源整体缩进到 `MACOS_BODY_RATIO`，返回一份新的 SVG 文本。
 *
 * 做法是在根 `<svg>` 里面套一层 `<g transform="translate(m m) scale(k)">`：
 * viewBox 不变，所有坐标整体缩放并居中 —— 不需要解路径数据，也就不会
 * 因为重写浮点而让图变了样。
 */
function macosPaddedSvg() {
  const vb = /viewBox="0 0 ([\d.]+) ([\d.]+)"/.exec(svgText);
  const side = Number(vb?.[1]);
  if (!side) throw new Error("SVG 的 viewBox 不是 `0 0 N N`，没法算留白");
  const margin = (side * (1 - MACOS_BODY_RATIO)) / 2; // 512 基准 ⇒ 50
  return svgText
    .replace(/(<svg\b[^>]*>)/, `$1<g transform="translate(${margin} ${margin}) scale(${MACOS_BODY_RATIO})">`)
    .replace(/<\/svg>\s*$/, "</g></svg>\n");
}

/* ══════════════════════════════════════════════════════════════
   生成
   ══════════════════════════════════════════════════════════════ */

const OUT = CHECK ? mkdtempSync(join(tmpdir(), "legion-app-icon-")) : ICONS;

function runTauriIcon(svgPath, outDir) {
  execFileSync(process.execPath, [TAURI_CLI, "icon", svgPath, "-o", outDir], {
    cwd: WEBUI,
    stdio: ["ignore", "pipe", "pipe"],
    encoding: "utf8",
  });
}

console.log(`▶ 从 ${rel(SOURCE)} 生成${CHECK ? "（比对模式，不碰工作区）" : ""}…`);
try {
  runTauriIcon(SOURCE, OUT);

  /* ── macOS 那份：同一份源缩到 824/1024，重新生一遍，**只取 icon.icns** ── */
  const macDir = mkdtempSync(join(tmpdir(), "legion-app-icon-macos-"));
  try {
    const macSvg = join(macDir, "legion-icon-macos.svg");
    writeFileSync(macSvg, macosPaddedSvg(), "utf8");
    runTauriIcon(macSvg, join(macDir, "out"));
    copyFileSync(join(macDir, "out", "icon.icns"), join(OUT, "icon.icns"));
  } finally {
    rmSync(macDir, { recursive: true, force: true });
  }
} catch (e) {
  console.error("✗ tauri icon 失败：");
  console.error(String(e.stdout ?? "").trim());
  console.error(String(e.stderr ?? "").trim());
  if (CHECK) rmSync(OUT, { recursive: true, force: true });
  process.exit(1);
}

/* ── 清掉移动端目录（桌面项目用不上） ── */
for (const dir of ["android", "ios"]) {
  const p = join(OUT, dir);
  if (existsSync(p)) rmSync(p, { recursive: true, force: true });
}
if (!CHECK) console.log("  · 已删掉 android/ 与 ios/（桌面项目不需要）");

/* ══════════════════════════════════════════════════════════════
   自检 —— 不自检的话，「生成成功」等于「文件存在」，不证明尺寸对
   ══════════════════════════════════════════════════════════════ */

const problems = [];

/** 读 PNG 的 IHDR 拿真实尺寸（24 字节就够，不解码像素） */
function pngSize(path) {
  const b = readFileSync(path);
  if (b.length < 24 || b.readUInt32BE(0) !== 0x89504e47) return null;
  return { w: b.readUInt32BE(16), h: b.readUInt32BE(20) };
}

/**
 * 解 ICNS 容器 → `Map<条目类型, 条目内容>`（**不含 8 字节条目头**）。
 *
 * ⚠️ 返回 Map 而不是数组，是因为**要按类型比内容、不能比顺序**：
 *    Tauri 内部用 HashMap 收集条目，同一份 SVG 连生两次，顺序都可能不同。
 *
 * ⚠️ 存的是**去掉头之后**的内容：`ic07` / `ic09` … 这些条目的内容就是一个完整
 *    的 PNG 文件，留着 8 字节头会让 `pngAlphaBody()` 认不出它（踩过）。
 *    比对时也按内容比 —— 类型已经在 key 上了，比两次没意义。
 */
function parseIcns(bytes) {
  const m = new Map();
  let off = 8;
  while (off + 8 <= bytes.length) {
    const type = bytes.toString("ascii", off, off + 4);
    const len = bytes.readUInt32BE(off + 4);
    if (len < 8) break;
    m.set(type, bytes.subarray(off + 8, off + len));
    off += len;
  }
  return m;
}

/**
 * 解一个 PNG 的 **alpha 通道**，返回内容外框。
 *
 * 只支持 8 位、非隔行、带 alpha 的 PNG（RGBA / LA / RGB）—— `tauri icon`
 * 用 resvg 光栅化出的就是这几种。遇到其它格式**返回 null**（让调用方报
 * 「验不了」，而不是静默当成通过）。
 *
 * @returns {{canvas:number, width:number, height:number, offCenter:number}|null}
 */
function pngAlphaBody(png) {
  if (png.length < 33 || png.readUInt32BE(0) !== 0x89504e47) return null;
  const w = png.readUInt32BE(16);
  const h = png.readUInt32BE(20);
  const bitDepth = png[24];
  const colorType = png[25];
  const interlace = png[28];
  const channels = { 2: 3, 4: 2, 6: 4 }[colorType];
  if (bitDepth !== 8 || interlace !== 0 || !channels) return null;

  /* 收 IDAT */
  const idat = [];
  let off = 8;
  while (off + 8 <= png.length) {
    const len = png.readUInt32BE(off);
    const type = png.toString("ascii", off + 4, off + 8);
    if (type === "IDAT") idat.push(png.subarray(off + 8, off + 8 + len));
    if (type === "IEND") break;
    off += 12 + len;
  }
  if (!idat.length) return null;

  /* 逐行反滤波（PNG 规格 §9） */
  const raw = inflateSync(Buffer.concat(idat));
  const stride = w * channels;
  if (raw.length < h * (stride + 1)) return null;
  const pix = Buffer.alloc(h * stride);
  let p = 0;
  for (let y = 0; y < h; y++) {
    const filter = raw[p++];
    const line = raw.subarray(p, p + stride);
    p += stride;
    const cur = pix.subarray(y * stride, (y + 1) * stride);
    const prev = y > 0 ? pix.subarray((y - 1) * stride, y * stride) : null;
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? cur[x - channels] : 0;
      const b = prev ? prev[x] : 0;
      const c = prev && x >= channels ? prev[x - channels] : 0;
      let v = line[x];
      if (filter === 1) v += a;
      else if (filter === 2) v += b;
      else if (filter === 3) v += (a + b) >> 1;
      else if (filter === 4) {
        const pa = Math.abs(b - c);
        const pb = Math.abs(a - c);
        const pc = Math.abs(a + b - 2 * c);
        v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
      } else if (filter !== 0) return null;
      cur[x] = v & 0xff;
    }
  }

  /* alpha 外框（阈值 8/255：光栅化的抗锯齿尾巴不算内容） */
  const ai = channels - 1; // RGB 没有 alpha ⇒ channels-1 = 蓝通道，下面单独处理
  const hasAlpha = colorType === 6 || colorType === 4;
  let minX = w;
  let minY = h;
  let maxX = -1;
  let maxY = -1;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const alpha = hasAlpha ? pix[y * stride + x * channels + ai] : 255;
      if (alpha > 8) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }
  if (maxX < 0) return null;

  const left = minX;
  const right = w - 1 - maxX;
  const top = minY;
  const bottom = h - 1 - maxY;
  return {
    canvas: w,
    width: maxX - minX + 1,
    height: maxY - minY + 1,
    offCenter: Math.max(Math.abs(left - right), Math.abs(top - bottom)),
  };
}

for (const [name, want] of Object.entries(EXPECTED_PNG)) {
  const file = name.endsWith(".png") ? name : `${name}.png`;
  const path = join(OUT, file);
  if (!existsSync(path)) {
    problems.push(`缺 ${file}`);
    continue;
  }
  const s = pngSize(path);
  if (!s) problems.push(`${file} 不是有效 PNG`);
  else if (s.w !== want || s.h !== want) problems.push(`${file} 尺寸 ${s.w}×${s.h}，应为 ${want}×${want}`);
}

/* ICO：解目录项 */
if (!existsSync(join(OUT, "icon.ico"))) problems.push("缺 icon.ico");
else {
  const b = readFileSync(join(OUT, "icon.ico"));
  const count = b.readUInt16LE(4);
  const got = [];
  for (let i = 0; i < count; i++) {
    const off = 6 + i * 16;
    const w = b[off] || 256;
    got.push(`${w}x${b[off + 1] || 256}`);
  }
  for (const want of EXPECTED_ICO) {
    if (!got.includes(want)) problems.push(`icon.ico 里没有 ${want}（有 ${got.join(",")}）`);
  }
}

/* ICNS：解条目 + **量留白** */
if (!existsSync(join(OUT, "icon.icns"))) problems.push("缺 icon.icns");
else {
  const entries = parseIcns(readFileSync(join(OUT, "icon.icns")));
  for (const want of EXPECTED_ICNS) {
    if (!entries.has(want)) problems.push(`icon.icns 里没有 ${want}（${ICNS_MEANING[want]}）`);
  }

  /*
   * ⭐ macOS 留白闸门（#icon-padding）
   *
   * 为什么非得解像素不可：「生成成功 + 条目齐」不等于图是对的。
   * 把 `macosPaddedSvg()` 那行删掉，icns 里 8 个条目一个不少、尺寸全对，
   * 只是图满铺了 —— 那正是这次要修的东西。不解像素就守不住它。
   *
   * 量 ic09（512×512）：同一份矢量源缩到哪一档占比都一样，但 512 那一档的
   * 取整误差最小（128 会四舍五入到 104/128 = 81.2%）。
   */
  const smallest = entries.get("ic09");
  const body = smallest ? pngAlphaBody(smallest) : null;
  if (!body) {
    problems.push(`验不了 macOS 留白：icon.icns 的 ic09 不是 8 位非隔行 PNG`);
  } else {
    const ratio = body.width / body.canvas;
    if (Math.abs(ratio - MACOS_BODY_RATIO) > MACOS_BODY_TOLERANCE) {
      problems.push(
        `macOS 图标留白不对：内容占画布 ${(ratio * 100).toFixed(1)}%，` +
          `应为 ${(MACOS_BODY_RATIO * 100).toFixed(1)}%（§macosPaddedSvg 没生效）`,
      );
    }
    if (body.offCenter > 1) {
      problems.push(`macOS 图标没居中：四边留白不对称（偏 ${body.offCenter}px@512）`);
    }

    /*
     * ⭐ 上面那条断言有个自证漏洞：它拿结果去比**生成结果用的那个常数**。
     * 把 `MACOS_BODY_RATIO` 改成 1，输出和图一起变，它照样绿（真踩了）。
     *
     * ⇒ 再钉一条**不靠那个常数**的：Windows / Linux 那份 png 必须是满铺的，
     *    而 macOS 这份必须**明显更小**。两边本该不同（这正是整件事的目的），
     *    一旦「忘了给 macOS 加留白」或「把常数改成了 1」，它们就相等了。
     */
    const winPng = join(OUT, "icon.png");
    const winBody = existsSync(winPng) ? pngAlphaBody(readFileSync(winPng)) : null;
    if (!winBody) {
      problems.push("验不了「macOS 与 Windows 留白不同」：icon.png 解不出 alpha");
    } else {
      const winRatio = winBody.width / winBody.canvas;
      if (!(ratio <= winRatio - 0.1)) {
        problems.push(
          `macOS 图标没有比 png 那份小：icns ${(ratio * 100).toFixed(1)}% / ` +
            `icon.png ${(winRatio * 100).toFixed(1)}% —— 留白那一步没生效`,
        );
      }
    }
  }
}

/* 矢量源不能被生成过程吃掉 */
if (!CHECK && !existsSync(SOURCE)) problems.push("矢量源被覆盖/删掉了 —— 这是最严重的一种");

if (problems.length) {
  console.error("\n✗ 自检失败：");
  for (const p of problems) console.error(`  · ${p}`);
  if (CHECK) rmSync(OUT, { recursive: true, force: true });
  process.exit(1);
}

/* ══════════════════════════════════════════════════════════════
   --check：产物和矢量源同步吗
   ══════════════════════════════════════════════════════════════ */

if (CHECK) {
  const drift = [];

  /** 按字节比对（PNG / ICO 都是确定性输出，实测两次生成完全一致） */
  const byteCompare = ["icon.ico", ...Object.keys(EXPECTED_PNG).map((n) => (n.endsWith(".png") ? n : `${n}.png`))];

  for (const file of byteCompare) {
    const now = join(ICONS, file);
    const fresh = join(OUT, file);
    if (!existsSync(now)) {
      drift.push(`${file}：仓库里没有`);
      continue;
    }
    if (!readFileSync(now).equals(readFileSync(fresh))) {
      drift.push(`${file}：内容与矢量源不一致`);
    }
  }

  /* ── ICNS 单独处理：**不能按字节比** ──
   *
   * 实测（同一份 SVG 连生两次）：所有 PNG 和 ICO 字节完全相同，只有
   * `icon.icns` 不同 —— **条目顺序每次都不一样**（Tauri 内部用 HashMap
   * 收集条目，Rust 的 HashMap 迭代序不固定）。
   *
   * 内容一模一样，只是拼装顺序抽摸 ⇒ 按字节比会 100% 假红，而假红的
   * 闸门下场是被关掉。所以这里解析成 `{type: 字节}` 再比。
   */
  const icnsPath = join(ICONS, "icon.icns");
  const freshIcns = join(OUT, "icon.icns");
  if (!existsSync(icnsPath)) drift.push("icon.icns：仓库里没有");
  else {
    // ⚠️ 比的是 `parseIcns()` 解出来的**按类型**内容（顶部那个函数），
    //    不是字节 —— 条目顺序每次都不同。
    const a = parseIcns(readFileSync(icnsPath));
    const b = parseIcns(readFileSync(freshIcns));
    for (const type of new Set([...a.keys(), ...b.keys()])) {
      const x = a.get(type);
      const y = b.get(type);
      if (!x || !y) {
        drift.push(`icon.icns 的 ${type} 条目在一侧缺失`);
      } else if (!x.equals(y)) {
        drift.push(`icon.icns 的 ${type}（${ICNS_MEANING[type] ?? "?"}）内容不一致`);
      }
    }
  }

  /* 目录里多出来的 `.png` / `.ico` / `.icns` 也报 —— 只是提醒，不判死 */
  const known = new Set([...byteCompare, "icon.icns"]);
  const extra = readdirSync(ICONS).filter((f) => /\.(png|ico|icns)$/i.test(f) && !known.has(f));

  rmSync(OUT, { recursive: true, force: true });

  if (drift.length) {
    console.error("\n✗ 产物和矢量源不同步（有人手改了位图，或者源改了没重新生成）：");
    for (const d of drift) console.error(`  · ${d}`);
    console.error("\n  修：npm run app-icon:build");
    process.exit(1);
  }
  if (extra.length) {
    console.log(`\n⚠️ 目录里还有不在清单里的图标文件（不影响使用，确认一下要不要留）：${extra.join(", ")}`);
  }
  console.log("\n✓ 产物与矢量源一致");
  process.exit(0);
}

console.log("\n✓ 产物齐全，尺寸全部对得上");
console.log(`  PNG  ${Object.keys(EXPECTED_PNG).length} 个（含 Appx 10 个）`);
console.log(`  ICO  ${EXPECTED_ICO.join(" / ")}`);
console.log(`  ICNS ${EXPECTED_ICNS.join(" ")}`);
console.log("\n⚠️ 换了图标之后 Windows 会继续显示旧图标（图标缓存 + 已固定的快捷方式），");
console.log("   重新打包 + 取消固定再固定一次才算数，别怀疑没生效。");
