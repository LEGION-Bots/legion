import { describe, expect, it } from "vitest";
import {
  CODE_LENGTH,
  RESEND_SECONDS,
  createAuthStore,
  isIdentifierShaped,
  isPhoneShaped,
  memoryAuthApi,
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

describe("store · 接真线之后的形状", () => {
  /**
   * ⚠️ 这些测试跑的是**真实 store 逻辑**，只把「和 Rust 说话」那一层换成内存实现。
   * 那正是 `AuthApi` 抽出来的理由（跟 `AuthStorage` 同一个手法）。
   */

  it("还没读完之前是未登录（安全默认）", () => {
    const api = memoryAuthApi({ signedIn: true, identifier: "x@y.com" });
    const auth = createAuthStore(api);
    // ⚠️ 还没 load ⇒ 界面绝不先把人放进主界面
    expect(auth.ready).toBe(false);
    expect(auth.signedIn).toBe(false);

    // load 之后才认磁盘上的事实
    return auth.load().then(() => {
      expect(auth.ready).toBe(true);
      expect(auth.signedIn).toBe(true);
      expect(auth.identifier).toBe("x@y.com");
    });
  });

  /**
   * ⭐⭐ **登录成功 ⇒ 账户信息必须重新读**。
   *
   * 这条是 2026-11-16 在浏览器里点出来的真 bug：
   * 登录成功后主界面切了，但**侧栏还写着「未登录」**。
   *
   * 原因：`auth.signedIn` 和 `account.info` 是两个独立的 $state，
   * Rust 侧 `invalidate_cache()` 只清了 Rust 那份缓存。
   *
   * ⚠️ 负向验证过：删掉 `signIn` 里的 `onAuthChanged()`，这条红。
   */
  it("⭐⭐ 登录成功要连带刷新账户信息（否则侧栏还说未登录）", async () => {
    let changes = 0;
    const auth = createAuthStore(memoryAuthApi(), () => changes++);
    await auth.load();

    await auth.requestCode("xuan@example.com");
    expect(changes).toBe(0); // 发码没换人，不该刷

    await auth.signIn("123456");
    expect(changes).toBe(1); // 换人了 ⇒ 余额/身份都变了
  });

  it("登出成功也要刷新账户信息", async () => {
    let changes = 0;
    const auth = createAuthStore(
      memoryAuthApi({ signedIn: true, identifier: "x@y.com" }),
      () => changes++,
    );
    await auth.load();
    const baseline = changes; // 启动读到已登录，load 里已经刷过一次

    await auth.signOut();
    expect(changes).toBe(baseline + 1);
  });

  it("⚠️ 登录**失败**不刷新（没换人，白打一次上游）", async () => {
    let changes = 0;
    const api = memoryAuthApi();
    api.failNext("login", "bad_code");
    const auth = createAuthStore(api, () => changes++);
    await auth.load();
    await auth.requestCode("xuan@example.com");

    await auth.signIn("000000");
    expect(changes).toBe(0);
  });

  it("走完「发码 → 登录」，登录态来自磁盘而不是自己编的", async () => {
    const api = memoryAuthApi();
    const auth = createAuthStore(api);
    await auth.load();

    expect(await auth.requestCode("xuan@example.com")).toBe(true);
    expect(auth.phase).toBe("code");
    expect(auth.identifier).toBe("xuan@example.com");
    // ⚠️ 发码 ≠ 登录
    expect(auth.signedIn).toBe(false);

    expect(await auth.signIn("123456")).toBe(true);
    expect(auth.signedIn).toBe(true);
    expect(auth.phase).toBe("email");

    // 真调了 Rust 两次，参数对
    expect(api.calls.map((c) => c.op)).toEqual(["state", "requestCode", "login", "state"]);
  });

  it("⭐ 发码失败 ⇒ **不进下一步**，也不起倒计时", async () => {
    const api = memoryAuthApi();
    api.failNext("requestCode", "network");
    const auth = createAuthStore(api);
    await auth.load();

    expect(await auth.requestCode("xuan@example.com")).toBe(false);
    // ⚠️ 进了下一步用户就会对着空验证码框等一条永远不来的短信
    expect(auth.phase).toBe("email");
    expect(auth.error).toBe("network");
  });

  it("登录失败把 reason 原样留在 store 里（界面按它选文案）", async () => {
    const api = memoryAuthApi();
    api.failNext("login", "bad_code");
    const auth = createAuthStore(api);
    await auth.load();
    await auth.requestCode("xuan@example.com");

    expect(await auth.signIn("000000")).toBe(false);
    expect(auth.signedIn).toBe(false);
    expect(auth.error).toBe("bad_code");
  });

  it("⭐⭐ 登出失败 ⇒ **界面仍算已登录**（本地 session 是故意保留的）", async () => {
    // ⚠️ 这是契约里写死的一条：Rust 侧网络失败会保留 session.toml，
    //    前端要是把界面切成登录页，用户会「下次启动又莫名登录着」。
    const api = memoryAuthApi({ signedIn: true, identifier: "x@y.com" });
    api.failNext("logout", "network");
    const auth = createAuthStore(api);
    await auth.load();
    expect(auth.signedIn).toBe(true);

    expect(await auth.signOut()).toBe(false);
    expect(auth.signedIn).toBe(true);
    expect(auth.identifier).toBe("x@y.com");
    expect(auth.error).toBe("network");
  });

  it("登出成功才清状态", async () => {
    const api = memoryAuthApi({ signedIn: true, identifier: "x@y.com" });
    const auth = createAuthStore(api);
    await auth.load();

    expect(await auth.signOut()).toBe(true);
    expect(auth.signedIn).toBe(false);
    expect(auth.identifier).toBe("");
    expect(api.remote.signedIn).toBe(false);
  });

  it("⭐ busy 期间的重复点击**不重复发请求**", async () => {
    // 判据：发码真会等 2-5 秒，用户连点三次 ⇒ 三封邮件。
    const api = memoryAuthApi();
    const auth = createAuthStore(api);
    await auth.load();

    const first = auth.requestCode("xuan@example.com");
    const second = auth.requestCode("xuan@example.com"); // busy 中，应被挡掉
    expect(await second).toBe(false);
    expect(await first).toBe(true);

    expect(api.calls.filter((c) => c.op === "requestCode")).toHaveLength(1);
  });

  it("渠道传给 Rust 的是 **sms**（不是 phone）", async () => {
    const api = memoryAuthApi();
    const auth = createAuthStore(api);
    await auth.load();
    auth.setChannel("sms");

    await auth.requestCode("13800138000");
    const req = api.calls.find((c) => c.op === "requestCode");
    expect(req?.args[0]).toBe("sms");
  });

  it("⚠️ 退出登录**不重置**渠道（习惯，不是会话状态）", async () => {
    const api = memoryAuthApi();
    const auth = createAuthStore(api);
    await auth.load();
    auth.setChannel("sms");
    await auth.requestCode("13800138000");
    await auth.signIn("123456");
    await auth.signOut();

    expect(auth.signedIn).toBe(false);
    expect(auth.identifier).toBe("");
    expect(auth.channel).toBe("sms"); // 上次用手机，这次默认还是手机
  });

  it("换一个号码只退一步，不退出登录", async () => {
    const api = memoryAuthApi();
    const auth = createAuthStore(api);
    await auth.load();
    await auth.requestCode("xuan@example.com");

    auth.backToIdentifier();
    expect(auth.phase).toBe("email");
    // ⚠️ 标识留着：用户点回来时输入框里还是原来那个
    expect(auth.identifier).toBe("xuan@example.com");
  });

  it("邮箱首尾空格会被吃掉（粘贴常见）", async () => {
    const api = memoryAuthApi();
    const auth = createAuthStore(api);
    await auth.load();
    await auth.requestCode("  xuan@example.com  ");
    expect(auth.identifier).toBe("xuan@example.com");
  });

  it("⚠️ 读登录态炸了（IPC 没注册）⇒ 按未登录降级，不白屏", async () => {
    const api = {
      ...memoryAuthApi(),
      state: async () => {
        throw new Error("command not found");
      },
    };
    const auth = createAuthStore(api);
    await auth.load();
    expect(auth.ready).toBe(true);
    expect(auth.signedIn).toBe(false);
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
    expect(isIdentifierShaped("sms", "13800138000")).toBe(true);
    expect(isIdentifierShaped("sms", "a@b.co")).toBe(false);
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

describe("倒计时常量", () => {
  it("重发 60 秒 —— 跟服务端「验证码 5 分钟有效」是两件事", () => {
    // ⚠️ 这条断言看着傻，但它钉住一个容易搞混的区分：
    //    RESEND_SECONDS 是「多久能再要一条」，不是「这条多久过期」。
    //    改它之前先想清楚改的是哪一个。
    expect(RESEND_SECONDS).toBe(60);
    expect(CODE_LENGTH).toBe(6);
  });
});
