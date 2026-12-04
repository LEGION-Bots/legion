/**
 * ⭐ **充值下单失败那一屏的几句话不能互相打架**（#1365）。
 *
 * ## 背景：同一屏上曾经有三张嘴
 *
 * `createError` 阶段同时渲染了：
 *
 * | 来源 | 例子 |
 * |---|---|
 * | 服务端原话（`payErrorMessage`） | 「档位 starter 不在你所在的区域出售（请刷新价目表后重试）」 |
 * | `notCharged` | 「钱没有被扣，**可以稍后重试**」 |
 * | `cannotRetry` | 「重试也没用」 |
 *
 * 后两句在同一屏、说相反的事 —— 是 ten 在 #1365 里指出来的那半（他只看到
 * 服务端原话和 `cannotRetry` 打架，`notCharged` 里还藏着第三句）。
 *
 * ## 第二次栽在同一个坑（同一天，方向反过来）
 *
 * 第一版的修法是把建议全塞进 `cannotRetry`，尾巴上写「关掉重新打开会重新
 * 拉取价目表」。ten 指出：那个建议只对 **400** 成立，对 **409**（收银页未开放）
 * 是空动作 —— 重开后 `/plans` 返回的还是那四档（`/plans` 不看运营开关），重传还是 409。
 * 我用「时间不是解药」的理由删掉了「晚点再来」，转头又写了一个「重开不是解药」
 * 的场景里也成立不了的动作。**同一个病：让一句话对两种情形同时为真。**
 *
 * 又一轮更正（ten）：400 下面**不是只有跨区域一种** —— dgc 下单路径今天有两个子类，
 * `UnknownPlanError`（档位不存在）和 `PlanNotAvailableError`（不在本区域），将来还可能新增。
 * 所以下面第 3 条断言绑的是**整个 400 类**（行为口径：请求本身说不通、重发不变但重拉能换掉输入），
 * 不是「跨区域那一种」—— 后者会随 dgc 变动失效。
 *
 * 所以现在按 `payErrorAction` 分成四支，每句话只在它自己那支渲染。
 *
 * ## 判据为什么落在这里，而不是落在一个渲染测试里
 *
 * 界面那一层没有 jsdom（仓里就没装），渲染断言跑不了。但**冲突的成因不在
 * 渲染，在文案的分工**：一句通用文案想同时对「网络抖了」「区域不对了」
 * 「收银页没开」都成立，就不可能。
 *
 * ⇒ 判据是**分工**，用否定式断言钉住：
 * 1. `notCharged` 只陈述事实，不许带任何建议；
 * 2. `cannotRetry`（giveUp：409 / 422）**不许带任何建议动作** —— 既不承诺
 *    「等一等会好」（只对 409 成立），也不给「关掉重开」（只对 400 成立）；
 * 3. `refreshPlans`（整个 400 类）才许提「重开 / 价目表」—— **反向断言**：
 *    这条建议不能悄悄消失，否则 400 又变回死巷；
 * 4. 四种结论各有一句话，互不等同。
 *
 * ## 2026-12-04 又加了一层：退款口径的**单一事实源**
 *
 * 煊拍板把 legion 自己那句「退款请邮件协商」**整个删掉** —— 因为 dgc `/pay` 的
 * 必勾同意框（两支都有）已经在付钱之前把同一句话给了用户，两处各写一份
 * 「总要对齐这个特麻烦」，而**对不齐的时候不会报错**。
 *
 * ⇒ 判据不跟着删、而是**改宽**：
 * 5. 整个 `topup` 命名空间（zh + en，含函数返回值）不许出现「不可退款 / 不支持退款 /
 *    non-refundable」这类无例外的绝对句；
 * 6. 说了「邮件 / email」就必须带 `@`（legion 是独立客户端，用户可能从没进过站点）；
 * 7. `refundNote` 这个 key 不许回来 —— 绊线，防「把第二份事实源又支起来」。
 *
 * ## 2026-12-04 再一层：退款是**人的操作**，不是代码事实
 *
 * 煊：「我们不支持自动退款，走的都是我们手动处理。怎么处理只是我们的操作问题而已，
 * 不是逻辑问题。」⇒ 客户端不能替操作员背书「积分已经怎么处理了」——
 * 我上一稿写的「相应积分已冲正」就是这种背错（跟原稿的「1–3 个工作日原路退回」
 * 是同一个病，只是换了对象）。
 *
 * 8. `refundedDesc` 不许断言积分处理结果（冲正 / 扣回 / reversed）。
 *
 * ⚠️ 这些是**底线**，不是完整规格：它们拦「把两种情形合回一句话」，
 * 拦不住「写了一句新的错话」。全文案的正误还得人读。
 */

