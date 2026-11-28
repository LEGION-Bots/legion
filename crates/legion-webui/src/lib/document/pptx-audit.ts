/**
 * ⭐ **一份 pptx 到底能不能完整打开** —— 纯函数，判据在这里，不在组件里。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么需要它（2026-11-28，pptx 落地时）
 * ══════════════════════════════════════════════════════════════
 *
 * 挑中的 `@aiden0z/pptx-renderer` 在 84 份真实文件上页数全对，但它**不保证
 * 每次失败都出声**。实测挖出两种静默失败，两种用户都看不出来：
 *
 * | 症状 | 真实读数 | 库报了吗 |
 * |---|---|---|
 * | **整页丢失** | `presentation.xml` 登记 6 页，只解析出 **4** 页 | ❌ 不报 |
 * | **坏页变空白纸** | 坏掉那页渲染成 540px 白纸，`0` 个字 | ❌ `onSlideError` 一次没触发 |
 *
 * 第一种直接少两页；第二种更阴 —— 用户翻到那页只看到一张白纸，
 * 会以为自己文件坏了，或者以为 legion 就是这水平。
 *
 * ⚠️ **0 页能看出来，48 显示 36 看不出来。** 所以判据不能是「有没有报错」，
 * 只能是**对账**。
 *
 * ══════════════════════════════════════════════════════════════
 * 两条判据
 * ══════════════════════════════════════════════════════════════
 *
 * **① 页数对账** —— `presentation.xml` 里 `<p:sldId>` 的个数（作者登记了几页）
 * 必须等于解析出来的页数。少了就是丢了整页。
 *
 * **② 逐页 XML 合法性** —— 每页 `ppt/slides/slideN.xml` 必须是一份合法 XML。
 * 非法的那页库会**静默渲染成空白**（实测：`0` 字、`2` 个节点、`onSlideError` 不响）。
 *
 * ⚠️ ②**不会误伤「本来就是空白的页」**：纯图片页 / 分隔页的 XML 是合法的，
 * 只是没有文字。判的是 **XML 合法不合法**，不是「有没有字」。
 * 这条尺子先在 11 份样本（124 页真实文件）上验过：**零误报**，只在人造的坏页上报错。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 为什么 `probe` 是参数
 * ══════════════════════════════════════════════════════════════
 *
 * 真正干活的是 `DOMParser`，而单测跑在 node 里（没有 `DOMParser`）。
 * 把它做成可注入的，测的是**编排逻辑**（数登记页、比对、收集坏页序号），
 * 而不是「浏览器会不会解析 XML」—— 后者不该由我们测。
 *
 * ⚠️ 别为了「能测」把它换成正则启发式：正则判断 XML 合法性会在真实文件上
 * 大量误伤（带 `<!DOCTYPE` / 命名空间前缀 / CDATA 的都长得像不合法）。
 * 实测过正则那条路，z3 抓得到，但真实文件里也报了几页 —— 假红比假绿更糟。
 */

/** 一页坏在哪儿。 */
export type PptxPageFault = {
  /** 0-based 页序（**解析出来的**顺序，不是文件名里的数字） */
  index: number;
  /** 包里那页的路径（`ppt/slides/slide2.xml`） */
  path: string;
  /** 坏在哪儿（给用户看的一句话） */
  detail: string;
};

export type PptxAudit = {
  /** `presentation.xml` 里登记的页数（`<p:sldId>` 个数）。量不到时 `0`。 */
  declared: number;
  /** 真解析出来的页数。 */
  parsed: number;
  /** **整页丢失**的页数（`declared - parsed`，不会是负数）。 */
  missing: number;
  /** XML 非法的那几页（按解析顺序）。 */
  faults: PptxPageFault[];
  /** 这份文件到底能不能信 —— `false` 时界面必须说出来，不能装作没事。 */
  complete: boolean;
};

/**
 * `presentation.xml` 里登记了几页。
 *
 * ⚠️ 正则**允许任意命名空间前缀**：`<p:sldId` / `<sldId` 都算。
 * 真实文件里见过没有前缀的（有些生成器直接写裸 `sldId`），只认 `p:` 会数成 0。
 *
 * ⚠️ `\b` 不是装饰：`<p:sldId` 后面跟 `Lst`（`sldIdLst`）时不该算一页 ——
 * `\b` 在 `sldIdLst` 里不成立（`d` 后面是 `L`，两个都是单词字符），所以不会误数。
 */
export function countSldIds(presentationXml: string): number {
  if (!presentationXml) return 0;
  const m = presentationXml.match(/<(?:\w+:)?sldId\b/g);
  return m ? m.length : 0;
}

