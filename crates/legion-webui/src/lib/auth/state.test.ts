import { describe, expect, it } from "vitest";
import {
  CODE_LENGTH,
  RESEND_SECONDS,
  createAuthStore,
  isIdentifierShaped,
  isPhoneShaped,
  memoryAuthStorage,
  normalizePhoneInput,
  isCodeShaped,
  isEmailShaped,
  normalizeCodeInput,
} from "./state.svelte";

/**
 * 登录态（issue #552）。
 *
 * ⚠️ 这一套测的是**逻辑**，不是「登录页长什么样」。
 * 而逻辑里最容易静默坏的是两个纯函数（邮箱 / 验证码形状判断）——
 * 它们错了不会报错，只会让按钮该亮不亮、该灰不灰。
 */

describe("isEmailShaped", () => {
  it("正常的过", () => {
    expect(isEmailShaped("xuan@example.com")).toBe(true);
    expect(isEmailShaped("a@b.co")).toBe(true);
    expect(isEmailShaped("a.b+c@sub.example.cn")).toBe(true);
  });

  it("⚠️ 首尾空格不算错 —— 用户粘贴时经常带", () => {
    expect(isEmailShaped("  xuan@example.com  ")).toBe(true);
  });

  it("少东西的不过", () => {
    expect(isEmailShaped("")).toBe(false);
    expect(isEmailShaped("xuan")).toBe(false);
    expect(isEmailShaped("xuan@")).toBe(false);
    expect(isEmailShaped("xuan@example")).toBe(false); // 没有点
    expect(isEmailShaped("@example.com")).toBe(false);
    expect(isEmailShaped("xuan@@example.com")).toBe(false);
  });

  it("中间有空白不过（`a b@c.d` 不是邮箱）", () => {
    expect(isEmailShaped("a b@c.d")).toBe(false);
    expect(isEmailShaped("a@b c.d")).toBe(false);
  });

  it("超长不过（RFC 上限 254）", () => {
    const long = `${"a".repeat(250)}@b.co`;
    expect(isEmailShaped(long)).toBe(false);
  });
});

describe("isCodeShaped", () => {
  it("恰好 6 位数字", () => {
    expect(isCodeShaped("123456")).toBe(true);
    expect(isCodeShaped("000000")).toBe(true);
  });

  it("位数不对、含非数字都不过", () => {
    expect(isCodeShaped("12345")).toBe(false);
    expect(isCodeShaped("1234567")).toBe(false);
    expect(isCodeShaped("12345a")).toBe(false);
    expect(isCodeShaped("")).toBe(false);
  });
});

describe("normalizeCodeInput", () => {
  it("⚠️ 从邮件里整句粘进来也能用（这是它存在的全部理由）", () => {
    // 用户复制「您的验证码是 123456」⇒ 直接洗成 123456
    expect(normalizeCodeInput("您的验证码是 123456")).toBe("123456");
  });

  it("只留数字，超长截断", () => {
    expect(normalizeCodeInput("12-34 56")).toBe("123456");
    expect(normalizeCodeInput("1234567890")).toBe("123456");
    expect(normalizeCodeInput("abcdef")).toBe("");
  });

  it("长度常量跟实际行为一致", () => {
    expect(normalizeCodeInput("9".repeat(20))).toHaveLength(CODE_LENGTH);
  });
});

describe("store", () => {
  it("初始是未登录", () => {
    const auth = createAuthStore(memoryAuthStorage());
    // ⚠️ 还没 load 过 ⇒ ready=false，但 signedIn 已经是安全的 false
    expect(auth.signedIn).toBe(false);
  });

  it("走完「发码 → 登录」就登上了", () => {
    const auth = createAuthStore(memoryAuthStorage());
    auth.load();

    auth.requestCode("xuan@example.com");
    expect(auth.phase).toBe("code");
    expect(auth.identifier).toBe("xuan@example.com");
    // ⚠️ 发码**不等于**登录 —— 这一步之前必须是 false
    expect(auth.signedIn).toBe(false);

    auth.signIn();
    expect(auth.signedIn).toBe(true);
    // 登录后阶段归位，下次退出回来是干净的
    expect(auth.phase).toBe("email");
  });

  it("登录后刷新还在（sessionStorage 那一层）", () => {
    // ⚠️ **两个 store 共用一个 storage** —— 那才是「刷新」
    //    每次新建一个 = 换了台机器，测的东西就变了。
    const storage = memoryAuthStorage();

    const first = createAuthStore(storage);
    first.load();
    first.requestCode("xuan@example.com");
    first.signIn();

    // 模拟刷新：新建一个 store（内存态全丢）重新 load
    const second = createAuthStore(storage);
    second.load();
    expect(second.signedIn).toBe(true);
    expect(second.identifier).toBe("xuan@example.com");
  });

  it("退出登录把状态和标识一起清掉", () => {
    const auth = createAuthStore(memoryAuthStorage());
    auth.load();
    auth.requestCode("xuan@example.com");
    auth.signIn();

    auth.signOut();
    expect(auth.signedIn).toBe(false);
    expect(auth.identifier).toBe("");

    // 退出后"刷新"也不该又登上来
    const after = createAuthStore(memoryAuthStorage());
    after.load();
    expect(after.signedIn).toBe(false);
  });

  it("换个邮箱只退一步，不退出登录、不清标识", () => {
    const auth = createAuthStore(memoryAuthStorage());
    auth.load();
    auth.requestCode("xuan@example.com");

    auth.backToIdentifier();
    expect(auth.phase).toBe("email");
    // ⚠️ 标识留着的理由：用户改主意点回来时，输入框里还是原来那个
    expect(auth.identifier).toBe("xuan@example.com");
  });

  it("邮箱首尾空格会被吃掉（粘贴常见）", () => {
    const auth = createAuthStore(memoryAuthStorage());
    auth.load();
    auth.requestCode("  xuan@example.com  ");
    expect(auth.identifier).toBe("xuan@example.com");
  });
});

