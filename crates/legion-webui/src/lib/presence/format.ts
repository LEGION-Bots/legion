/**
 * **在场感知的纯格式化层**（issue #155）—— 只管「怎么显示」，不判断状态。
 *
 * ⚠️ 判据在 Rust（`evaluate_presence`）。这里连「多少算久」都不碰：
 * 传进来的 `seconds` 已经是**算好的事实**（Rust 给的 `idleSecs`）。
 *
 * ## ⚠️ 为什么单独一个文件
 *
 * 能写成纯函数的一律别放进组件 —— 放组件就只能点着看，写不出单测
 * （`frontend-dev` 的判据）。这里三条格式化都有边界值（59/60、1799/1800），
 * 靠肉眼点不出来。
 */

/**
 * 阈值档位（秒）—— 设置页那六颗按钮。
 *
 * ## ⚠️ 为什么是**离散档位**而不是滑块
 *
 * 1. 阈值这种「口味参数」没有精度需求：587 秒和 600 秒对用户毫无差别。
 * 2. 离散档位**自带合法性**（不可能拖出 3 秒或 99999 秒），
 *    钳制那条逻辑（`clamp_threshold_secs`）就只在后端兜底，正常路径走不到。
 * 3. ⭐ **能一眼看出来可选范围** —— 滑块要让用户自己探索边界，这里是四选一。
 *
 * ⚠️ 第一档 **10 秒**不是为了产品，是为了**验收**（煊 2026-11-26：
 * 「不然我前端没法验收」）—— 默认 600 秒的话，要看到「离开」得干等十分钟。
 */
export const THRESHOLD_PRESETS: readonly number[] = [10, 30, 60, 300, 600, 1800];

/**
 * **MCP attach 的 TTL 档位**（秒；`null` = 永久）—— #1135。
 *
 * ## ⚠️ `null` 是**默认**，不是「没选」
 *
 * TTL 的默认值是「永久不摘」—— 挂上就一直挂着，直到手动 `detach` 或重启。
 * TTL 存在的理由是「占着 context」，而现在默认是「不替用户收回能力」。
 * 所以第一档是 `null`，用户不选也有明确语义。
 *
 * ## 为什么跟 `THRESHOLD_PRESETS` 同一套理由
 *
 * 同样见上：口味参数、无精度需求、档位自带合法性、一眼看出可选范围。
 *
 * ## ⚠️ 1 分钟那一档是**验收必需**
 *
 * 没有它就得等 30 分钟才看得到一个「到期摘掉」。
 * 先例是 `THRESHOLD_PRESETS` 的第一档 10 秒（煊 2026-11-26 要的）。
 *
 * ⚠️ 单位别混：这里是**秒**，写盘也是秒（`mcpAttachTtlSecs`）。
 */
export const MCP_ATTACH_TTL_PRESETS: readonly (number | null)[] = [
  null, // 永久（默认）
  60, // 1 分钟 —— 验收用
  1800, // 30 分钟
  7200, // 2 小时（#314 批 3 的原始口径）
  28800, // 8 小时（一个工作日）
];

/** 档位 → ToggleGroup 的 value 字符串（`null` 需要一个不会跟数字撞的哨兵）。 */
export function mcpTtlValue(secs: number | null): string {
  return secs === null ? "forever" : String(secs);
}

/**
 * ToggleGroup 的 value → 档位。**认不出来的 ⇒ `null`（= 永久）**。
 *
 * ## ⚠️ 为什么必须显式挡空串（这条是自己写错后被测试抓出来的）
 *
 * `Number("")` 是 **`0`**，而 `0` 在这个字段里是一个**有语义的真值**：
 * Rust 侧 `Duration::from_secs(0)` ⇒ `duration_since >= 0` 恒真
 * ⇒ 下一个 turn 就把工具全摘掉。
 *
 * ⇒ 如果不挡空串，「ToggleGroup 取消选中」（value = `""`）会被理解成
 * 「立刻摘掉」，而用户的意思是「我没选」。**同一个空字符串两个答案。**
 *
 * | 输入 | 结果 | 为什么 |
 * |---|---|---|
 * | `"forever"` | `null` | 永久（哨兵） |
 * | `""` / 空白 | `null` | 取消选中 ⇒ 回到默认（永久），不要读成 0 |
 * | `"-1"` | `null` | Rust 侧 `Option<u64>` 收不了负数 ⇒ 那边也是永久，这里保持一致 |
 * | `"0"` | `0` | **照字面**：Rust 会当「立刻到期」，这里不能偷偷改成永久 |
 * | `"7200"` | `7200` | 正常档位 |
 */
