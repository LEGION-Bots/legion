<script lang="ts">
  /**
   * ⭐ **视频 / 音频交付产物 viewer**（2026-12-16）—— 右栏里的「视频卡 / 音频卡」。
   *
   * ## 它是什么
   *
   * 复用聊天里已经有的那两张卡（`lib/markdown/video-file.ts`）：先是一张**可点的横卡**
   * （缩略图槽 + 播放键 + 标题 + 「本地视频 · MP4」），点一下才铺开原生
   * `<video controls>` / `<audio controls>`。
   *
   * 样式走 `bubble.css` 的 `.lg-video-*`（`.md-body` 前缀是那套 CSS 的作用域 ⇒
   * 根节点挂着 `md-body`）。**不另写一套卡片样式** —— 同一个东西两套样式必然漂。
   *
   * ## ⚠️ `load: null`：不读字节
   *
   * 视频几百 MB，读进 `ArrayBuffer` 再转 blob 是白占内存。`<video src>` /
   * `<audio src>` 直接拿 `assetUrl(path)` 流式取 —— 跟 `video-file.ts` 里
   * 那条同一条判据（本地路径走 asset 协议，webview 不认裸路径）。
   *
   * ## ⚠️ 为什么不打开就自动铺开
   *
   * 跟气泡里同一条理由：`<video>` 元素不进 DOM，直到用户点那张卡 —— 未播放时
   * 一帧字节都不读。点了之后 `preload="metadata"` 只取文件头。
   *
   * ## ⚠️ 播放失败必须说人话（不能留一块黑框）
   *
   * 文件被删 / 扩展名对但容器其实是 mov / 坏文件 —— 三种在 `<video>` 里长得一样。
   * 换一句「打不开（文件不存在或格式不支持）」+ 文件名；宿主的工具栏仍然有
   * 「用系统程序打开」那条退路。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { assetUrl } from "$lib/ipc";
  import { Button } from "$lib/components/ui/button/index.js";
  import "$lib/markdown/bubble.css";

  let {
    path,
    name = "",
    media,
  }: { path: string; name?: string; media: "video" | "audio" } = $props();

  /** 点过卡片了没（没点之前不建媒体元素，见文件头）。 */
  let playing = $state(false);
  /** `<video>` / `<audio>` 报了 error ⇒ 换成一句人话。 */
  let failed = $state(false);

  const isAudio = $derived(media === "audio");
  /** 标题：文件名（宿主给了 name 就用它；没给就从路径取末段）。 */
  const shown = $derived(name || baseName(path));
  const ext = $derived(extOf(path));
  const src = $derived(assetUrl(path));
  /** 副行：「本地视频 · MP4」/「本地音频 · MP3」—— 跟气泡卡同一个口径。 */
  const metaLine = $derived(
    `${isAudio ? t().audio.local : t().video.local} · ${ext.toUpperCase()}`,
  );

  /** 只切尾巴，不判存在性（同 lightbox 的 baseName）。 */
  function baseName(p: string): string {
    const parts = p.split(/[\\/]/);
    return parts[parts.length - 1] || p;
  }

  /** 小写不带点的扩展名（副行 / 大写的显示在 metaLine 里算）。 */
  function extOf(p: string): string {
    const base = baseName(p);
    const i = base.lastIndexOf(".");
    return i >= 0 ? base.slice(i + 1) : "";
  }
</script>

<div class="wrap" data-testid="media-view" data-media={media}>
  <div class="md-body inner">
    {#if !playing}
      <!--
        ⚠️ 卡片是 `<Button>` 基元（不是裸 `<button>`）—— 裸元素闸门打回过（CI `GATES_BLOCKING=1`）。

        外观仍由 bubble.css 的 `.lg-video-cover` 说了算（unlayered，胜过 tailwind 的
        @layer utilities）；基元自带的那几条它没覆盖的 utility 要在 class 里掰回去：
        `h-auto`（不然 h-8 = 32px 高）、`justify-start`（不然内容居中）、
        `shrink`、`whitespace-normal`、`active:translate-y-0!`（基元的 active 位移跟
        bubble.css 的 `:active` 会叠成 2px）。
      -->
      <span class="lg-video-embed lg-vfile">
        <Button
          variant="ghost"
          class="lg-video-cover lg-vfile-cover h-auto justify-start shrink whitespace-normal active:translate-y-0!"
          aria-label={`${t().video.play} · ${shown}`}
          onclick={() => (playing = true)}
        >
          <span class="lg-video-thumb" data-provider="file" data-media={media}>
            <span class="lg-video-play" aria-hidden="true">{isAudio ? "♪" : "▶"}</span>
          </span>
          <span class="lg-video-body">
            <span class="lg-video-title">{shown}</span>
            <span class="lg-video-meta">{metaLine}</span>
          </span>
        </Button>
      </span>
    {:else if failed}
      <p class="lg-vfile-failed" data-testid="media-failed">
        {t().video.failed} · {shown}
      </p>
    {:else if isAudio}
      <!-- ⚠️ 音频不挂 `.lg-vfile-player`（那个类带 16:9）—— 走自己那条，同 bubble.css -->
      <audio
        class="lg-vfile-player-audio"
        data-media="audio"
        data-testid="media-player"
        {src}
        controls
        preload="metadata"
        title={shown}
        onerror={() => (failed = true)}
      ></audio>
    {:else}
      <!--
        ⚠️ `svelte-ignore` 的理由：字幕轨道（`<track kind="captions">`）——
        legion 交付本地视频/录屏，没有字幕文件，也不编一个空轨道（浏览器会
        多出一个点了什么都不发生的 CC 按钮）。同气泡里由 `video-file.ts`
        建出来的 `<video>`（那里不跑 a11y 检查）。
      -->
      <!-- svelte-ignore a11y_media_has_caption -->
      <video
        class="lg-video-frame lg-vfile-player"
        data-media="video"
        data-testid="media-player"
        {src}
        controls
        playsinline
        preload="metadata"
        title={shown}
        onerror={() => (failed = true)}
      ></video>
    {/if}
  </div>
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: var(--sp-4);
  }

  .inner {
    width: 100%;
    max-width: 820px;
  }
</style>
