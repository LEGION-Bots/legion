/**
 * 思考强度的**仪表图标** —— 只产出一段 SVG 字符串，不含任何逻辑。
 *
 * ## 为什么不直接用 lucide 的 `Gauge`
 *
 * lucide 的 `Gauge` 是**一个静态图形**（一根固定指向右上 45° 的指针），
 * 它说得出「这是思考强度」，说不出「现在是第几档」。
 * 我们这是 5 档 + 一个「不设」，要的是**同一个仪表、指针指向不同**。
 *
 * ⇒ 图形数据放这儿（`lib/todo/icons.ts` / `lib/ui/icons.ts` 是同一套先例），
 *   组件里 `{@html}` 进来。`scripts/check-icons.mjs` 只拦**模板区手写 `<svg>`**，
 *   把形状集中在一个 `.ts` 里正是它文件头推荐的写法之一。
 *
 * ## ⚠️ 2026-11-20 的第一版是错的，记在这儿
 *
 * 第一版我用**「弧填」（弧长表示档位、不画指针）**，理由是：
 * 「15px 下指针只有 1.2px 宽，糊成一个点，只剩『C 加一个点』」。
 *
 * **那个理由是错的。** 真机截图里看不清，不是因为「指针这种形状在小尺寸活不下来」，
 * 是因为**我第一版的指针太短**（从圆心只伸出约 5 个单位、线宽 2）。
 * 换成**从圆心伸到 8.2、线宽 2.5** 之后，16px 下五个角度一眼能排高低。
 *
 * | 画法 | 16px 真机读数 |
 * |---|---|
 * | 弧填（无指针） | 顺序看得出（深色弧从左往右变长），**但读不成仪表** —— 像一个「拱」或进度环 |
 * | 指针太短（v1 试过） | 糊成一个点 |
 * | **指针伸到 8.2 / 线宽 2.5（本文件）** | **是仪表，五个角度分得清** |
 * | 指针 + 弧填（双编码） | 两套编码叠在一起反而糊，指针跟弧粘连 |
 *
 * ⇒ 判据：**「小尺寸下活不下来的不是指针，是短指针」** —— 别拿一个失败的实现
 *    去否定一类图形（那是把「我做得不好」当成「这条路不通」）。
 *
 * ## 「不设」（`level === null`）为什么是虚线空表盘
 *
 * `prefs.effort === null` = **不传 `reasoning_effort`，让上游用自己的默认档**。
 * 这不是「第 6 档」，是「这个维度没设定」。
 *
 * 有档位时**一定有一根指针**，所以「没有指针」本身就够区分了；
 * 再加一层虚线，是让「没读数」这件事在形状上也能看出来 ——
 * 实线空表盘在 16px 下容易被看成「极简再减一点」。
 */

/**
 * 表盘弧 —— **逐字取自 lucide `gauge`**。
 *
 * `M3.34 19 a10 10 0 1 1 17.32 0`：圆心 (12,14)、半径 10、
 * 从左下 (3.34,19) 大弧穿过顶部到右下 (20.66,19)，开口朝下，共 240°。
 */
export const GAUGE_ARC = "M3.34 19a10 10 0 1 1 17.32 0";

/** 表盘圆心 —— lucide 那条弧算出来的，不是随便定的。 */
export const GAUGE_CX = 12;
export const GAUGE_CY = 14;

/** 表盘跨度：150° → 390°（y 轴向下，所以 150° 是左下、270° 是正上）。 */
export const GAUGE_DEG_FROM = 150;
export const GAUGE_DEG_TO = 390;

/** 指针长度（从圆心算）。⚠️ 这个数字是**实测调出来的**，见文件头那段。 */
export const NEEDLE_LEN = 8.2;

/** 五档 → 0..4。`null`（不设）走另外一条分支，不参与档位换算。 */
export function effortLevel(effort: string | null | undefined): number | null {
  if (!effort) return null;
  switch (effort) {
    case "minimal":
      return 0;
    case "low":
      return 1;
    case "medium":
      return 2;
    case "high":
      return 3;
    case "xhigh":
      return 4;
    default:
      // ⚠️ 上游给了个我们不认识的档位（协议加了新值）—— **当作不设**，
      //    别硬塞到某一档里（那会显示一个谎）。
      return null;
  }
}

/**
 * 指针角度（度，y 轴向下）。
 *
 * 极简 150°（左下）→ 低 210° → 中 270°（正上）→ 高 330° → 极高 390°（= 30°，右下）。
 * 跟表盘同一条路：**左低右高**，这是所有仪表/速度表的读法，不用学。
 */
export function effortNeedleAngle(level: number | null): number | null {
  if (level === null) return null;
  const clamped = Math.min(4, Math.max(0, Math.trunc(level)));
  return GAUGE_DEG_FROM + ((GAUGE_DEG_TO - GAUGE_DEG_FROM) * clamped) / 4;
}

/** 极坐标 → 直角坐标（y 向下，跟 SVG 一致）。 */
export function polar(deg: number, radius: number): { x: number; y: number } {
  const t = (deg * Math.PI) / 180;
  return {
    x: GAUGE_CX + radius * Math.cos(t),
    y: GAUGE_CY + radius * Math.sin(t),
  };
}

/** 让浮点数在字符串里别拖一串 0（`18.1000` → `18.1`）。 */
function num(v: number): string {
  return String(Math.round(v * 10000) / 10000);
}

/**
 * 画出仪表的 SVG 字符串。
 *
 * @param level  `0..4` = 五档；`null` = 不设（虚线空表盘、没有指针）
 * @param size   边长（px）
 *
 * ⚠️ **`size` 在 `InputGroup.Button` 里会被 CSS 盖掉**：
 *    基元里有 `[&>svg:not([class*='size-'])]:size-4` ⇒ 没有 `size-*` 类的 svg
 *    一律被拉成 16px。实测过（`width="15"` 的属性在那儿，算出来是 `16px`）。
 *    ⇒ 默认值就写 16，跟实际渲染对齐；真要别的尺寸得给 svg 挂个 `size-*` 类。
 *
 * ⚠️ 颜色一律 `currentColor` —— 让宿主按钮的 `color` 说了算。
 *    这里**不写死 var(--text-2)**：将来换个位置（菜单里、设置页里）
 *    不用改图形代码，改 CSS 就够。
 */
export function effortGaugeSvg(level: number | null, size = 16): string {
  const shell =
    `viewBox="0 0 24 24" fill="none" stroke="currentColor" ` +
    `stroke-linecap="round" stroke-linejoin="round" ` +
    `width="${size}" height="${size}" aria-hidden="true" focusable="false"`;

  const angle = effortNeedleAngle(level);

  // 不设：虚线空表盘，一根指标都不画
  if (angle === null) {
    return (
      `<svg ${shell} stroke-width="2">` +
      `<path d="${GAUGE_ARC}" opacity=".6" stroke-dasharray="2.4 2.2"/>` +
      `</svg>`
    );
  }

  const tip = polar(angle, NEEDLE_LEN);

  // 轨道压到 .45：16px 下轨道的线宽只有 1.33px，太亮会跟指针抢
  return (
    `<svg ${shell}>` +
    `<path d="${GAUGE_ARC}" stroke-width="2" opacity=".45"/>` +
    `<line x1="${GAUGE_CX}" y1="${GAUGE_CY}" x2="${num(tip.x)}" y2="${num(tip.y)}" stroke-width="2.5"/>` +
    `<circle cx="${GAUGE_CX}" cy="${GAUGE_CY}" r="1.6" fill="currentColor" stroke="none"/>` +
    `</svg>`
  );
}
