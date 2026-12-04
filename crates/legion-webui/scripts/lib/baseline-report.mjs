/**
 * 基线闸门的**增长明细渲染** —— `check-tokens.mjs` 与 `check-icons.mjs` 共用。
 *
 * ## 为什么要抽成一份
 *
 * 同一个 bug（#1370）在两个闸门里各有一份拷贝：
 *
 * ```
 * check-tokens.mjs:1103   const ds = details.filter(d => d.file === r.file).slice(-r.over);
 * check-icons.mjs:415     for (const d of details.filter((x) => x.file === r.file).slice(-r.over))
 * ```
 *
 * `check-icons.mjs` 的注释里写着「两份拷贝会漂，但**只漂文案**、不会误判」——
 * 那句话对 `BASELINE_POLICY` 那种纯提示文案成立。**这里漂的不是文案，是逻辑**：
 * 修了一边、另一边继续指错行，就没有任何测试会发现。
 *
 * ⇒ 逻辑不重复，文案随便重复。
 *
 * ## 为什么不能指出「具体是哪几处新增」
 *
 * 基线文件存的是 `{ "src/x.svelte": 32 }` —— **只有计数，没有位置**。
 *
 * 当前扫到 33 处、基线记 32 处 ⇒ 想知道「哪一处是新的」，
 * 必须知道基线里那 32 处**分别在哪**。这个信息在任何地方都不存在。
 *
 * 33 处里任何一处都可能是「新增的那个」，**共 33 种可能**。
 * 这不是编程技巧能绕过的，是信息不足。
 *
 * ### 旧实现的真实行为（别重犯）
 *
 * `details` 是按**行序**堆积的，于是 `slice(-over)` 实际是在断言：
 *
 * > 新增的都在文件末尾。
 *
 * 这条假设只在「往文件末尾追加」时成立。而最常见的改动是**在中间插一段**：
 *
 * | | |
 * |---|---|
 * | #1370 实测 | 改动在 `TodoDrawer.svelte:1128`，闸门报的是 `L1364` 的 `.tag`（既有代码） |
 * | 后果 | 照着报错去改 `.tag`，改完**不绿**，白改一处 |
 *
 * ⇒ **报错指错地方比不报更贵。** 不报，人自己 `git diff` 三秒就找到了；
 *    指错，人先信你一回、改错一回，才回头怀疑闸门。
 *
 * ### 那为什么不干脆把位置存进基线？
 *
 * 能存（存每处的文本指纹，计数 = 列表长度，单一真相），但那是**换引擎**：
 * 基线文件格式变了、刷基线流程变了、其余几个 baseline 都要迁移。
 * 属于行为变更，单开一单，不塞进「修定位」这单里。
 *
 * 在换成指纹制之前，**诚实说不出来**就是正确答案。
 */

/** 一处最多列多少条 —— 只影响刷屏长度，不影响判据（全列也是「当前全部处数」） */
const DEFAULT_MAX_LIST = 40;

/**
 * 渲染一个「基线增长」的文件的全部明细。
 *
 * 返回完整的多行文本（含标题行），调用方直接 `console.error()` 即可。
 *
 * @param {object}   o
 * @param {string}   o.file           相对路径
 * @param {number}   o.base           基线计数
 * @param {number}   o.got            当前计数
 * @param {number}   o.over           超出多少（got - base）
 * @param {Array}    o.details        该文件的全部明细（按行序）
 * @param {string}   [o.unit]         量词，默认「处」
 * @param {Function} [o.renderDetail] 单条明细 → 字符串；不传用默认格式
 * @param {number}   [o.maxList]      最多列几条，默认 40
 * @returns {string}
 */
export function formatRegression({
  file,
  base,
  got,
  over,
  details,
  unit = "处",
  renderDetail,
  maxList = DEFAULT_MAX_LIST,
}) {
  const render =
    renderDetail ??
    ((d) => `      L${d.line}  ${d.char ? `[${d.char}] ` : ""}${d.text}`);

  const all = details.filter((d) => d.file === file);
  const lines = [];

  lines.push(`  ${file}: ${base} → ${got}（多了 ${over} ${unit}）`);

  /**
   * ⚠️ **基线为 0 的文件（新建组件 / 新债从零开始）是特例：能确定。**
   *
   * 这时 `details` 里每一条都是新增的 —— 「全部是新的」是可以推出来的确定事实，
   * 不算猜。若这里也说「判定不了」，是**放弃了本来握在手里的信息**，
   * 而且新组件恰好是最常见的新增场景。
   *
   * 判据（别写成 `over === all.length` —— 那在 details 不全时会误判）：
   *   base === 0  ⇒ 全部是新增，精确列出
   *   base  > 0  ⇒ 不可判定（信息不足，见文件头）
   */
  if (base === 0) {
    lines.push(
      `      ⇒ 基线里这个文件是 0 ${unit}，下面这 ${all.length} ${unit}**全部是新增**：`
    );
    for (const d of all.slice(0, maxList)) lines.push(render(d));
    if (all.length > maxList) {
      lines.push(`      …… 还有 ${all.length - maxList} ${unit}没列（截断到 ${maxList}）`);
    }
    return lines.join("\n");
  }

  /**
   * ⚠️ 这里**必须**说「判定不了」，不能改回任何形式的「就是这几处」。
   *
   * 判据不是「输出更好看」，是「输出里出现的行号不能是错的」。
   * 一旦想「那我就取最像新增的那几条」，就回到了 `slice(-over)` 的老路。
   */
  lines.push(
    `      ⚠️ **判定不了**是哪 ${over} ${unit}新增 —— 基线只记「计数」，不记位置（#1370）。`
  );
  lines.push(`         本文件当前共 ${all.length} ${unit}，全部列在下面（按行号）。`);
  lines.push(`         想直接看自己加的那处：git diff -U0 ${file} | grep '^+'`);

  for (const d of all.slice(0, maxList)) lines.push(render(d));

  if (all.length > maxList) {
    lines.push(
      `      …… 还有 ${all.length - maxList} ${unit}没列（截断到 ${maxList}）—— ` +
        `新增的那几处在 git diff 里更清楚`
    );
  }

  return lines.join("\n");
}
