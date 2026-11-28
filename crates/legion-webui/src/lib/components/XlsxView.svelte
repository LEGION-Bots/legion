<script lang="ts">
  /**
   * ⭐ **Excel 表格** —— `xlsx` 档的 viewer（2026-11-28，#1172）。
   *
   * ## 它是什么，不是什么
   *
   * **是网格**：行号列 + 列头（A/B/C…）+ 单元格，横向滚动 + 表头/首列钉住。
   * **不是纸面**：没有纸张外壳、没有 `--doc-surface`、没有 `page-fit.ts` 缩放。
   *
   * 这一条是**设计**不是漏做（#1172 定案）：表格没有「页」这个概念，
   * 硬套纸张分页得到的是 Excel 的「打印分页预览」，跟屏幕上看的表格没关系。
   *
   * ## ⚠️ 三条「算错了不报错」的判据，判据本体在纯函数里
   *
   * | 判据 | 算错的后果 | 守在哪 |
   * |---|---|---|
   * | 列宽换算 `px = width×7+5` | 每列差几像素，看着有点歪 | `xlsx-grid.ts` |
   * | 合并区域还原 | 少算一格整行错位 / 多算一格多出一列 | `xlsx-grid.ts` |
   * | 截断（5000 行 / 30 万格） | **静默少行**，用户以为文件就这么多 | `xlsx-grid.ts` |
   * | 公式没缓存值 | 显示成空，用户以为格子是空的 | `xlsx-cell.ts` |
   *
   * 这个组件只做三件事：调库、遍历、画。判据全在上面两个文件（有单测）。
   *
   * ## ⚠️ `table` 的 `width` 必须显式设（实测，见 `totalWidthPx` 的注释）
   *
   * `table-layout: fixed` 在 `width: auto` 时**不管用**：一个 70 字的长文本格
   * 会把 679px 的表撑到 1631px，列宽变成 650/242/242/242，**不报错**。
   *
   * ## 这一版**不做**（明说，不是忘了）
   *
   * 编辑、算公式、图表还原、条件格式、数据透视、虚拟滚动、
   * 单元格填充色 / 字体颜色 / 边框样式（只认加粗）。
   * 数字格式只认百分比 / 货币 / 千分位 / 日期四类，认不出就原样（见 `xlsx-cell.ts`）。
   */
  import { tick } from "svelte";
  import ExcelJS from "exceljs";
  import { t } from "$lib/i18n/index.svelte";
  import {
    type HAlign,
    buildMerges,
    cellKey,
    charWidthToPx,
    defaultAlign,
    planGrid,
    totalWidthPx,
    type GridPlan,
  } from "$lib/document/xlsx-grid";
  import { type CellDisplay, displayValue } from "$lib/document/xlsx-cell";
  import UnsupportedView from "$lib/components/UnsupportedView.svelte";
  import * as Select from "$lib/components/ui/select/index.js";

  let {
    bytes,
    path,
    docked = false,
  }: { bytes: ArrayBuffer | null; path: string; docked?: boolean } = $props();

  /** 渲染用的一格。`null` = **被合并吃掉**（不渲染，否则表格会多出格子）。 */
  type RCell = CellDisplay & {
    colSpan: number;
    rowSpan: number;
    align: HAlign;
    bold: boolean;
  };
  type RRow = { index: number; cells: Array<RCell | null> };
  type RenderedGrid = {
    widths: number[];
    totalWidth: number;
    rowHeaderWidth: number;
    rows: RRow[];
    plan: GridPlan;
    pendingCount: number;
  };

  /** 滚动容器 —— 失败时用 `display:none` 藏它，**不移出 DOM**（理由同 docx/pptx）。 */
  let scrollEl = $state<HTMLDivElement | null>(null);

  /** 解析中。>500KB 的文件主线程要卡 1 秒以上（实测 1.7MB → 1300ms），不能让它假死。 */
  let parsing = $state(false);
  /** 整份读不出来 ⇒ 换成 `UnsupportedView`。 */
  let failed = $state<string | null>(null);
  /**
   * 能看但不完整（截断了 / 有公式没缓存值）⇒ 顶部一条提示。
   *
   * ⚠️ 跟 `failed` 不能合并：一个是不显示内容，一个是显示内容但说明缺什么。
   */
  let notice = $state<string | null>(null);

  let sheetNames: string[] = $state([]);
  let active = $state(0);
  let grid = $state<RenderedGrid | null>(null);

  /** 解析好的工作簿 —— 切 sheet 不再重解析（大文件重解析要一秒）。 */
  let book: ExcelJS.Workbook | null = null;

  /** 序号 —— 丢掉上一份文件迟到的解析结果（表现是「标题是 B、内容是 A」）。 */
  let seq = 0;

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  /**
   * 把库的报错翻成用户能判断的一句话。
   *
   * ⚠️ 人话在前、原文在后：`exceljs` 抛的是 JSZip 的
   * `Can't find end of central directory : is this a zip file ?` ——
   * 用户在右栏里看到这句只会以为 legion 坏了；但也**不能只显示我们的话**，
   * 原文得能拿去搜索、能贴给别人看。
   *
   * ⚠️ 这条也接住「老的 `.xls` 被改名成 `.xlsx`」：内容不是 zip，抛的就是上面那句。
   */
  function explain(e: unknown): string {
    return `${t().docViewer.xlsxNotZip}\n${errText(e)}`;
  }

  /** 1 → `A`，27 → `AA`。列头那一行用。 */
  function colName(n: number): string {
    let s = "";
    let x = n;
    while (x > 0) {
      const r = (x - 1) % 26;
      s = String.fromCharCode(65 + r) + s;
      x = Math.floor((x - 1) / 26);
    }
    return s;
  }

  /** 单元格显式设的对齐（只认三种；`justify`/`distributed` 那些当没设）。 */
  function explicitAlign(ws: ExcelJS.Worksheet, row: number, col: number): HAlign | null {
    const h = ws.getRow(row).getCell(col).alignment?.horizontal;
    return h === "left" || h === "center" || h === "right" ? h : null;
  }

  /** 把一个 `Worksheet` 摘成能直接画的简单形状（判据全在纯函数里）。 */
  function extract(ws: ExcelJS.Worksheet): RenderedGrid {
    // ⚠️ 用 `rowCount` / `columnCount`（最后有内容的位置），**不用 `actualRowCount`**：
    //    后者是「有值的行数」，一个 65 行里有 2 空行的表会得到 63 —— 按它遍历
    //    会让行号错位。实测 `business.xlsx` 就是 65 vs 63。
    const plan = planGrid(ws.rowCount, ws.columnCount);
    const merges = buildMerges(ws.model.merges ?? []);

    const widths: number[] = [];
    for (let c = 1; c <= plan.cols; c += 1) widths.push(charWidthToPx(ws.getColumn(c).width));

    const rows: RRow[] = [];
    let pendingCount = 0;

    for (let r = 1; r <= plan.rows; r += 1) {
      const row = ws.getRow(r);
      const cells: Array<RCell | null> = [];
      for (let c = 1; c <= plan.cols; c += 1) {
        const key = cellKey(r, c);
        // 被合并吃掉的格：**不渲染**（渲染了表格会多出格子，整行错位）
        if (merges.covered.has(key)) {
          cells.push(null);
          continue;
        }
        const cell = row.getCell(c);
        const disp = displayValue(cell.value, cell.numFmt);
        if (disp.pending) pendingCount += 1;

        const span = merges.anchors.get(key);
        // ⚠️ 合并框超出**截断边界**时要夹住：否则 `colspan` 指到不存在的列，
        //    表格结构当场错（多出一截或整行挤扁）。截断 + 合并同时出现才会踩到。
        const colSpan = span ? Math.max(1, Math.min(span.colSpan, plan.cols - c + 1)) : 1;
        const rowSpan = span ? Math.max(1, Math.min(span.rowSpan, plan.rows - r + 1)) : 1;

        const numeric = typeof cell.value === "number" || typeof disp.text === "string" && !disp.pending && typeof cell.value === "object" && cell.value !== null && typeof (cell.value as { result?: unknown }).result === "number";
        cells.push({
          ...disp,
          colSpan,
          rowSpan,
          align: explicitAlign(ws, r, c) ?? defaultAlign(numeric),
          bold: cell.font?.bold === true,
        });
      }
      rows.push({ index: r, cells });
    }

    /**
     * 行号列宽。按最长行号位数算 —— **这是估算，没实测过**（36px 起步，
     * 5 位数（99999）时约 63px）。做窄了会换行把行高撑开，所以宁可宽一点。
     */
    const rowHeaderWidth = Math.max(36, String(plan.totalRows).length * 9 + 18);

    return {
      widths,
      totalWidth: rowHeaderWidth + totalWidthPx(widths),
      rowHeaderWidth,
      rows,
      plan,
      pendingCount,
    };
  }

  /** 把第 `i` 张表画出来（切 sheet 时只调这个，不重解析）。 */
  function renderSheet(i: number): void {
    const ws = book?.worksheets[i];
    if (!ws) return;
    const g = extract(ws);

    // 空表：明说。留一块空的让用户以为 legion 坏了
    if (g.plan.totalRows === 0 || g.plan.totalCols === 0) {
      grid = null;
      notice = t().docViewer.xlsxEmptySheet;
      return;
    }

    grid = g;
    const parts: string[] = [];
    if (g.plan.truncatedRows) {
      parts.push(
        g.plan.byCells
          ? t().docViewer.xlsxTruncatedWide(g.plan.rows, g.plan.totalRows)
          : t().docViewer.xlsxTruncated(g.plan.rows, g.plan.totalRows),
      );
    }
    if (g.pendingCount > 0) parts.push(t().docViewer.xlsxPending(g.pendingCount));
    notice = parts.length > 0 ? parts.join(" · ") : null;
  }

  /**
   * 切工作表。
   *
   * ⚠️ 参数是 **字符串** —— bits-ui 的 `Select.Item` 值一律是 string。
   * 所以 `String(i)` 进、`Number()` 出，中间那层不能省：`Number("")` 是 0，
   * 会让「什么也没选」静默变成「第 1 张表」。
   */
  function onSheetChange(v: string): void {
    if (v === "") return;
    const i = Number(v);
    if (!Number.isInteger(i) || i < 0 || i >= sheetNames.length) return;
    active = i;
    renderSheet(i);
  }

  $effect(() => {
    const buf = bytes;
    if (!buf) return;

    const my = ++seq;
    let cancelled = false;

    parsing = false;
    failed = null;
    notice = null;
    grid = null;
    book = null;
    sheetNames = [];
    active = 0;

    void (async () => {
      parsing = true;
      /**
       * ⚠️ 先让「正在解析」上屏再干活。不 `tick()` 的话，解析是同步阻塞的，
       * 那句话根本没机会画出来 —— 用户看到的是右栏卡住一秒然后突然有内容。
       */
      await tick();
      try {
        const wb = new ExcelJS.Workbook();
        await wb.xlsx.load(buf);
        if (cancelled || my !== seq) return;

        if (wb.worksheets.length === 0) {
          failed = t().docViewer.xlsxNoSheets;
          return;
        }

        book = wb;
        sheetNames = wb.worksheets.map((w) => w.name);
        active = 0;
        renderSheet(0);
      } catch (e) {
        if (cancelled || my !== seq) return;
        // ⚠️ 这里**不能静默**：空容器用户只会以为 legion 坏了
        failed = explain(e);
      } finally {
        if (!cancelled && my === seq) parsing = false;
      }
    })();

    return () => {
      cancelled = true;
      book = null;
    };
  });