export function mcpTtlFromValue(v: string): number | null {
  if (v === "forever") return null;
  if (v.trim() === "") return null;
  const n = Number(v);
  if (!Number.isFinite(n)) return null;
  if (n < 0) return null;
  return n;
}

/**
 * **消息附件缓存超时清理**的档位（天）—— #1678 C2。
 *
 * | 档 | 含义 |
 * |---|---|
 * | `7` / `30` / `90` | 保留 N 天（`30` 就是缺省，跟 `MAIL_ATTACH_KEEP_DAYS` 同数） |
 * | `0` | **永不清理** |
 *
 * ⚠️ 单位是**天**（`MCP_ATTACH_TTL_PRESETS` 是秒 —— 别混）。
 * ⚠️ `0` 是**有语义的真值**（永不清理），不是「没设」：缺键 / `null` 走缺省 **30 天**。
 */
export const MAIL_ATTACH_KEEP_DAYS_PRESETS: readonly number[] = [7, 30, 90, 0];

/** 附件保留天数 → ToggleGroup 的 value（`0` 用 `"never"` 哨兵；`null` = 缺省 30 天 ⇒ 高亮 30 那一档）。 */
export function mailKeepDaysValue(days: number | null): string {
  if (days === null) return "30";
  return days === 0 ? "never" : String(days);
}

/**
 * ToggleGroup 的 value → 天数。`"never"` ⇒ `0`；数字串 ⇒ 那个数；认不出来 ⇒ `null`。
 *
 * ⚠️ **空串不许读成 0**：`Number("") === 0`，而 0 在这里是「**永不清理**」——
 * 「没选」会被读成「永不清理」，附件就再也不会被清了。
 */
export function mailKeepDaysFromValue(v: string): number | null {
  if (v === "never") return 0;
  if (v.trim() === "") return null;
  const n = Number(v);
  if (!Number.isFinite(n) || n < 0) return null;
  return n;
}

/** 当前值落在哪一档（对不上任何档 ⇒ `-1`，见 `thresholdIndex`）。 */
export function thresholdIndex(secs: number): number {
  return THRESHOLD_PRESETS.indexOf(secs);
}

/**
 * 把秒数说成人话（给设置页、自检行、badge tooltip 共用）。
 *
 * | 输入 | 输出（中文侧由 i18n 包装，这里只给**数值 + 单位**） |
 * |---|---|
 * | 10 | `10s` |
 * | 90 | `90s` |
 * | 600 | `10m` |
 * | 1800 | `30m` |
 *
 * ⚠️ **60 秒以上一律用分钟**（不显示 `90s`）—— 90 秒那种数在界面上读起来要换算，
 * 而且没有档位会产出它（档位是 60 / 300 / 600 / 1800）。
 * 但兜底仍要处理，因为 `idleSecs` 是任意值。
 *
 * ⚠️ 这里**只输出 ASCII 摘要**（`10m` / `90s`），给 i18n 用：
 * 中文要「10 分钟」、英文要「10 min」—— 单位词属于语言层，不属于这里。
 */
export function formatDuration(secs: number): { value: number; unit: "s" | "m" } {
  // ⚠️ 负数不该出现（Rust 侧 `saturating_duration_since` 兜住了），
  //    但传上来就钳到 0 —— 显示「-3 秒前」比显示「刚刚」更糟。
  const s = Math.max(0, Math.floor(secs));
  if (s < 60) return { value: s, unit: "s" };
  return { value: Math.floor(s / 60), unit: "m" };
}