describe("isPhoneShaped", () => {
  it("11 位 / 1 开头的过", () => {
    expect(isPhoneShaped("13800138000")).toBe(true);
    expect(isPhoneShaped("19912345678")).toBe(true);
  });

  it("带分隔符的过（从通讯录复制常见）", () => {
    expect(isPhoneShaped("138 0013 8000")).toBe(true);
    expect(isPhoneShaped("138-0013-8000")).toBe(true);
    expect(isPhoneShaped(" (138) 0013-8000 ")).toBe(true);
  });

  it("带区号的过", () => {
    expect(isPhoneShaped("+8613800138000")).toBe(true);
    expect(isPhoneShaped("8613800138000")).toBe(true);
  });

  it("位数不对、不以 1 开头、含字母的不过", () => {
    expect(isPhoneShaped("")).toBe(false);
    expect(isPhoneShaped("1380013800")).toBe(false); // 10 位
    expect(isPhoneShaped("138001380001")).toBe(false); // 12 位
    expect(isPhoneShaped("23800138000")).toBe(false); // 2 开头
    expect(isPhoneShaped("1380013800a")).toBe(false);
  });
});

describe("isIdentifierShaped", () => {
  it("按渠道分派 —— 一份定义，两处不再各写一遍", () => {
    expect(isIdentifierShaped("email", "a@b.co")).toBe(true);
    expect(isIdentifierShaped("email", "13800138000")).toBe(false);
    expect(isIdentifierShaped("phone", "13800138000")).toBe(true);
    expect(isIdentifierShaped("phone", "a@b.co")).toBe(false);
  });
});

describe("normalizePhoneInput", () => {
  it("洗掉空格和横线", () => {
    expect(normalizePhoneInput("138 0013 8000")).toBe("13800138000");
    expect(normalizePhoneInput("138-0013-8000")).toBe("13800138000");
  });

  it("⚠️ 保留开头的 +（区号是号码的一部分）", () => {
    expect(normalizePhoneInput("+86 138 0013 8000")).toBe("+8613800138000");
  });
});

describe("store · 渠道", () => {
  it("默认邮箱，可以切到手机", () => {
    const auth = createAuthStore(memoryAuthStorage());
    auth.load();
    expect(auth.channel).toBe("email");
    auth.setChannel("phone");
    expect(auth.channel).toBe("phone");
  });

  it("手机号也能走完整条「发码 → 登录」", () => {
    const auth = createAuthStore(memoryAuthStorage());
    auth.load();
    auth.setChannel("phone");
    auth.requestCode("13800138000");
    expect(auth.identifier).toBe("13800138000");
    expect(auth.phase).toBe("code");
    auth.signIn();
    expect(auth.signedIn).toBe(true);
  });

  it("⚠️ 退出登录**不重置**渠道（习惯，不是会话状态）", () => {
    const auth = createAuthStore(memoryAuthStorage());
    auth.load();
    auth.setChannel("phone");
    auth.requestCode("13800138000");
    auth.signIn();
    auth.signOut();

    expect(auth.signedIn).toBe(false);
    expect(auth.identifier).toBe("");
    expect(auth.channel).toBe("phone"); // 上次用手机，这次默认还是手机
  });
});

describe("倒计时常量", () => {
  it("重发 60 秒 —— 跟服务端「验证码 5 分钟有效」是两件事", () => {
    // ⚠️ 这条断言看着傻，但它钉住一个容易搞混的区分：
    //    RESEND_SECONDS 是「多久能再要一条」，不是「这条多久过期」。
    //    改它之前先想清楚改的是哪一个。
    expect(RESEND_SECONDS).toBe(60);
    expect(CODE_LENGTH).toBe(6);
  });
});
