// ⚠️ 本仓库**没装 `@types/node`**（项目既有取舍，同 `bubble-css.test.ts`）——
//    运行时没问题，只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { formatDuration, parseVideoUrl } from "./video-embed";

/**
 * `parseVideoUrl` 是这个功能**唯一的安全边界**（#719）。
 *
 * 判据一句话：**它的返回值里，embedUrl 只能由「白名单常量域名 + 校验过的 id」
 * 拼成**。所以下面每一条都在问同一件事 ——
 *
 * > 一个攻击者可控的字符串，能不能走到 `iframe.src` 里？
 *
 * ⚠️ 全是**负向**用例才是重点。正例绿了只说明「能认出来」，
 * 负例绿了才说明「认不出的那些**真的**认不出」。
 */

/** embedUrl 的 origin 必须落在这两个之一 —— 这是所有用例的公共断言。 */
const ALLOWED_EMBED_ORIGINS = ["https://www.youtube-nocookie.com", "https://player.bilibili.com"];

function embedOrigin(ref: { embedUrl: string }): string {
  return new URL(ref.embedUrl).origin;
}

describe("parseVideoUrl · 认得出的（正例）", () => {
  it("bilibili BV 号", () => {
    const ref = parseVideoUrl("https://www.bilibili.com/video/BV1xx411c7mD");
    expect(ref).not.toBeNull();
    expect(ref!.provider).toBe("bilibili");
    expect(ref!.id).toBe("BV1xx411c7mD");
    expect(ref!.embedUrl).toContain("bvid=BV1xx411c7mD");
    expect(embedOrigin(ref!)).toBe("https://player.bilibili.com");
  });

  it("bilibili av 号 —— player 要的是数字 aid，不带 `av` 前缀", () => {
    const ref = parseVideoUrl("https://www.bilibili.com/video/av170001");
    expect(ref).not.toBeNull();
    expect(ref!.embedUrl).toContain("aid=170001");
    expect(ref!.embedUrl).not.toContain("av170001");
  });

  it("bilibili 分P —— `?p=2` 进 embed，且只收数字", () => {
    const ref = parseVideoUrl("https://www.bilibili.com/video/BV1xx411c7mD?p=2");
    expect(ref).not.toBeNull();
    expect(ref!.embedUrl).toContain("&p=2");
  });

  it("bilibili 分P 非法 ⇒ 回落到 p=1（不是拒绝整条链接）", () => {
    const ref = parseVideoUrl("https://www.bilibili.com/video/BV1xx411c7mD?p=abc");
    expect(ref).not.toBeNull();
    expect(ref!.embedUrl).toContain("&p=1");
  });

  it("YouTube /watch?v=", () => {
    const ref = parseVideoUrl("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
    expect(ref).not.toBeNull();
    expect(ref!.provider).toBe("youtube");
    expect(ref!.id).toBe("dQw4w9WgXcQ");
    expect(embedOrigin(ref!)).toBe("https://www.youtube-nocookie.com");
  });

  it("YouTube 短链 youtu.be（带 t= 参数）", () => {
    const ref = parseVideoUrl("https://youtu.be/dQw4w9WgXcQ?t=30");
    expect(ref).not.toBeNull();
    expect(ref!.id).toBe("dQw4w9WgXcQ");
  });

  it("YouTube /shorts/（用户从手机端复制的就是这个形状）", () => {
    const ref = parseVideoUrl("https://www.youtube.com/shorts/dQw4w9WgXcQ");
    expect(ref).not.toBeNull();
    expect(ref!.id).toBe("dQw4w9WgXcQ");
  });

  it("http 也认（老链接），但 embed 一律走 https", () => {
    const ref = parseVideoUrl("http://www.bilibili.com/video/BV1xx411c7mD");
    expect(ref).not.toBeNull();
    expect(ref!.embedUrl.startsWith("https://")).toBe(true);
  });
});

describe("parseVideoUrl · 认不出的（⚠️ 负例才是重点）", () => {
  /**
   * ⭐ 这一组是「host 判定不能用 `endsWith`」的**证据**。
   *
   * ```ts
   * "xbilibili.com".endsWith("bilibili.com")   // true  ← 会中招
   * ```
   * 如果用 `endsWith` 判，下面第一条会返回一个**非空**结果，
   * 而攻击者就能让 `iframe.src` 指向自己的域名（钓鱼 / XSS 入口）。
   */
  it("⚠️ xbilibili.com —— `endsWith` 会中招的那一个", () => {
    expect(parseVideoUrl("https://xbilibili.com/video/BV1xx411c7mD")).toBeNull();
  });

  it("bilibili.com.evil.com —— 前缀是白名单的子域也不认", () => {
    expect(parseVideoUrl("https://bilibili.com.evil.com/video/BV1xx411c7mD")).toBeNull();
  });

  it("evilbilibili.com", () => {
    expect(parseVideoUrl("https://evilbilibili.com/video/BV1xx411c7mD")).toBeNull();
  });

  it("⚠️ javascript: —— 协议闸", () => {
    expect(parseVideoUrl("javascript:alert(1)")).toBeNull();
  });

  it("⚠️ data: —— 协议闸（`new URL` 能解析它，别以为会抛）", () => {
    expect(parseVideoUrl("data:text/html,<script>alert(1)</script>")).toBeNull();
  });

  it("file: —— 本地文件不是视频站", () => {
    expect(parseVideoUrl("file:///C:/x/BV1xx411c7mD.html")).toBeNull();
  });

  it("带端口 ⇒ 不是那个服务（或是在伪装它）", () => {
    expect(parseVideoUrl("https://www.bilibili.com:8080/video/BV1xx411c7mD")).toBeNull();
  });

  /**
   * ⚠️ **明确不支持**，不是漏掉：短链要发 HTTP 请求才能拿到真地址，
   * 而客户端在这里不该做网络请求（同 click-to-load 的判据）。
   * 这条测试的作用是**把这个取舍钉住** —— 哪天有人「顺手支持一下」，
   * 会先红一次，被迫想清楚要不要为它开口子。
   */
  it("b23.tv 短链 —— 明确不支持（会降级成普通链接）", () => {
    expect(parseVideoUrl("https://b23.tv/abcdefg")).toBeNull();
  });

  it("bilibili 非视频路径（专栏 / 动态 / 首页）", () => {
    expect(parseVideoUrl("https://www.bilibili.com/read/cv123456")).toBeNull();
    expect(parseVideoUrl("https://www.bilibili.com/")).toBeNull();
    expect(parseVideoUrl("https://space.bilibili.com/123")).toBeNull();
  });

  it("BV 号格式不对（长度 / 非法字符 `0` `O` `I` `l`）", () => {
    expect(parseVideoUrl("https://www.bilibili.com/video/BV1xx411c7m")).toBeNull();
    expect(parseVideoUrl("https://www.bilibili.com/video/BV0xx411c7mD")).toBeNull();
    expect(parseVideoUrl("https://www.bilibili.com/video/BVlxx411c7mD")).toBeNull();
  });

  it("YouTube id 不是 11 位", () => {
    expect(parseVideoUrl("https://www.youtube.com/watch?v=short")).toBeNull();
    expect(parseVideoUrl("https://youtu.be/")).toBeNull();
  });

  it("YouTube 非视频路径（频道 / 播放列表 / 首页）", () => {
    expect(parseVideoUrl("https://www.youtube.com/@someone")).toBeNull();
    expect(parseVideoUrl("https://www.youtube.com/playlist?list=PL123")).toBeNull();
    expect(parseVideoUrl("https://www.youtube.com/")).toBeNull();
  });

  it("普通网页 / 空串 / 相对路径", () => {
    expect(parseVideoUrl("https://example.com/video/BV1xx411c7mD")).toBeNull();
    expect(parseVideoUrl("")).toBeNull();
    expect(parseVideoUrl("   ")).toBeNull();
    expect(parseVideoUrl("/video/BV1xx411c7mD")).toBeNull();
  });
});

describe("parseVideoUrl · embedUrl 不携带原 URL 的杂物", () => {
  /**
   * ⭐ 单子的安全边界：原 URL 里除了（校验过的）id 和（纯数字的）分P，
   * **一个字都不该进 embedUrl**。分享链里的追踪参数是现成的载体 ——
   * 它们会把「别人转发的那条链」的身份带进我们的 iframe 请求。
   */
  it("bilibili 的 spm_id_from / vd_source 全部丢弃", () => {
    const ref = parseVideoUrl(
      "https://www.bilibili.com/video/BV1xx411c7mD?spm_id_from=333.999.0.0&vd_source=deadbeef&p=2",
    );
    expect(ref).not.toBeNull();
    expect(ref!.embedUrl).not.toContain("spm_id_from");
    expect(ref!.embedUrl).not.toContain("vd_source");
    expect(ref!.embedUrl).not.toContain("deadbeef");
    expect(ref!.embedUrl).toContain("&p=2");
  });

  it("YouTube 的 si / feature 丢弃", () => {
    const ref = parseVideoUrl("https://youtu.be/dQw4w9WgXcQ?si=trackme&feature=share");
    expect(ref).not.toBeNull();
    expect(ref!.embedUrl).not.toContain("si=");
    expect(ref!.embedUrl).not.toContain("trackme");
    expect(ref!.embedUrl).not.toContain("feature=");
  });

  it("⭐ 每条正例的 embedUrl 都落在白名单 origin 上（这是断言重点）", () => {
    const urls = [
      "https://www.bilibili.com/video/BV1xx411c7mD",
      "https://www.bilibili.com/video/av170001?p=3",
      "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
      "https://youtu.be/dQw4w9WgXcQ",
      "https://www.youtube.com/shorts/dQw4w9WgXcQ",
    ];
    for (const u of urls) {
      const ref = parseVideoUrl(u);
      expect(ref, u).not.toBeNull();
      expect(ALLOWED_EMBED_ORIGINS, u).toContain(embedOrigin(ref!));
    }
  });
});

/**
 * `formatDuration` —— 卡片上的时长角标（#719 第二刀）。
 *
 * ⚠️ 重点全在**负向**：非正数 / NaN / 未知时长必须是**空串**。
 * 一个看起来正常的 `0:00` 比空白坏得多 —— 用户会以为这个视频是零秒。
 */
describe("formatDuration", () => {
  it("正例：分秒 / 时分秒", () => {
    expect(formatDuration(1)).toBe("0:01");
    expect(formatDuration(59)).toBe("0:59");
    expect(formatDuration(60)).toBe("1:00");
    expect(formatDuration(356)).toBe("5:56"); // 实测那条 b 站视频的时长
    expect(formatDuration(3599)).toBe("59:59");
    expect(formatDuration(3600)).toBe("1:00:00");
    expect(formatDuration(3661)).toBe("1:01:01");
  });

  it("⭐ 未知 / 非法一律空串，**不许用 0:00 冒充**", () => {
    expect(formatDuration(undefined)).toBe("");
    expect(formatDuration(0)).toBe("");
    expect(formatDuration(-5)).toBe("");
    expect(formatDuration(Number.NaN)).toBe("");
    expect(formatDuration(Number.POSITIVE_INFINITY)).toBe("");
  });

  it("小数四舍五入（不是截断）", () => {
    expect(formatDuration(59.6)).toBe("1:00");
    expect(formatDuration(59.4)).toBe("0:59");
  });
});

/**
 * 契约：**「认不出 URL 就先退，别 preventDefault」**（#962 起变成硬约束）。
 *
 * ## 为什么这条必须钉住
 *
 * #962 的视频**文件**卡**故意复用** `.lg-video-cover` / `.lg-video-embed`
 * 这套骨架类（横卡 / 缩略图槽 / 播放键共用一套 CSS）。代价是那张卡的点击
 * 也会进到本模块的 `onClick` —— 它靠 `data-video-href` 取地址，而文件卡挂的
 * 是 `data-href` ⇒ 拿到空串 ⇒ `parseVideoUrl` 返回 `null` ⇒ **原样 return**。
 *
 * ⚠️ 这个 bail 一旦被挪到 `preventDefault()` 后面，文件卡的点击就被吞掉：
 * 现象是「点了一点反应都没有」，而**两边各自的测试全是绿的**（各测各的一半）。
 * 所以这里测的是**顺序**，不是行为 —— 行为在快通道里验（真 Chromium）。
 */
describe("契约：认不出 URL 时必须在 preventDefault 之前退出（#962）", () => {
  const src = readFileSync(fileURLToPath(new URL("./video-embed.ts", import.meta.url)), "utf8");

  it("`if (!ref) return;` 早于 `ev.preventDefault()`", () => {
    const guard = src.indexOf("if (!ref) return;");
    const prevent = src.indexOf("ev.preventDefault();");
    expect(guard).toBeGreaterThan(-1);
    expect(prevent).toBeGreaterThan(-1);
    expect(guard).toBeLessThan(prevent);
  });

  it("⚠️ 前提：`onClick` 里真的是先 parse 再防默认 —— 顺序锚点都在同一个函数内", () => {
    const onClickStart = src.indexOf("const onClick = (ev: MouseEvent) => {");
    expect(onClickStart).toBeGreaterThan(-1);
    const within = src.slice(onClickStart, onClickStart + 900);
    expect(within).toContain("parseVideoUrl");
    expect(within).toContain("preventDefault");
  });
});