/**
 * `DOMParser` 版的 XML 合法性探测 —— **浏览器里用这个**。
 *
 * 返回 `null` = 合法；返回字符串 = 坏在哪儿。
 *
 * @param fallback 拿不到具体报错时的兜底文案（走 `t()`，本模块不碰 i18n）
 */
export function probeWithDomParser(xml: string, fallback: string): string | null {
  if (typeof DOMParser === "undefined") return null; // node / 测试环境：不判
  const doc = new DOMParser().parseFromString(xml, "application/xml");
  const err = doc.querySelector("parsererror");
  if (!err) return null;
  // `parsererror` 的 textContent 是「This page contains the following errors:…」
  // 取第一句有意义的部分，别把整块英文倒给用户
  const raw = (err.textContent || "").replace(/\s+/g, " ").trim();
  const detail = raw.replace(/^This page contains the following errors:\s*/i, "");
  return detail.slice(0, 160) || fallback;
}

/**
 * ⭐ **对账** —— 这份 pptx 有没有丢页 / 坏页。
 *
 * @param presentationXml 包里的 `ppt/presentation.xml` 原文
 * @param parsed          库解析出来的页数（`presentation.slides.length`）
 * @param slides          页路径 → 该页 XML（库的 `PptxFiles.slides`）
 * @param probe           XML 合法性探测。**必须显式传**（组件里传 `DOMParser` 那个，
 *                        单测注入假的），不默认 —— 默认就得在本模块里写死文案，
 *                        而文案必须走 `t()`。
 */
export function auditPptx(
  presentationXml: string,
  parsed: number,
  slides: ReadonlyMap<string, string>,
  probe: (xml: string) => string | null,
): PptxAudit {
  const declared = countSldIds(presentationXml);
  // ⚠️ 不用 `Math.max(0, …)`：负数意味着「解析出的比登记的还多」，
  //    那是另一个 bug（重复计数），不该被 clamp 掩盖成「没丢」。
  const missing = declared > parsed ? declared - parsed : 0;

  const faults: PptxPageFault[] = [];
  let i = 0;
  for (const [path, xml] of slides) {
    const detail = probe(xml);
    if (detail) faults.push({ index: i, path, detail });
    i += 1;
  }

  return {
    declared,
    parsed,
    missing,
    faults,
    complete: missing === 0 && faults.length === 0,
  };
}

/** 一句人话里最多列几个页号（多了糊屏，反而看不见关键信息）。 */
const MAX_LISTED_PAGES = 5;

/**
 * ⭐ 把库抛的错翻成用户能判断的一句话。
 *
 * ⚠️ **不能只显示原文**：`parseZip` 失败时抛的是 JSZip 的
 * `Can't find end of central directory : is this a zip file ?` ——
 * 用户在右栏里看到这句只会以为 legion 坏了。但**也不能只显示我们的话**：
 * 它得能拿去搜索、能贴给别人看。
 *
 * ⇒ 人话在前，原文在括号里。
 *
 * @param raw    库抛的原始错误文本
 * @param notZip 人话（走 `t()`，本模块不碰 i18n）
 */
export function explainPptxError(raw: string, notZip: string): string {
  // zip 读不出来 = 文件不是合法的 pptx（被截断 / 不是 zip / 扩展名被改过）
  if (/zip|central directory|end of central/i.test(raw)) {
    return `${notZip}（${raw}）`;
  }
  return raw;
}

/**
 * 给用户的一句人话。`complete` 时返回 `null`（不该显示任何东西）。
 *
 * ⚠️ 三种情况说清是哪种 —— 「丢了页」和「有页坏了」用户该做的事不同：
 * 前者是文件结构坏了（可能换台机器打开也一样），后者是那一页的内容读不了。
 */
export function describeAudit(
  a: PptxAudit,
  said: {
    missing: (n: number, declared: number) => string;
    broken: (pages: number[]) => string;
    /** 坏页超过 `MAX_LISTED_PAGES` 时补一句「等 N 页」 */
    andMore: (total: number) => string;
  },
): string | null {
  if (a.complete) return null;
  const parts: string[] = [];
  if (a.missing > 0) parts.push(said.missing(a.missing, a.declared));
  if (a.faults.length > 0) {
    // 页序从 1 数（用户没有 0 号页）；最多列 5 个，剩下的用「等 N 页」带过 ——
    // 坏 20 页时把它们全列出来会糊满右栏，反而看不见关键信息
    const pages = a.faults.map((f) => f.index + 1);
    const shown = pages.slice(0, MAX_LISTED_PAGES);
    parts.push(
      said.broken(shown) + (pages.length > MAX_LISTED_PAGES ? said.andMore(pages.length) : ""),
    );
  }
  return parts.join("；");
}