</script>

<div class="wrap" data-testid="xlsx-view">
  <!--
    ⚠️ 滚动容器**不能藏在 `{#if}` 里**（docx 那边踩过）：失败一次后引用变 null，
    `$effect` 就再也拿不到它，右栏永久停在「打不开」。失败时只 `display:none`。
  -->
  <div class="scroll" class:is-hidden={failed !== null} bind:this={scrollEl}>
    {#if notice}
      <p class="notice" data-testid="xlsx-notice" role="status">{notice}</p>
    {/if}

    {#if sheetNames.length > 1}
      <!--
        多张表必须能切（#1172）。用下拉而不是 tab 条：
        一份 30 个 sheet 的工作簿，tab 条会横向溢出成第二条滚动轴。

        ⚠️ 用的是 bits-ui 的 Select（2026-11-28 换的），**不是原生 `<select>`**。
        原生那个在 WKWebView 里 `appearance` 是 auto，系统外观（Aqua 的
        渐变 + 上下双三角）会盖掉 `border` / `background` / `rounded`，
        而且**不报错**——写的样式静默失效。
      -->
      <div class="sheetbar">
        <Select.Root
          type="single"
          value={String(active)}
          onValueChange={onSheetChange}
        >
          <Select.Trigger
            aria-label={t().docViewer.xlsxSheetLabel}
            data-testid="xlsx-sheet-picker"
          >
            <!--
              ⚠️ 必须显式给文字。裸 `<Select.Value />` 显示的是 **value 原文**，
              实测就是在按钮上写了个「0」——这是实测抓到的（2026-11-28 截图）。
            -->
            <Select.Value>{sheetNames[active] ?? ""}</Select.Value>
          </Select.Trigger>
          <Select.Content>
            {#each sheetNames as name, i (name)}
              <Select.Item value={String(i)} label={name}>{name}</Select.Item>
            {/each}
          </Select.Content>
        </Select.Root>
      </div>
    {/if}

    {#if grid}
      <!--
        ⚠️ `width` 必须显式设成「行号列 + 各列之和」：`table-layout: fixed`
        在 `width: auto` 时不起作用，长文本格会把表撑成两倍宽且不报错。
      -->
      <div class="tablewrap" data-testid="xlsx-table">
        <table style:width="{grid.totalWidth}px">
          <colgroup>
            <col style:width="{grid.rowHeaderWidth}px" />
            {#each grid.widths as w}
              <col style:width="{w}px" />
            {/each}
          </colgroup>
          <thead>
            <tr>
              <th class="corner" scope="col"
                ><span class="sr-only">{t().docViewer.xlsxRowHeader}</span>#</th
              >
              {#each grid.widths as _w, i}
                <th class="colhead" scope="col">{colName(i + 1)}</th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each grid.rows as row (row.index)}
              <tr>
                <th class="rownum" scope="row">{row.index}</th>
                {#each row.cells as cell}
                  {#if cell}
                    <td
                      colspan={cell.colSpan}
                      rowspan={cell.rowSpan}
                      class:pending={cell.pending}
                      class:bold={cell.bold}
                      style:text-align={cell.align}
                      title={cell.hint}
                    >
                      {cell.text}
                    </td>
                  {/if}
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </div>

  {#if parsing}
    <p class="parsing" data-testid="xlsx-parsing">{t().docViewer.xlsxParsing}</p>
  {/if}

  {#if failed}
    <!-- ⭐ 复用 `unsupported` 档那个组件：出口（系统程序打开）已经解决了，不另写一份 -->
    <UnsupportedView {docked} {path} reason={failed} />
  {/if}
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    /* 横滚是刚需，不是边角情况：7 列的普通业务表就溢出了 622px 的栏宽 */
    overflow: auto;
  }

  /* 解析失败时藏起来但**留在 DOM 里**（理由见模板那段注释） */
  .scroll.is-hidden {
    display: none;
  }

  .notice {
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    /*
     * 提示条用 `--doc-bg` 而不是警告色：这不是错误，是「知道但不完美」。
     * 红色会让人以为要处理什么，而用户在这里**没什么可做的**。
     */
    background: var(--doc-bg);
    border-bottom: 1px solid var(--doc-shadow);
    color: var(--text-2);
    font-size: var(--fs-meta);
  }

  .sheetbar {
    padding: var(--sp-2) var(--sp-3);
    background: var(--doc-bg);
    border-bottom: 1px solid var(--doc-shadow);
  }

  /* 选择器本身的样式在基元里（`$lib/components/ui/select`）—— 别在这里再写一份 */

  /*
   * ⚠️ **没有四周留白**（2026-11-28 定的，实测纠的）。
   *
   * 表格本身就是网格：行号列和列头已经是天然的边距。外面再套一圈
   * 纸张边距，观感是「一张纸里贴了个表格」，不像 Excel ——
   * 而且那圈留白（`--sp-3`）跟纸张视图的边距长得一样，会让人误以为这也是纸。
   *
   * ⚠️ 这里也**没有** `.sheet` 那种台子（`--doc-bg` 底板 + 居中 + 缩放）：
   * xlsx 不进纸面外壳，这是 #1172 的定案。
   */
  .tablewrap {
    padding: 0;
    /* 表格宽度是显式的，容器不用 flex 居中 —— 窄表靠左，跟 Excel 一致 */
    display: block;
  }

  table {
    /*
     * ⚠️ 必须是 `fixed`：不加的话列宽会按内容重新分配，`colgroup` 白设。
     * 配套要求：`width` 显式（在模板里给），两者缺一都不行。
     */
    table-layout: fixed;
    /*
     * ⚠️ `separate` 而不是 `collapse`：`collapse` 下 sticky 单元格的边框
     * 会跟着滚走（相邻格共享那条边）。网格线因此改用单元格自己的
     * `border-right` / `border-bottom` 画。
     */
    border-collapse: separate;
    border-spacing: 0;
    /*
     * ⚠️ `--doc-sheet`，**不是** `--doc-paper`（2026-11-28 实测纠正）。
     *
     * `--doc-paper` 是给 PDF 画布和图片用的，深色下也偏白（#f2f2f5）——
     * 那是对的，因为 PDF 的字在 canvas **图像里**，不吃 `--text-1`。
     * 但 xlsx 的格子是 **DOM 文本**，用 `--doc-paper` 就得到
     * 「深色主题里一张亮白纸」（实测取色 240,240,240）。
     * 同一条规矩在 `app.css` 里写着，md 踩过一次，xlsx 又踩了一次。
     */
    background: var(--doc-sheet);
    color: var(--text-1);
    font-size: var(--fs-meta);
    /* 数字竖着比大小要靠等宽；中文在等宽下也能读 */
    font-variant-numeric: tabular-nums;
  }

  th,
  td {
    /* 内容超出列宽时**截断显示**而不是撑宽 —— 撑宽就破坏 colgroup 了 */
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: var(--sp-hair) var(--sp-2);
    border-right: 1px solid var(--doc-shadow);
    border-bottom: 1px solid var(--doc-shadow);
    font-weight: normal;
    text-align: left;
    line-height: 1.5;
  }

  /*
   * ⚠️ `--text-1`，**不是** `--doc-ink`（2026-11-28 实测纠正）。
   *
   * `--doc-ink` 是「手绘墨迹」的蓝（深色下 #5b9dff），那是 markdown 里
   * 笔迹的颜色。拿它铺单元格，得到的是「一整张表都是蓝字」——
   * 实测取色 103,164,255。单元格文字该跟主题走：浅色深字、深色浅字。
   */
  td {
    color: var(--text-1);
  }

  td.bold {
    font-weight: 600;
  }

  /*
   * 公式没有缓存值 —— 淡色显示 `=公式原文`。
   * ⚠️ 淡色是为了跟「真值」区分开，但它**不是空**：那格确实有东西。
   */
  td.pending {
    color: var(--text-3);
    font-style: italic;
  }

  /* 行号列 + 列头：钉住 */
  .colhead,
  .rownum,
  .corner {
    background: var(--doc-bg);
    color: var(--text-2);
    font-size: var(--fs-label);
  }

  .colhead {
    position: sticky;
    top: 0;
    /* 压住普通单元格 */
    z-index: 2;
    text-align: center;
  }

  .rownum {
    position: sticky;
    left: 0;
    /* 压住普通单元格，但要在列头下面 */
    z-index: 1;
    text-align: right;
    padding-right: var(--sp-2);
  }

  /* 左上角那个格同时钉住两个方向，层级最高 */
  .corner {
    position: sticky;
    top: 0;
    left: 0;
    z-index: 3;
    text-align: center;
  }

  .parsing {
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    color: var(--text-2);
    font-size: var(--fs-meta);
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    /* spacing-exempt: sr-only 的标准写法，clip 技巧就是要求负 1px */
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }
</style>
