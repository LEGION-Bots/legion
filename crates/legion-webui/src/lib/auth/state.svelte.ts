/**
 * **登录态**（issue #552）—— 本版**全是 mock**，一条 IPC 都没接。
 *
 * > 煊 2026-11-15：「这个登录页面我们先做个没接线的，点了就能进。」
 *
 * ## ⚠️⚠️ 这一整个文件的宿命是**被替换**
 *
 * 后端其实早就做完了（`crates/legion-ides/src/dgc_account.rs`，
 * `request_code` / `login` / `logout` / `access_token` 全在，cet 在真 dev server 上逐条实测过）。
 * 缺的是**前端 IPC 契约**，不是后端能力。
 *
 * ⇒ 这里的每个 mock 行为都是**临时的**。接真线时：
 *
 * | 本文件 | 将来 |
 * |---|---|
 * | `requestCode()` 立刻成功 | `ipc.call("authRequestCode", { identifier })` |
 * | `signIn()` 立刻成功 | `ipc.call("authLogin", { identifier, code })` |
 * | `signOut()` 只清内存 | `ipc.call("authLogout", {})`（会删 `~/.legion/session.toml`） |
 * | `load()` 读 sessionStorage | `ipc.call("authState", {})`（读 `session.toml` 的 refresh_token） |
 *
 * ## ⚠️ 为什么持久化用 sessionStorage 而不是 preferences.json
 *
 * `preferences.json` 是**用户资产**（换机器、备份都要带走的东西）。
 * 登录态是**设备级凭据** —— 跟 `dgc_account.rs` 模块头那条判据一致：
 * 「`~/.legion` 是用户资产，而登录态是设备级凭据（该删、绝不能跟着备份上云）」。
 *
 * ⇒ mock 也不能写进 preferences，否则将来真接线时要**先把假数据清出去**。
 * sessionStorage 随窗口关掉就没了，天然是一次性的。
 *
 * ## ⚠️ 本版**不模拟网络延迟、不模拟失败**
 *
 * 造一个假的 800ms loading 和假的「验证码错误」，会让 UI 为**不存在的错误形态**做设计，
 * 而且将来接真线时第一次真实报错仍然没被验过。
 * 本版只做**格式**校验（邮箱像不像邮箱、验证码 6 位），不做业务判断。
 */

/** 登录流程的阶段 */
export type AuthPhase = "email" | "code";

/**
 * 登录方式 —— **两条路，两个验证码**（煎 2026-11-15）。
 *
 * > 「我们是 邮箱 + 手机 两个验证码登录的。」
 *
 * ⚠️ **后端现在只有 email 一条**：
 * `dgc_account.rs::request_code()` 里路径写死 `/v1/auth/email/code`、
 * `channel` 写死 `"email"` —— 整个 crate 里搜不到任何 sms / phone 实现。
 *
 * 所以这个枚举在**当前**只影响 UI 和校验；真接线时要么后端补 phone，
 * 要么先只上 email、phone 那条留 disabled。
 *
 * ⚠️ 但 `login()` 那一步用的是 `identifier`（不分渠道），所以手机号登录
 *    **只有发码那一步缺**，后面的链路是现成的。
 */
export type AuthChannel = "email" | "phone";

/** 验证码位数（服务端 `POST /v1/auth/email/code` 回 `ttl: 300`） */
export const CODE_LENGTH = 6;

/**
 * 重发倒计时秒数。
 *
 * ⚠️ 服务端给的是 **验证码 5 分钟有效**（`ttl: 300`），那是「这个码多久过期」。
 * 60 秒是「多久能再要一条」—— 两件事，别混。
 */
export const RESEND_SECONDS = 60;

/**
 * 邮箱格式校验 —— **只判形状，不判真假**。
 *
 * ⚠️ 刻意的宽松：`a@b.c` 就过。做严格 RFC 5322 是自找麻烦，
 * 而且真正的校验在服务端（发不出去才知道）。
 * 这里唯一的作用是「别让用户点了按钮才被告知少打个 @」。
 */
