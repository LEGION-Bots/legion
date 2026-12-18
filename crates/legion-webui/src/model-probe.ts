/**
 * 3D 模型 probe —— 在真浏览器里挂真的 `ModelView.svelte`（真 three.js 场景）。
 *
 * 参数：`?src=/demo.glb` —— 不传就用 `fixtures` 里的 1.5KB 方块（`MOCK_DOC_GLB`），
 * 页面自给自足、不需要额外夹具文件。想看大一点的样例就传个能 fetch 到的 URL。
 *
 * 判据：**看到什么就是什么** —— 不手抄样式，直接引真的组件。
 */
import { mount } from "svelte";
import ModelView from "$lib/components/ModelView.svelte";
import { MOCK_DOC_GLB } from "$lib/document/fixtures";

const q = new URLSearchParams(location.search);
const src = q.get("src");

const target = document.getElementById("app");
const out = document.getElementById("out");
// i18n-exempt: 探针页的开发者异常，只在控制台看，不上屏
if (!target) throw new Error("探针页缺 #app 容器");

function log(s: string): void {
  if (out) out.textContent = s;
}

void (async () => {
  let bytes: ArrayBuffer;
  let label: string;
  if (src) {
    const res = await fetch(src);
    if (!res.ok) {
      log(`fetch ${src} → HTTP ${res.status}`);
      return;
    }
    bytes = await res.arrayBuffer();
    label = src;
  } else {
    // `slice()` 拷一份独立的 ArrayBuffer（不要直接拿 fixtures 那份的地基）
    bytes = MOCK_DOC_GLB.slice().buffer as ArrayBuffer;
    label = "MOCK_DOC_GLB";
  }
  log(`${label} · ${bytes.byteLength} bytes · 正在挂载…`);
  mount(ModelView, {
    target,
    props: { bytes, path: `/tmp/${label.split("/").pop() || "demo.glb"}`, docked: true },
  });

  // 等 canvas 真出来并画完第一帧（最多 8 秒）；失败时等的是降级页
  for (let i = 0; i < 80; i++) {
    await new Promise((r) => setTimeout(r, 100));
    const failed = target.querySelector('[data-testid="unsupported-view"]');
    if (failed) {
      log(`加载失败：${failed.textContent?.slice(0, 200)}`);
      return;
    }
    const c = target.querySelector("canvas") as HTMLCanvasElement | null;
    if (c && c.width > 0 && c.height > 0) {
      log(
        `canvas ${c.width}×${c.height}（CSS ${c.clientWidth}×${c.clientHeight}）· ${bytes.byteLength} bytes`,
      );
      return;
    }
  }
  log("8 秒内没等到 canvas —— 看控制台");
})();