import { describe, expect, it } from "vitest";

import { en } from "./messages/en";
import { zh } from "./messages/zh";

describe("topup 报错文案的分工（#1365）", () => {
  it("notCharged 只陈述事实 —— 不带「重试 / 稍后 / 晚点」这类建议", () => {
    // 这句话对所有错误类型都渲染（含 giveUp），带上建议就必与其中一类矛盾。
    expect(zh.topup.notCharged).not.toMatch(/重试|稍后|晚点|再试/);
    expect(en.topup.notCharged).not.toMatch(/retry|try again|later|again/i);
  });

  it("cannotRetry（409 / 422）不带任何建议动作", () => {
    // 「晚点再来」只对 409 成立、对 400 是假的；「关掉重开」只对 400 成立、
    // 对 409 是假的。giveUp 这一支两种情况都收，所以两个都不许写。
    expect(zh.topup.cannotRetry).not.toMatch(/晚点|稍后|过一会|等一会|重新打开|重开|刷新/);
    expect(en.topup.cannotRetry).not.toMatch(/later|in a while|soon|reopen|re-open|refresh/i);
  });

  it("refreshPlans（整个 400 类）才提「重开重拉价目表」，且不点具体病因", () => {
    // 反向断言：这条建议不能消失，否则 400 又变回死巷。
    expect(zh.topup.refreshPlans).toMatch(/重新打开|重开/);
    expect(zh.topup.refreshPlans).toMatch(/价目表/);
    expect(en.topup.refreshPlans).toMatch(/reopen|re-open/i);
    expect(en.topup.refreshPlans).toMatch(/plans/i);

    // ⭐ 反向的“反向”：文案只能保证对**所有** 400 子类为真。dgc 下单路径今天有
    //    `UnknownPlanError`（档位不存在）和 `PlanNotAvailableError`（不在本区域），
    //    把「换过网络 / 区域」写进文案，就对前一个子类是无关噪声。而那又是 dgc 侧的
    //    枚举，会随它新增子类而失效 —— 所以判据绑行为，不绑病因。
    expect(zh.topup.refreshPlans).not.toMatch(/网络|VPN|区域/);
    expect(en.topup.refreshPlans).not.toMatch(/network|VPN|region/i);
  });

  it("四种结论各有一句话，且互不等同（不许悄悄合回一句）", () => {
    for (const m of [zh, en]) {
      const quartet = [
        m.topup.canRetry,
        m.topup.cannotRetry,
        m.topup.refreshPlans,
        m.topup.needRelogin,
      ];
      expect(new Set(quartet).size).toBe(4);
      for (const s of quartet) expect(s.trim().length).toBeGreaterThan(0);
    }
  });

  it("付款按钮不点名收银台（选档那一刻通道本来就不确定）", () => {
    // ⭐ 判据是「**通道名不能在不知道通道的时候出现**」，不是「不许写支付宝」。
    //
    // dgc 的 `/plans` 不带 `gateway`（它只在订单 `OrderOut` 上）：
    // `intl → paddle` 是固定表，`cn` 走配置（`payment_gateway`，dev=fake / 生产=alipay）。
    // ⇒ 「cn = 支付宝」是**配置现状**，不是契约。
    //
    // 另一个理由更硬：海外用户拿到的是 `$5`，旁边一个「用支付宝支付」是写死的谎。
    const named = /支付宝|微信|银联|Alipay|WeChat|UnionPay|Paddle|PayPal/i;
    expect(zh.topup.payAction).not.toMatch(named);
    expect(en.topup.payAction).not.toMatch(named);
    // 带金额那支同样不许（别把通道名塞进 `支付 $5` 里）。
    expect(zh.topup.payWith("$5")).not.toMatch(named);
    expect(en.topup.payWith("$5")).not.toMatch(named);
  });

  it("退款口径不写绝对否定句（条款 4.3 有例外，别把例外也否了）", () => {
    // 以前是「购买积分不可退款」/ "non-refundable"，而站点 `terms.html` 4.3
    // 是两行：不支持退款 ＋ 「如因我们的原因按比例退未消耗部分」。
    //
    // ⚠️ 2026-12-04 煊拍板**整个删掉**那条文案（退款信息由 dgc `/pay` 的必勾
    //    同意框在付钱之前给出），但判据不跟着删 —— 它防的是「谁又往别处写一句」，
    //    而不是只盯那一个 key。所以改成**扫整个 `topup` 命名空间**。
    //
    // 钉在**词**上而不是整句上：下一任可以随便改措辞，只要不再回到「无例外地宣称不退」。
    const absolute = /不可退款|不支持退款|non-?refundable/i;
    const all = allTopupStrings();

    // 尺子先自证不是空跑：摊平结果太少就是递归写错了（写错了会「全绿但什么都没查」）。
    // 2026-12-04 实测两种语言共 146 条。阈值写 100 而不是 146：正常增删文案不该误报，
    // 但丢一整门语言、或新加一层嵌套没被递归进，都会立刻红。
    expect(all.length, "摊平结果太少 —— 递归可能写错了，这条判据是空跑的").toBeGreaterThan(100);

    for (const [path, s] of all) {
      expect(s, `${path}: 退款被写成了没有例外的绝对句`).not.toMatch(absolute);
    }
  });

  it("说了邮件就必须给地址（legion 是独立客户端，没有站点可点）", () => {
    // 这一屏是付费界面，但用户可能从没打开过 digitego.cn ——
    // 单纯一句「邮件协商」对他就是个**找不到入口的指示**。
    // 同一个坑以前有两处：`refundedContact` 的「请联系客服」（legion 里根本没有
    // 客服入口）、`unknownDontPay` 的「或联系客服」—— 后者已于同一天改成邮箱。
    for (const [path, s] of allTopupStrings()) {
      if (/邮件|email/i.test(s)) {
        expect(s, `${path}: 说了邮件却没给地址`).toMatch(/@/);
      }
    }
  });

  it("退款结果屏不断言积分处理结果（退款是人工处理，不是代码事实）", () => {
    // 煊 2026-12-04：「我们不支持自动退款，走的都是我们手动处理。怎么处理只是我们的
    // 操作问题而已，不是逻辑问题。」
    //
    // ⚠️ 这条防的是**我自己**犯过的错：原稿说「1–3 个工作日原路退回」（一个我们执行不了
    //    的流程），我改成「相应积分已冲正」—— 换了个对象，还是替别人的动作背书。
    //    谁退多少、扣不扣积分，是操作员当时的决定；legion 拿不到这个事实
    //    （dgc 全仓没有代码写 `refunded`，`PaymentGateway` 也没有渠道退款）。
    //
    // 钉在**词**上：只要不再宣称「积分已经被怎么处理了」，措辞随便改。
    const asserted = /冲正|已扣回|已扣减|已清零|reversed|clawed back|deducted/i;
    expect(zh.topup.refundedDesc()).not.toMatch(asserted);
    expect(en.topup.refundedDesc()).not.toMatch(asserted);
  });

  it("退款政策不再由客户端声明 —— 那个落点只有 dgc /pay 一份", () => {
    // ⭐ 不是「没人渲染的死键」判据（那种键删了无所谓），是**第二份事实源**判据：
    //    同一句对外承诺写在两处，靠人工对齐，而**对不齐的时候不会报错**。
    //    煊 2026-12-04：「官网和 legion 总要对齐这个特麻烦。」
    //
    // ⚠️ 这是绊线不是证明：它只能拦「把 key 原样加回来」，拦不住「换一个 key
    //    写同一句」。后者靠上面那条绝对句判据 + 人读。
    expect(Object.keys(zh.topup)).not.toContain("refundNote");
    expect(Object.keys(en.topup)).not.toContain("refundNote");
  });
});

/**
 * 把两种语言里 `topup` 下**所有用户看得见的字符串**摊平。
 *
 * 函数用样本参数调一次 —— 参数只影响金额/单位这类插值，不影响「有没有承诺退款」。
 * 递归到底（含将来新增的嵌套组），否则新加一层就会默默不被扫到。
 */
function allTopupStrings(): [string, string][] {
  const out: [string, string][] = [];
  const walk = (v: unknown, path: string): void => {
    if (typeof v === "string") out.push([path, v]);
    else if (typeof v === "function") {
      out.push([path, String((v as (...a: unknown[]) => unknown)("¥0.10", 1, 1))]);
    } else if (v && typeof v === "object") {
      for (const [k, x] of Object.entries(v)) walk(x, `${path}.${k}`);
    }
  };
  walk(zh.topup, "zh.topup");
  walk(en.topup, "en.topup");
  return out;
}