export function isEmailShaped(v: string): boolean {
  const s = v.trim();
  if (s.length < 3 || s.length > 254) return false;
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(s);
}

/** 验证码形状校验：恰好 6 位数字 */
export function isCodeShaped(v: string): boolean {
  return new RegExp(`^\\d{${CODE_LENGTH}}$`).test(v.trim());
}

/**
 * 手机号形状校验 —— **只判形状，不判真假**。
 *
 * 接受：
 * - `13800138000`（11 位，1 开头）
 * - `+8613800138000` / `8613800138000`（带区号）
 * - 中间带空格/横线：`138 0013 8000` / `138-0013-8000`
 *
 * ⚠️ 只认中国大陆手机号形态（11 位 / 1 开头）。
 *    国际号留到真有人用时再说 —— 现在放宽成「任意数字」只会让“少打一位”
 *    这种真错误漏过去。真实能否发出，服务端说了算。
 */
export function isPhoneShaped(v: string): boolean {
  const digits = v.replace(/[\s\-()]/g, "");
  // 去掉 +86 / 86 前缀
  const body = digits.replace(/^\+?86/, "");
  return /^1\d{10}$/.test(body);
}

/**
 * 按渠道校验输入框里的东西。
 *
 * ⚠️ **一处定义** —— 提交、按钮可用性、错误文案都读它，
 *    别在组件里再写一份 `channel === "email" ? isEmailShaped : ...`
 *    （两份判断一定会分叉，然后出现「按钮亮了但提交报错」）。
 */
export function isIdentifierShaped(channel: AuthChannel, v: string): boolean {
  return channel === "email" ? isEmailShaped(v) : isPhoneShaped(v);
}

/**
 * 把用户敲的手机号洗干净（只留数字和开头的 `+`）。
 *
 * ⚠️ 只洗**空格和横线**这类分隔符，**不洗掉 `+`**：
 *    区号是它的一部分，抹了会让 `+8613800138000` 变成 `8613800138000`，
 *    后者也是合法写法，但改变了用户输入的东西 —— 不到必要时不动它。
 */
export function normalizePhoneInput(raw: string): string {
  return raw.replace(/[^\d+]/g, "").slice(0, 16);
}

/**
 * 把用户敲进来的验证码洗成「只留数字、最多 6 位」。
 *
 * ⚠️ 在 `oninput` 里用，而不是在提交时校验 —— 用户从邮件里复制
 * 「您的验证码是 123456」粘进来时，洗一遍能直接可用，而不是报错让他自己挑。
 */
export function normalizeCodeInput(raw: string): string {
  return raw.replace(/\D/g, "").slice(0, CODE_LENGTH);
}

/** mock 的登录态快照 */
export type MockSession = { identifier: string };

/**
 * 登录态的持久化能力。
 *
 * ⚠️ **为什么要抽成一层而不是直接调 `sessionStorage`**：
 * vitest 跑在 node 环境，根本没有 `sessionStorage` —— 直接在模块里用它，
 * 整套单测就只能在浏览器里跑（或者被迫装 jsdom）。
 * 而 legion 里 `avatar-prefs` / `figure-prefs` 早就是这个范式了，跟着走。
 */
export type AuthStorage = {
  read(): MockSession | null;
  write(s: MockSession | null): void;
};

const MOCK_KEY = "legion.mock-auth";

/**
 * 浏览器实现：`sessionStorage`。
 *
 * ⚠️ 用 sessionStorage 不用 preferences.json 的理由见文件头（登录态是**设备级凭据**，
 * 跟 `dgc_account.rs` 模块头那条判据一致）。
 */
