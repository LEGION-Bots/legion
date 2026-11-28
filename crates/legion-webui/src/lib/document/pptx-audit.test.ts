/**
 * ⭐ **pptx 对账判据**的护栏（#1173）。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个文件守的是什么
 * ══════════════════════════════════════════════════════════════
 *
 * 两条判据，都是「库不报错但内容少了」那一类 —— **测试绿着不代表内容全**：
 *
 * | # | 判据 | 实测过的坏样子 |
 * |---|---|---|
 * | ① | 登记页数 == 解析页数 | 登记 6 解析 **4**，库一声不吭 |
 * | ② | 每页 XML 合法 | 坏页渲染成 540px **白纸**，`onSlideError` 一次没响 |
 *
 * ⚠️ ② 尤其容易写成假闸门：拿「这页有没有文字」当判据会**误伤纯图片页**
 * （合法的空白页）。这里的 `probe` 只看 XML 合法不合法，不看有没有文字 ——
 * 真实样本 124 页零误报是这么来的。
 *
 * ⚠️ `probe` 是注入的：单测跑在 node 里，没有 `DOMParser`。
 * 测的是**编排**（数登记页、比对、收坏页序号），不是浏览器会不会解析 XML。
 */
import { describe, expect, it } from "vitest";
import { auditPptx, countSldIds, describeAudit, explainPptxError } from "./pptx-audit";

/** 一份最小的 `presentation.xml`，`n` 个 sldId。 */
function presXml(n: number, prefix = "p:"): string {
  const ids = Array.from(
    { length: n },
    (_, i) => `<${prefix}sldId id="${256 + i}" r:id="rId${i + 2}"/>`,
  ).join("");
  return `<?xml version="1.0"?><${prefix}presentation><${prefix}sldIdLst>${ids}</${prefix}sldIdLst></${prefix}presentation>`;
}

/** 页路径 → XML。`bad` 里列出来的序号那页是坏 XML。 */
function slideMap(count: number, bad: number[] = []): Map<string, string> {
  const m = new Map<string, string>();
  for (let i = 0; i < count; i++) {
    const path = `ppt/slides/slide${i + 1}.xml`;
    m.set(path, bad.includes(i) ? "<p:sld><<<broken" : "<p:sld></p:sld>");
  }
  return m;
}

/** 假 probe：只认得出「含 `<<<broken`」的那一种。 */
const fakeProbe = (xml: string): string | null =>
  xml.includes("<<<broken") ? "XML 解析失败" : null;

describe("countSldIds", () => {
  it("数出带命名空间前缀的 sldId", () => {
    expect(countSldIds(presXml(3))).toBe(3);
    expect(countSldIds(presXml(48))).toBe(48);
  });

  it("没有前缀的裸 sldId 也算（真实文件里见过）", () => {
    expect(countSldIds(presXml(7, ""))).toBe(7);
  });

  it("⚠️ `sldIdLst` 这个容器不该被数成一页", () => {
    // 只数 sldId，容器名里含 sldId 但后面跟 Lst —— `\b` 让这条不成立
    expect(countSldIds(`<p:sldIdLst/>`)).toBe(0);
    expect(countSldIds(presXml(0))).toBe(0);
  });

  it("空串不炸", () => {
    expect(countSldIds("")).toBe(0);
  });
});

