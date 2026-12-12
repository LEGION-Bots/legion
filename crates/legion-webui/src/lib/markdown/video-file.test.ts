import { describe, expect, it } from "vitest";
import { parseVideoFileSrc } from "./video-file";

/**
 * `parseVideoFileSrc` 是视频文件卡的**唯一判据**（#962）—— 决定一个地址
 * 会不会被交给 `<video>`。
 *
 * 判据一句话：
 *
 * > 一个攻击者可控的字符串，能不能变成 `<video src>`？
 *
 * ⚠️ 跟 `video-embed.test.ts` 同一条纪律：**负例才是重点**。
 * 正例绿了只说明「认得出来」，负例绿了才说明「认不出的那些真的认不出」。
 *
 * ⚠️ 这里测不到「能不能真播」—— 那要真浏览器 + 真文件（见 issue 第七节）。
 * 本文件只测**放行/降级**这条线。
 */

describe("parseVideoFileSrc · 认得出的（正例）", () => {
  it("Windows 盘符 + 反斜杠 ⇒ 本地", () => {
    const ref = parseVideoFileSrc("C:\\Users\\x\\a.mp4");
    expect(ref).not.toBeNull();
    expect(ref!.kind).toBe("local");
    expect(ref!.ext).toBe("mp4");
    expect(ref!.name).toBe("a.mp4");
    // `original` 必须**原样**保留 —— 后面 `assetUrl()` 要拿它转 asset 协议
    expect(ref!.original).toBe("C:\\Users\\x\\a.mp4");
  });

  it("Windows 盘符 + 正斜杠 ⇒ 本地", () => {
    expect(parseVideoFileSrc("C:/x/a.mp4")!.kind).toBe("local");
  });

  it("POSIX 绝对路径 ⇒ 本地", () => {
    expect(parseVideoFileSrc("/home/x/a.webm")!.kind).toBe("local");
  });

  it("http(s) ⇒ 远程", () => {
    const ref = parseVideoFileSrc("https://cdn.x/a.mp4");
    expect(ref!.kind).toBe("remote");
    expect(ref!.original).toBe("https://cdn.x/a.mp4");
  });

  it("http（非 s）也认 —— 局域网直链是真实场景", () => {
    expect(parseVideoFileSrc("http://192.168.0.16/a.mp4")!.kind).toBe("remote");
  });

  it("认 m4v / webm / ogv", () => {
    for (const ext of ["m4v", "webm", "ogv"]) {
      expect(parseVideoFileSrc(`C:/x/a.${ext}`), ext).not.toBeNull();
    }
  });

  it("扩展名大小写不敏感，且 `ext` 归一成小写", () => {
    const ref = parseVideoFileSrc("C:/x/A.MP4");
    expect(ref!.ext).toBe("mp4");
  });

  it("query / fragment 不参与判扩展名，也不进文件名", () => {
    const ref = parseVideoFileSrc("https://cdn.x/a.mp4?t=30#frag");
    expect(ref!.ext).toBe("mp4");
    expect(ref!.name).toBe("a.mp4");
    // ⚠️ original 带 query —— 播放时那个 `?t=30` 是用户意图的一部分
    expect(ref!.original).toBe("https://cdn.x/a.mp4?t=30#frag");
  });

  it("文件名解码（marked 会 encodeURI，中文名在 href 里是 %XX）", () => {
    const ref = parseVideoFileSrc("C:/x/%E6%88%91%E7%9A%84%E5%BD%95%E5%B1%8F.mp4");
    expect(ref!.name).toBe("我的录屏.mp4");
  });

  it("非法的 `%` 不抛异常，原样返回", () => {
    expect(() => parseVideoFileSrc("C:/x/100%.mp4")).not.toThrow();
    expect(parseVideoFileSrc("C:/x/100%.mp4")!.name).toBe("100%.mp4");
  });
});

describe("parseVideoFileSrc · 认不出的（负例 —— 这些才是重点）", () => {
  it("空串 / 空白 / null / undefined", () => {
    for (const s of ["", "   ", null, undefined]) {
      expect(parseVideoFileSrc(s), String(s)).toBeNull();
    }
  });

  /**
   * ⚠️ 相对路径**不认**，跟图片那条判据**故意不一样**：
   * 图片会出一张「失效」chip（有 `img` error 兜底），而 `<video>` 没有等价
   * 降级 —— 失败就是一块黑框。老实退成文件卡更诚实。
   */
  it("相对路径 ⇒ null（退成文件卡，不是黑框）", () => {
    expect(parseVideoFileSrc("bench/a.mp4")).toBeNull();
    expect(parseVideoFileSrc("./a.mp4")).toBeNull();
    expect(parseVideoFileSrc("../a.mp4")).toBeNull();
  });

  it("`data:` ⇒ null（一条消息几十 MB 的 base64，且没有正当用法）", () => {
    expect(parseVideoFileSrc("data:video/mp4;base64,AAAA")).toBeNull();
    expect(parseVideoFileSrc("data:text/html,<script>")).toBeNull();
  });

  it("`javascript:` ⇒ null", () => {
    expect(parseVideoFileSrc("javascript:alert(1)//a.mp4")).toBeNull();
  });

  it("`file:` / `blob:` / `asset:` ⇒ null（webview 里不可靠，且绕开了我们的转换）", () => {
    expect(parseVideoFileSrc("file:///C:/x/a.mp4")).toBeNull();
    expect(parseVideoFileSrc("blob:http://x/1234")).toBeNull();
    expect(parseVideoFileSrc("asset://localhost/C%3A/x/a.mp4")).toBeNull();
  });

  /**
   * ⭐ 这条最容易漏：**扩展名像 ≠ 容器能解**。
   * `mov`（QuickTime）/ `mkv`（Matroska）交给 Chromium 系只有一块黑框，
   * asset 协议还会按魔数判出 `video/quicktime`。降级成文件卡更诚实。
   */
  it("mov / mkv / avi / wmv / flv ⇒ null（浏览器解不了，只会黑框）", () => {
    for (const ext of ["mov", "mkv", "avi", "wmv", "flv"]) {
      expect(parseVideoFileSrc(`C:/x/a.${ext}`), ext).toBeNull();
    }
  });

  it("图片 / 普通文件 ⇒ null（不抢 file-card 的活）", () => {
    for (const s of ["C:/x/a.png", "C:/x/a.pdf", "C:/x/a.ts"]) {
      expect(parseVideoFileSrc(s), s).toBeNull();
    }
  });

  it("没有扩展名 ⇒ null", () => {
    expect(parseVideoFileSrc("C:/x/a")).toBeNull();
    expect(parseVideoFileSrc("https://cdn.x/video")).toBeNull();
  });

  it("`a.mp4.exe` 这种双后缀 ⇒ null（判最后一个扩展名）", () => {
    expect(parseVideoFileSrc("C:/x/a.mp4.exe")).toBeNull();
  });
});