export function sessionAuthStorage(): AuthStorage {
  return {
    read() {
      try {
        const raw = sessionStorage.getItem(MOCK_KEY);
        if (!raw) return null;
        const v = JSON.parse(raw) as unknown;
        if (
          typeof v === "object" &&
          v !== null &&
          typeof (v as MockSession).identifier === "string" &&
          (v as MockSession).identifier.length > 0
        ) {
          return v as MockSession;
        }
        return null;
      } catch {
        // 隐私模式 / 存储被禁 / node 环境 ⇒ 当作没登录，不阻塞启动
        return null;
      }
    },
    write(s) {
      try {
        if (s) sessionStorage.setItem(MOCK_KEY, JSON.stringify(s));
        else sessionStorage.removeItem(MOCK_KEY);
      } catch {
        /* 存不住就只在内存里活着 —— 不影响这一次使用 */
      }
    },
  };
}

/** 内存实现（单测用） */
export function memoryAuthStorage(initial: MockSession | null = null): AuthStorage {
  let v = initial;
  return {
    read: () => v,
    write: (s) => {
      v = s;
    },
  };
}

export function createAuthStore(storage: AuthStorage = sessionAuthStorage()) {
  /**
   * 登录态 —— **整个应用唯一的真相**。
   *
   * ⚠️ 别在别处再存一份 `isLoggedIn`：登录/退出要同步改两个地方，
   * 迟早有一处漏掉（然后就出现「登录页说没登录、侧栏显示着用户」）。
   */
  let signedIn = $state(false);
  /** 登录用的邮箱 / 手机号（未登录 = 空串） */
  let identifier = $state("");
  /** 当前选的是哪条路（邮箱 / 手机）—— 就在第一步的 tab 里切 */
  let channel = $state<AuthChannel>("email");
  /** 流程阶段（登录页内部用） */
  let phase = $state<AuthPhase>("email");
  /** 是否已经从存储读过一次（区分「还没读」和「读了但没有」） */
  let ready = $state(false);

  /** 启动时读一次 */
  function load(): void {
    const s = storage.read();
    if (s) {
      signedIn = true;
      identifier = s.identifier;
    }
    ready = true;
  }

  /** 切到邮箱/手机 —— 只影响第一步的输入形式 */
  function setChannel(next: AuthChannel): void {
    channel = next;
  }

  /**
   * 发送验证码（本版：立刻成功，只是把流程推到下一步）。
   *
   * ⚠️ 参数叫 `target` 不叫 `email` —— 手机号也要走这里。
   */
  function requestCode(target: string): void {
    identifier = target.trim();
    phase = "code";
  }

  /** 登录（本版：立刻成功） */
  function signIn(): void {
    signedIn = true;
    phase = "email";
    storage.write({ identifier });
  }

  /** 退出登录 ⇒ 回登录页 */
  function signOut(): void {
    signedIn = false;
    phase = "email";
    identifier = "";
    // ⚠️ 渠道**不重置** —— 它是个习惯，不是会话状态。
    //    上一回用手机登的，退出后默认还是手机（少点一次）。
    storage.write(null);
  }

  /** 换一个号码 / 邮箱重来 */
  function backToIdentifier(): void {
    phase = "email";
  }

  return {
    get signedIn() {
      return signedIn;
    },
    get identifier() {
      return identifier;
    },
    get channel() {
      return channel;
    },
    get phase() {
      return phase;
    },
    get ready() {
      return ready;
    },
    load,
    setChannel,
    requestCode,
    signIn,
    signOut,
    backToIdentifier,
  };
}

export type AuthStore = ReturnType<typeof createAuthStore>;

let singleton: AuthStore | null = null;

/** 全局单例（跟 `getAccountStore()` 同一个手法：全应用一份） */
export function getAuth(): AuthStore {
  singleton ??= createAuthStore();
  // ⚠️ 第一次取的时候就同步读一次 —— 不做成 async，是因为
  //    sessionStorage 是同步读的，而 `main.ts` 需要在 mount **之前**知道登录与否。
  if (!singleton.ready) singleton.load();
  return singleton;
}

/**
 * 给单测用的重置（**只该在测试里调**）。
 *
 * ⚠️ 单例存在是为了「全应用一份」，但测试之间需要干净的起点。
 */
export function resetAuthForTest(): void {
  singleton = null;
  sessionAuthStorage().write(null);
}