describe("auditPptx", () => {
  it("完整的一份：declared == parsed、无坏页 ⇒ complete", () => {
    const a = auditPptx(presXml(10), 10, slideMap(10), fakeProbe);
    expect(a.declared).toBe(10);
    expect(a.parsed).toBe(10);
    expect(a.missing).toBe(0);
    expect(a.faults).toEqual([]);
    expect(a.complete).toBe(true);
  });

  it("⭐ 整页丢失：登记 6 解析 4（实测过的真实症状）", () => {
    const a = auditPptx(presXml(6), 4, slideMap(4), fakeProbe);
    expect(a.missing).toBe(2);
    expect(a.complete).toBe(false);
  });

  it("⭐ 坏页：XML 非法的那几页要报出来，页序号从 0 数（对外再 +1）", () => {
    const a = auditPptx(presXml(4), 4, slideMap(4, [1, 3]), fakeProbe);
    expect(a.missing).toBe(0);
    expect(a.faults.map((f) => f.index)).toEqual([1, 3]);
    expect(a.faults[0].path).toBe("ppt/slides/slide2.xml");
    expect(a.complete).toBe(false);
  });

  it("两种毛病并存时都要报（不能只报一种）", () => {
    const a = auditPptx(presXml(6), 4, slideMap(4, [0]), fakeProbe);
    expect(a.missing).toBe(2);
    expect(a.faults).toHaveLength(1);
    expect(a.complete).toBe(false);
  });

  it("⚠️ 合法的空白页（纯图片页 / 分隔页）不算坏页", () => {
    // 关键：判的是 XML 合法不合法，不是「有没有文字」。
    // `<p:sld></p:sld>` 里一个字都没有，但它是合法的 —— 不该报。
    const a = auditPptx(presXml(3), 3, slideMap(3), fakeProbe);
    expect(a.faults).toEqual([]);
    expect(a.complete).toBe(true);
  });

  it("解析出的比登记的还多时不 clamp（那是另一个 bug，别掩成「没丢」）", () => {
    const a = auditPptx(presXml(2), 3, slideMap(3), fakeProbe);
    expect(a.missing).toBe(0); // 不显示负数
    expect(a.parsed).toBe(3);
  });

  it("presentation.xml 数不出页数时（declared=0）不谎报丢页", () => {
    const a = auditPptx("", 5, slideMap(5), fakeProbe);
    expect(a.declared).toBe(0);
    expect(a.missing).toBe(0);
  });
});

describe("describeAudit", () => {  const said = {
    missing: (n: number, declared: number) => `丢 ${n}/${declared}`,
    broken: (pages: number[]) => `坏 ${pages.join(",")}`,
    andMore: (total: number) => ` 等 ${total} 页`,
  };

  it("完整时是 null（界面不该显示任何提示）", () => {
    const a = auditPptx(presXml(3), 3, slideMap(3), fakeProbe);
    expect(describeAudit(a, said)).toBeNull();
  });

  it("页序号对外从 1 数", () => {
    const a = auditPptx(presXml(3), 3, slideMap(3, [0]), fakeProbe);
    expect(describeAudit(a, said)).toBe("坏 1");
  });

  it("坏页超过 5 个时截断，并说总数", () => {
    const bad = [0, 1, 2, 3, 4, 5, 6];
    const a = auditPptx(presXml(7), 7, slideMap(7, bad), fakeProbe);
    const s = describeAudit(a, said);
    expect(s).toBe("坏 1,2,3,4,5 等 7 页");
  });

  it("丢页和坏页同时存在时用「；」连起来", () => {
    const a = auditPptx(presXml(6), 4, slideMap(4, [0]), fakeProbe);
    expect(describeAudit(a, said)).toBe("丢 2/6；坏 1");
  });
});

describe("explainPptxError", () => {
  const ZH = "文件不是有效的 pptx";

  it("⭐ zip 结构读不出来时加人话前缀（真机喂垃圾字节时就是这个报错）", () => {
    // 原样来自 JSZip，实测过
    const raw =
      "Can't find end of central directory : is this a zip file ? If it is, see https://stuk.github.io/jszip/...";
    const out = explainPptxError(raw, ZH);
    expect(out.startsWith(ZH)).toBe(true);
    // ⚠️ 原文必须留着：用户要能搜索、能贴给别人看
    expect(out).toContain("central directory");
  });

  it("认得出大小写变体", () => {
    for (const raw of ["Invalid ZIP", "End of Central Directory not found", "bad zip"]) {
      expect(explainPptxError(raw, ZH).startsWith(ZH)).toBe(true);
    }
  });

  it("别的错误原样透出（别乱贴标签）", () => {
    const raw = "Cannot read properties of null (reading 'childNodes')";
    expect(explainPptxError(raw, ZH)).toBe(raw);
  });
});