/**
 * 音频（#1495）—— 还是同一个 `parseVideoFileSrc`（名字里的 video 是历史，
 * 见 `video-file.ts` 文件头），只多返回一个 `media` 维度。
 *
 * 判据跟视频完全一样：**负例才是重点**。
 */
describe("parseVideoFileSrc · 音频（#1495）", () => {
  it("认这 8 个后缀，且 media === \"audio\"", () => {
    for (const ext of ["mp3", "m4a", "aac", "wav", "flac", "ogg", "oga", "opus"]) {
      const ref = parseVideoFileSrc(`C:/x/a.${ext}`);
      expect(ref, ext).not.toBeNull();
      expect(ref!.media, ext).toBe("audio");
      expect(ref!.ext, ext).toBe(ext);
    }
  });

  it("视频后缀仍然是 media === \"video\"（别把边界搞反）", () => {
    for (const ext of ["mp4", "m4v", "webm", "ogv"]) {
      expect(parseVideoFileSrc(`C:/x/a.${ext}`)!.media, ext).toBe("video");
    }
  });

  /**
   * ⭐ `.ogg` / `.ogv` **只差一个字母**，分属音频 / 视频。
   *
   * Ogg 容器两种都能装（Vorbis / Theora）—— 扩展名是唯一线索。
   * 这条钉死它：谁把两个后缀合并成一个 Set，这里立刻红。
   */
  it("⭐ `.ogg` 是音频、`.ogv` 是视频（只差一个字母）", () => {
    expect(parseVideoFileSrc("C:/x/a.ogg")!.media).toBe("audio");
    expect(parseVideoFileSrc("C:/x/a.ogv")!.media).toBe("video");
  });

  /**
   * ⚠️ `kind`（local/remote）和 `media`（video/audio）是**两个正交维度**。
   * 将来有人想合并成一个字段时，这条会说「不行，四种组合都是真的」。
   */
  it("`kind` 跟 `media` 是两个维度，四种组合都成立", () => {
    expect(parseVideoFileSrc("C:/x/a.mp3")!.kind).toBe("local");
    expect(parseVideoFileSrc("C:/x/a.mp3")!.media).toBe("audio");
    const remote = parseVideoFileSrc("https://cdn.x/a.mp3");
    expect(remote!.kind).toBe("remote");
    expect(remote!.media).toBe("audio");
    expect(parseVideoFileSrc("C:/x/a.mp4")!.media).toBe("video");
    expect(parseVideoFileSrc("https://cdn.x/a.mp4")!.media).toBe("video");
  });

  it("音频同样认 query / fragment，且 URL 编码的文件名要解码", () => {
    const ref = parseVideoFileSrc("https://cdn.x/%E9%85%8D%E9%9F%B3.mp3?t=10");
    expect(ref!.ext).toBe("mp3");
    expect(ref!.name).toBe("配音.mp3");
    // ⚠️ original 带 query —— 播放时那个 `?t=10` 是用户意图的一部分
    expect(ref!.original).toBe("https://cdn.x/%E9%85%8D%E9%9F%B3.mp3?t=10");
  });

  it("扩展名大小写不敏感（`.MP3`）", () => {
    expect(parseVideoFileSrc("C:/x/A.MP3")!.media).toBe("audio");
  });

  /**
   * ⭐ `wma` / `amr` / `ape` 是**看着像音频但不能播**的那一档 ——
   * 跟视频那边的 mov / mkv 同族：扩展名像 ≠ 容器能解。
   * 交付它们只会得到一颗灰掉的原生控件，不如退成文件卡。
   */
  it("负向：`wma` / `amr` / `ape` ⇒ null（Chromium 解不了）", () => {
    for (const ext of ["wma", "amr", "ape"]) {
      expect(parseVideoFileSrc(`C:/x/a.${ext}`), ext).toBeNull();
    }
  });

  it("负向：音频也同样不认相对路径 / `data:` / `file:`", () => {
    expect(parseVideoFileSrc("bench/a.mp3")).toBeNull();
    expect(parseVideoFileSrc("data:audio/mp3;base64,AAAA")).toBeNull();
    expect(parseVideoFileSrc("file:///C:/x/a.mp3")).toBeNull();
  });
});
