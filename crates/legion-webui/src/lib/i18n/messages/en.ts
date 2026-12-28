/**
 * 英文消息表 —— ⭐ **必须跟基准（`zh.ts`）同形状**
 *
 * `const en: Messages` 这一行就是全部机制：
 *   缺 key / 多 key / 值类型不对 → **编译期报错**（TS 编译器就是校验器，零依赖）。
 *
 * ## 复数怎么表达
 *
 * 英文有复数（`1 item` / `2 items`），中文没有 ⇒ **用函数**。
 * 为什么不上 ICU MessageFormat：我们只有中/英，
 * 英文的复数规则就是 one/other 两条 —— **为一个我们自己能解决的问题引依赖，不值得**。
 * （判据同「不需要通信的东西不该付通信的代价」。）
 * 将来真要支持阿拉伯语那种 6 种复数的语言，再考虑引入。
 *
 * `n` 的类型是**自动推导**的（来自 `Messages`），不用手写。
 *
 * ## 标点也跟着换
 *
 * 中文用 `「」`，英文用 `""`；分隔符 `·` 两边都留（它是我们的视觉记号）。
 */

import type { Messages } from "./zh";

export const en: Messages = {
  /* Cross-domain text used by the base components (`components/ui/*`) — #1555 */
  common: {
    close: "Close",
    more: "More",
    breadcrumb: "breadcrumb",
  },

  /* ⭐ Layout (issue 297: resizable columns) */
  layout: {
    resizeWorkbench: "Drag to resize the workbench",
    workbenchPanel: "Workbench",
  },

  nav: {
    todo: "My todos",
    calendar: "My calendar",
    memory: "Library",
    schedule: "Alarms",
    messages: "Your messages",
    mcp: "Connectors",
    skills: "Skills",
    account: "Account",
    settings: "Settings",
    dev: "Dev panel",
  },

  sidebar: {
    system: "System",
    chiefGroup: "Chief",
    /** 顶部团队切换下拉的分组标签 */
    workspace: "Workspace",
    toggle: "Toggle sidebar",
    mobileTitle: "Sidebar",
    mobileDescription: "Displays the mobile sidebar.",
  },

  agent: {
    online: "Online",
    offline: "Offline",
    noWorkbench: "No workbench",
  },

  partners: {
    title: "Partners",
    newPartner: "New partner",
    empty: "No partners yet",
    emptyHint: "Nothing found in the profiles directory",
    loadFailed: "Couldn't load partners",
    loading: "Scanning profiles…",
    /** a11y label for the completion dot (issue #414) */
    unread: "New messages",
    /**
     * Pin to the top of the sidebar (issue #527).
     *
     * ⚠️ NOT the same as the `pin` key under `workbench` (that one means
     * "don't let this tab get closed by accident").
     */
    pin: "Pin to top",
    unpin: "Unpin",
    /**
     * Chief of staff (issue #1111).
     *
     * ⚠️ Chinese UI says **总协调**; the domain field stays `chief_of_staff`.
     * Same split as "Partner" vs `Agent`.
     *
     * ⚠️ No "remove chief" string exists — the crown only transfers
     * (煊 2026-11-28). The backend can still clear it via `orgSetChief(null)`,
     * but the UI offers no such action.
     */
    makeChief: "Make chief of staff",
    /** Shown when `org.toml` points at a partner that no longer exists */
    chiefStale: "The chief of staff is a partner that no longer exists — click a crown to pick another",
    /** Sidebar second line when the agent isn't talking (was a bare em-dash) */
    idle: "Idle…",
    /** Screen-reader label for the `·23` iter counter (issue #582) */
    iterCount: "iter",
  },

  chat: {
    empty: "No messages yet",
    placeholder: "What can I do for you today? /skills or commands",
    voiceErrorTooLong: "Recording exceeded 120s — nothing was sent; please try a shorter one",
    voiceErrorGeneric: "Voice recognition failed",
    attach: "Attach",
    send: "Send",
    stop: "Stop generating",
    /* 中断闸 armed 之后的提示（issue #739）—— 按钮文本不变，只改 title / aria-label */
    stopConfirmTitle: "Click again to confirm",
    noSelection: "No partner selected",
    /** Empty-state guide when there is no partner at all (2026-11-23) */
    noAgentHint: "Create one and it shows up on the left, ready to talk.",
    noAgentCta: "Create your first partner",
    me: "Me",
    toolRunning: "Running…",
    toolArgs: "args",
    toolResult: "result",
    toolFailed: "Failed",
    thinking: "Thinking",
    /** Collapsed injected-context block in a bubble (#1318) — see `zh.ts` */
    injectedCollapsed: "Collapsed · injected memory {n} chars ({tag})",
    traceSteps: "{n} steps",
    traceFailed: "{n} failed",
    totalElapsed: "Total",
    /**
     * Turn timestamp pattern (message footer, right of the total elapsed).
     *
     * Placeholders `{y}` `{m}` `{d}` `{hh}` `{mm}` are filled by `fmtStamp`
     * (`records/date.ts`) — the pure function carries no language.
     */
    stamp: "{m}/{d} {hh}:{mm}",
    usageIn: "in {n}",
    /** Input when cached tokens are known: cached is a SUBSET of input (`prompt_tokens` semantics) ⇒ parenthesised, not a sibling item */
    usageInCached: "in {n} (cached {c})",
    usageOut: "out {n}",
    /** Cache hit ratio (percent) — hover hint on the input item only, takes no slot */
    usageCacheHint: "cache hit {n}%",
    usageCost: "≈{usd}",
    usageTitle: "Estimated cost (price table {date} · {source})",
    /* ── message footer actions (#292 / #276) ── */
    copyReply: "Copy markdown body",
    downloadReply: "Download as markdown file",
    continueReply: "Continue (pick up where it left off — does not resend the previous message)",
    /* ── read-aloud toggle (#1509) — single button, 3-state cycle: off → full → smart ── */
    ttsOff: "Read aloud: off (click to switch)",
    ttsFull: "Read aloud: full (click to switch)",
    ttsSmart: "Read aloud: smart — highlights only (click to switch)",
    /** Too long to read aloud (over the billing-char limit) — skipped with a toast */
    ttsTooLong: "Message is too long to read aloud",
    /** Read-aloud failed (synthesis/playback) — human sentence only; raw error goes to the log */
    ttsFailed: "Read aloud failed",
    /** Selection toolbar (#716) — insert the selected text as quoted lines */
    quote: "Quote",
    /** Copy button of the selection toolbar (no feedback state) */
    copy: "Copy",
    copied: "Copied",
    copyFailed: "Copy failed",
    downloaded: "Downloaded",
    downloadFailed: "Download failed",
    continueSent: "Sent",
    elapsedSec: "{s}s",
    elapsedMin: "{m}m",
    elapsedMinSec: "{m}m {s}s",
    reasonAborted: "⏹ You stopped it",
    reasonMaxIterations: "⚠ Hit the iteration limit and stopped — it won't continue on its own",
    reasonFailed: "✕ This turn failed",
    /** Detail line for a failed turn, in release builds (#640).
     *  Same wording as the zh original (WorkBuddy-style catch-all).
     *  The raw upstream error stays in the log; dev builds still show it verbatim. */
    errorUnknown:
      "Something went wrong — it may be insufficient balance or a server hiccup. Please try again later.",
    /** The reply hit the upstream token/length cap — content is short. Facts only:
     *  we don't know whether max_tokens is too small or the input filled the window. */
    reasonLength: "✂ Reply was truncated",
    /** Blocked by the provider's content policy (upstream `content_filter`). */
    reasonContentFilter: "✂ Reply was blocked by content policy",
    more: "More",
    jumpToLatest: "Jump to latest",
    loadingOlder: "Loading earlier messages…",
    collapseWorkbench: "Collapse workbench panel",
    expandWorkbench: "Expand workbench panel",
  },

  /** Full-screen overlay for images / diagrams (`$lib/ui/lightbox.ts`). */
  lightbox: {
    close: "Close",
    /** The three action buttons in the top-right (shown on hover) */
    openFile: "Open with default app",
    revealInFolder: "Show in folder",
    saveAs: "Download",
    /** First-run hint — shown **once**, teaching a gesture with no visible affordance */
    zoomHint: "Scroll to zoom · drag to pan when zoomed",
    /** Generic failure toast for the three action buttons (details in console) */
    actionFailed: "Action failed",
  },

  /**
   * File cards (#1285) — the right-click menu on a local-file card in the chat
   * bubble, plus the copy feedback.
   *
   * ⚠️ Its own namespace instead of reusing the `lightbox` strings with the same
   * meaning: the lightbox buttons are icon-first, this menu is text-first, and
   * the two will not change wording for the same reason.
   */
  fileCard: {
    openWithDefault: "Open with default app",
    /** Same criterion as `contract.ts:revealInFolder`: select the file, don't open its folder */
    revealInFolder: "Show in folder",
    copyPath: "Copy path",
    copied: "Path copied",
    copyFailed: "Copy failed",
  },

  /**
   * "Click to play" card for video-site URLs (#719, `lib/markdown/video-embed.ts`)
   * and for video **files** (#962, `lib/markdown/video-file.ts`) — shared labels.
   */
  video: {
    play: "Click to play",
    openOriginal: "Open on site",
    openFile: "Open in system player",
    local: "Local video",
    remote: "Remote video",
    failed: "Can't open (missing file or unsupported format)",
  },

  /**
   * Audio **file** card (#1495). Only the meta line differs from `video.*` —
   * `play` / `openFile` / `failed` are reused by the caller.
   */
  audio: {
    local: "Local audio",
    remote: "Remote audio",
  },

  /**
   * 3D model viewer (`model` tier, `ModelView.svelte`, 2026-12-19) — `.glb` only.
   */
  modelViewer: {
    loading: "Loading model…",
    grid: "Grid",
    axes: "Axes",
    resetView: "Reset view",
    navHint:
      "Drag to orbit · right-drag to pan · wheel to zoom · W/S forward/back · A/D left/right · Q/E up/down · arrow keys pan · double-click to reset",
    noMesh: "This model has no meshes to show",
    webglFailed: "WebGL failed to start (unsupported or disabled in this environment)",
  },

  editor: {
    attach: "Add file",
    submit: "Submit",
    imgBroken: "Missing",
    imgFailed: "File is missing or unreadable",
    openFailed: "Can't open this file",
    /** Label on the attachment card's open button (#680). */
    openFile: "Open",
    /** Extra hint when a **link** failed and its href was a relative path. */
    linkRelative:
      "(This is a relative path — resolved against legion's launch directory, not the agent's home. Ask the agent to use an absolute path.)",
    resize: "Resize input height",
    resizeHint: "Drag to resize, double-click to reset",
    /**
     * Web search toggle (#855) — the **off-state** `aria-label`.
     *
     * ⚠️ No longer rendered as visible text on the button (icon only).
     * It is the name screen readers / automation get — keep it.
     */
    webSearch: "Web search",
    webSearchOn: "Web search: on",
    webSearchOnHint:
      "On: the agent can search the web. Each call spends dgc credits. Click to turn off (takes effect next turn).",
    webSearchOffHint:
      "Off: the agent cannot search the web. Click to turn on — each search spends dgc credits (takes effect next turn).",

    /**
     * ⭐ **Research / curated datasets** (#867) — the second paid-capability chip.
     *
     * ⚠️ Labelled 「调研」 but the tooltip must say it only controls step ②.
     *    A real background check is three steps: ① find leads
     *    (`legion-websearch`) → ② gather evidence (`legion-datapro`, this toggle)
     *    → ③ synthesize (the LLM writes it). Without that caveat users will think
     *    turning this on = "entering research mode".
     */
    dataPro: "Research: curated datasets",
    dataProOn: "Research: curated datasets (on)",
    dataProOnHint:
      "On: the agent can query authoritative datasets (business registry / finance / academic). Each call spends dgc credits. ⚠️ It only covers finding the records — finding leads still goes through web search. Click to turn off (takes effect next turn).",
    dataProOffHint:
      "Off: the agent cannot query curated datasets. Click to turn on — each call spends dgc credits (takes effect next turn).",
  },

  /**
   * ⭐ **Right-dock tab container + launchpad** (#239 step 2).
   *
   * ⚠️ This used to be split in two blocks (an above `workbench` block meant
   * "open = register / close = unmount"). That block had no consumer since the
   * right dock shipped (2026-11-11) and #844 removed it — only this one is left.
   * The ✕ on a tab closes the **berth**, not the app.
   */
  dock: {
    launchTitle: "Open an app",
    launchHint: "Pick an app to open it in this column",
    launchEmpty: "No apps available yet",
    /** Tool launcher (#1701) — subtitle of a no-entrypoint MCP app card. */
    toolLauncherCard: (n: number) =>
      `${n} ${n === 1 ? "tool" : "tools"} · ask a partner to call one`,
    /** Dialog hint: what happens after picking a tool */
    toolLauncherHint:
      "Pick a tool and a partner will call it once — its UI shows up in this column.",
    /** Fallback ①: no description on a tool, but it has required args */
    toolLauncherRequired: (required: readonly string[]) => `Required: ${required.join(", ")}`,
    /** Fallback ②: no description and no required args */
    toolLauncherNoDesc: "No description",
    /** Built-in app card text (#1555) — the catalogue holds keys only */
    catalog: {
      docName: "Delivery",
      docSrc: "Built-in · Agent deliverables viewer",
      browserName: "Browser",
      browserSrc: "Built-in · Live view of this partner's browser",
    },
    addTab: "New tab",
    addTabDisabled: "You're already on the launchpad — just pick an app below",
    closeTab: "Close this tab",
    blankTab: "New tab",
    resize: "Drag to resize the right dock",
    backToChat: "Back to chat",
    /** ⭐ 「… delivered N」那条（#1116） */
    pendingSummary: "{names} delivered {n}",
    pendingNameSep: ", ",
    pendingSummaryMany: "{k} people delivered {n}",
    pendingGroupCount: "delivered {n}",
    pendingOpen: "Open",
    pendingAgoNow: "just now",
    pendingAgoMin: "{n} min ago",
    pendingAgoHour: "{n} h ago",
    pendingAgoDay: "{n} d ago",
    /** Hover text of the expand/collapse row */
    pendingHint:
      "Docs an agent showed while you were in another session wait here — they never steal your view",
    needsMount: "This workbench has no MCP server yet — a placeholder in the catalog, not a usable app",
    needsAgent: "No conversation selected — workbench instances are per-conversation, pick a partner first",
    appLoading: (name) => `Loading ${name}…`,
    appEmptyTitle: (name) => `${name} has nothing yet`,
    appEmptyDetail: (tool) =>
      `Ask a partner to call ${tool} in the chat — the content will show up here.`,
    appErrorTitle: (name) => `${name} couldn't open`,
    /** "Help me" button on the empty / error screen (#1659) — see zh.ts. */
    appHelp: "Help me",
    /**
     * The whole message sent to the agent by "Help me" — see zh.ts.
     * Four facts: server id (so the agent can attach it itself) · tool name ·
     * required list · raw error text. `required = null` = unknown ⇒ omit that part.
     */
    appHelpMessage: (
      server: string,
      tool: string,
      required: readonly string[] | null,
      error: string | null,
    ) => {
      let s = `Please call ${tool} on the MCP server "${server}" once — I want to see its UI.`;
      if (required !== null) {
        s +=
          required.length > 0
            ? ` Required arguments: ${required.join(", ")}.`
            : " It has no required arguments.";
      }
      if (error) s += ` It errored when opening: ${error}`;
      return s;
    },
    castStarting: "Connecting to the browser view…",
    castIdle: "No cast yet — click to watch this partner's browser",
    castNoBrowserTitle: "This partner hasn't opened a browser yet",
    castNoBrowser: "Ask it to open a browser first — the view will show up here.",
    castErrorTitle: "Browser view didn't connect",
    castRetry: "Retry",
    castRetryHint: "Still not working — close this tab and open it again",
    castAlt: "Live browser view",
    /**
     * Cast toolbar (Phase3 · B control channel) — back / forward / reload / address bar.
     *
     * These only navigate; they do not take over (spec §0.1).
     */
    castNav: {
      back: "Back",
      forward: "Forward",
      reload: "Reload",
      go: "Open this address",
      addressPlaceholder: "Type an address and press Enter…",
      openExternal: "Open in system browser",
      failed: "Navigation failed",
      dismiss: "Dismiss this notice",
    },
    docApp: {
      noDoc: "No document open yet",
      reading: "Reading…",
      open: "Open document",
      reload: "Reload",
      saveAs: "Save as",
      openAnother: "Open another…",
      openFailed: (msg) => `Failed to open: ${msg}`,
      /** #1468 空态：最近打开的搜索框 / 列表三态 / workspace 入口 */
      searchRecent: "Search recently opened…",
      recentTitle: "Recently opened",
      recentEmpty: "No recently opened documents yet",
      recentNoMatch: "No matches in recently opened",
      recentLoading: "Loading recent documents…",
      recentFailed: (msg) => `Couldn\u2019t load recent documents: ${msg}`,
      openWorkspace: "Open agent workspace",
      workspaceFailed: (msg) => `Couldn\u2019t open workspace: ${msg}`,
      more: "More actions",
      openWithDefault: "Open with default app",
      revealInFolder: "Show in folder",
      notLoaded: "Couldn\u2019t load this one \u2014 hit \u201cReload\u201d above to retry",
      noInput: "The chat input isn't ready — open the chat first",
    },
  },

  viewer: {
    missingFile: "Missing ?file= parameter",
    loading: "Loading…",
    unsupported: "legion can't open this format",
    openWithSystem: "Open with default app",
    textTruncated: (total: number, limit: number) =>
      `Large file (${total.toLocaleString()} characters) — showing the first ${limit.toLocaleString()}`,
    codeTruncated: (total: number, limit: number) =>
      `${total.toLocaleString()} lines — showing the first ${limit.toLocaleString()}`,
    codeTooLargeToHighlight: "Large file — syntax highlighting skipped (content shown in full)",
    codeNoHighlighter: "No syntax highlighter for this file type (content still shown)",
    parseFailed: "Couldn't open this document",
  },

  docViewer: {
    annotationsWithCount: (n) => `Annotations (${n})`,
    listTitle: "Annotations in the file",
    listHint: "this is what the agent reads",
    empty: "No annotations yet",
    markSelection: "Mark this",
    authorUser: "user",
    authorAgent: "agent",
    inkNoText: "(freehand, no text)",
    pageOf: (page, total) => `Page ${page} / ${total}`,
    zoom: (pct) => `${pct}%`,
    zoomOut: "Zoom out",
    zoomIn: "Zoom in",
    close: "Close document",
    openedExternal: (browser) => `Opened in ${browser}`,
    someBrowser: "the browser",
    loading: "Opening document…",
    openFailed: (why) => `Could not open: ${why}`,
    refreshFailed: (why) => `Could not refresh annotations: ${why}`,
    written: (segments) =>
      segments > 1 ? `Saved to file (${segments} segments)` : "Saved to file",
    writeFailed: (why) => `Could not save: ${why}`,
    emptyFile: "The file came back empty (0 bytes)",
    pptxMissing: (n, declared) =>
      `${n} slide${n === 1 ? "" : "s"} could not be read (the file has ${declared})`,
    pptxBroken: (pages) =>
      pages.length === 1
        ? `Slide ${pages[0]} could not be read`
        : `Slides ${pages.join(", ")} could not be read`,
    pptxEmpty: "None of the slides in this presentation could be read",
    pptxSlideCount: (n) => `${n} slide${n === 1 ? "" : "s"} total`,
    pptxAndMore: (total) => `, ${total} slides in all`,
    pptxXmlBroken: "Malformed XML",
    pptxNotZip:
      "This is not a valid pptx (its zip structure could not be read — it may be truncated or misnamed)",
    /** xlsx: sheet picker (multiple sheets must be switchable, never flattened) */
    xlsxSheetLabel: "Sheet",
    /** xlsx: parsing state — a >500KB file blocks the main thread for a second */
    xlsxParsing: "Parsing spreadsheet…",
    /** xlsx: rows were cut — always say how many the file has */
    xlsxTruncated: (shown, total) =>
      `Showing the first ${shown} rows (the file has ${total})`,
    /** xlsx: cut because of the cell cap (different reason: the table is wide) */
    xlsxTruncatedWide: (shown, total) =>
      `The table is too wide — showing the first ${shown} rows (the file has ${total})`,
    /** xlsx: formulas with no cached value (shown as the formula text) */
    xlsxPending: (n) =>
      `${n} formula${n === 1 ? "" : "s"} had no cached value (shown as the formula)`,
    /** xlsx: this sheet has nothing in it */
    xlsxEmptySheet: "This sheet is empty",
    /** xlsx: the whole workbook has no sheets */
    xlsxNoSheets: "This workbook has no sheets",
    /** xlsx: row-number column header (screen readers only) */
    xlsxRowHeader: "Row",
    /** xlsx: the package itself will not parse (also hits .xls renamed to .xlsx) */
    xlsxNotZip:
      "This is not a valid xlsx (its zip structure could not be read — it may be truncated, misnamed, or an old .xls)",
    /** Opened it in the side panel (#914) */
    openedInDock: "Opened in the side panel",
  },

  account: {
    signedOut: "Not signed in",
    noData: "—",

    todayUsed: "Used today",
    monthUsed: "Used this month",
    balance: "Balance",
    unitCredits: "credits",
    openSettings: "Open account settings →",
    signInToSync: "Sign in to sync credits and devices",
    lowHint: "Credits running low · Top up →",
    outHint: "Out of credits · Top up →",

    title: "My account",
    subtitle: "Identity, credits and devices",
    signOut: "Sign out",
    groupQuota: "Credits",
    creditsBalance: "Credit balance",
    recharge: "Top up",
    monthProgress: (used: string, quota: string) => `Used ${used} / ${quota} this month`,
    resetMonthly: "Resets on the 1st",
    details: "Details →",
    groupDevices: "Devices",
    thisDevice: "This device",
    otherDevices: (n: number) => `${n} more device(s)`,
    manage: "Manage →",
    groupSecurity: "Security",
    password: "Password",
    passwordHint: (when: string) => `Last changed ${when}`,
    change: "Change",
    twoFactor: "Two-factor auth",
    twoFactorHint: "One extra check at sign-in",
    groupData: "Data",
    exportData: "Export my data",
    exportDataHint: "Chats, documents and settings in one file",
    exportAction: "Export",
    deleteAccount: "Delete account (irreversible)",
    deleteContinue: "Continue →",

    gateTitle: "Not signed in yet",
    gateBody:
      "Once you sign in, your credits, devices and usage follow the account — same you on any machine.",
    signInOrRegister: "Sign in / Sign up",
    useLocally: "Use locally for now",
    gateNote: "legion works without signing in; credits just won't be tied to an account",
    signedInPlaceholder: "Shown after signing in",

    alertLow:
      "Credits almost used up — the current session won't be cut off, but new tasks will be blocked.",
    gotIt: "Got it",

    loadFailed: (why: string) => `Could not read account info: ${why}`,

    /* ── Account page (redesigned 2026-11-12) ── */
    planPro: "Pro",
    planPersonal: "Personal",
    editProfile: "Edit profile",
    manageCenter: "Open management console",

    remainingCredits: "Credits left",
    creditsOf: (total: string) => ` / ${total}`,
    buyCredits: "Buy credits",
    creditsHint: "Credits are spent on conversations and tool calls, deducted by actual usage.",
    /** Balance refresh failed (#618) — the number shown below may be stale. */
    refreshFailed: "Couldn't refresh balance",
    staleJustNow: "showing the value read just now",
    /** LLM 401 diagnosis (#621) — each line must say what to DO, not just what's wrong. */
    diagnoseLlm: "Diagnose LLM connection",
    diagnosing: "Diagnosing…",
    diagQuotaExhausted: (balance: number) =>
      `Not enough credits (balance ${balance}) — please top up. Signing in again won't help (the token never changes).`,
    diagMirrorLagging: (remain: number) =>
      `Top-up hasn't reached the gateway yet (gateway balance ${remain}) — please retry in a few seconds.`,
    diagKeyInvalid: "The LLM token is invalid — please sign in again.",
    diagUnknown: (why: string) => `Couldn't determine the cause: ${why}`,
    diagNotSupported: "Diagnosis isn't available here (local dev credentials).",
    diagFailed: (why: string) => `Diagnosis request failed: ${why}`,
    diagIntro:
      "When a model call fails with invalid token, diagnose first — it may be a credit issue, not a bad token.",
    staleMinutes: (n: number) => `showing the value read ${n} min ago`,
    staleHours: (n: number) => `showing the value read ${n} h ago`,
    staleDays: (n: number) => `showing the value read ${n} d ago`,
    staleUnknown: "showing an older value",
    creditsBase: "Plan credits",
    creditsBonus: "Bonus credits",
    creditsPurchased: "Purchased",
    creditsReward: "Platform rewards",
  },

  /**
   * ⭐ Sidebar footer usage summary (today's tokens / lifetime estimated USD).
   * Replaces the account name so screenshots do not leak the account.
   */
  usage: {
    noData: "—",
    today: "Today {n} tokens",
    costApprox: "Today est. ≈ {usd}",
    costAtLeast: "Today est. ≥ {usd}",
    todayDetail: "Today {calls} calls · input {in} (cached {cached}) / output {out}",
    todayDetailNoCache: "Today {calls} calls · input {in} / output {out}",
    unpricedHint: "{n} model(s) have no price — estimate is a lower bound",
    priceHint: "Price table {date} ({source})",
  },

  /**
   * **Top-up dialog** (#655) — every string for the top-up flow.
   */
  topup: {
    title: "Buy credits",
    subtitle: "Credits are used for chat and tool calls. Pay as you go, they never expire.",
    entry: "Buy credits",

    loading: "Loading plans…",
    plansFailed: "Couldn't load plans",
    plansFailedHint: "Can't reach the server, so prices aren't available. Your network is fine — the service may be under maintenance. Try again in a moment.",
    retry: "Retry",
    cancel: "Cancel",
    /*
     * ⚠️ No refund-policy sentence here any more — removed entirely (owner's call,
     * 2026-12-04), not reworded. The info is delivered **before the payment action**
     * by dgc's `/pay` page (both branches gate on a required checkbox whose text
     * already carries "refunds: email 303359166@qq.com").
     *
     * Keeping a copy here = a second source of truth for the same promise, which
     * has to be aligned by hand and **doesn't fail when it drifts**.
     * See zh.ts for the full reasoning + the code evidence.
     *
     * Guards live in `i18n/topup-copy.test.ts`: no absolute "non-refundable",
     * any "email" must carry an address, and `refundNote` must not come back.
     */
    /** The primary footer button while **nothing is selected** — neutral. See zh.ts. */
    payAction: "Continue",
    chooseHint: "Choose a plan",
    payWith: (amount: string) => `Pay ${amount}`,
    remaining: (minutes: number, seconds: number) =>
      minutes > 0 ? `${minutes} min ${seconds} s` : `${seconds} s`,
    noPayUrl: "This order has no usable payment link (it may have expired). Please place a new order.",
    samePrice: (unit: string) => `Same unit price for all plans (${unit} per credit)`,
    unitCredits: "credits",
    noPlans: "No plans available right now",

    creating: "Creating order…",
    pleaseWait: "Please wait",
    createFailed: "Couldn't create the order",
    /** ⭐ Fact only — the advice lives in `canRetry` / `cannotRetry`, decided by `payErrorAction`.
     * One generic sentence can't be true for every error kind; this one used to say
     * "try again later" and contradicted `cannotRetry` on the same screen (#1365).
     * Contract pinned in `i18n/topup-copy.test.ts`. */
    notCharged: "This isn't your fault. You have not been charged.",
    /** `payErrorAction === "retry"` (network blip / 5xx / bad response). */
    canRetry: "You can try again in a moment.",
    /** 4xx without a way out (409 / 422) — `payErrorAction === "giveUp"`.
     * ⚠️ No advice at all: not "try again later" (contradicts the locked button),
     * not "try again later today" (only true for 409), and not "close and reopen"
     * (only true for 400 — reopening a 409 shows the same plans and posting again is
     * still a 409, since `/plans` ignores the checkout switch). Contract: `i18n/topup-copy.test.ts`. */
    cannotRetry:
      "This step isn't available right now — doing the same thing again gives the same answer.",
    /** 400 — `payErrorAction === "refreshPlans"`.
     * One status, several subclasses (`UnknownPlanError` unknown plan code,
     * `PlanNotAvailableError` not sold in this region) — the wording must hold for the
     * **whole 400 class**, not just the region case. `store.open()` starts with `reset()`
     * and refetches `/plans`. */
    refreshPlans:
      "Closing and reopening this dialog fetches the plans again.",
    /** Session expired — the user needs to sign in again, not retry. */
    needRelogin: "Your session has expired. Please sign in again before buying credits.",
    createTimeoutMaybeCreated:
      "If that was a network timeout, the order may already have been created. Check the account page before ordering again.",

    waitingSub: "Order created, waiting for payment",
    waitingTitle: "Waiting for payment",
    /** ⚠️ Not "Alipay checkout page" — the first page is **our own** checkout
     * page (consent + amount confirmation); Alipay comes after. Saying "Alipay"
     * makes users think the wrong thing opened. */
    openedInBrowser: "The checkout page is open in your default browser. Please complete the payment there.",
    autoUpdate: "This page will update automatically once you've paid — no need to refresh.",
    orderNo: "Order",
    amountLabel: "Amount",
    creditsLabel: "Credits",
    expiresLabel: "Expires",
    expiresSuffix: "from now",
    polling: "Checking payment status automatically",
    checkNow: "Check now",
    noActionNeeded: "Nothing to do after paying",
    reopen: "Reopen payment page",
    close: "Close",
    openFailed: "Couldn't open the browser",

    paidTitle: "Payment successful",
    paidDesc: (credits: string) => `${credits} credits added. You're good to go.`,
    currentBalance: "Current balance",
    balanceUpdating: "Updating…",
    done: "Done",

    expiredTitle: "Order expired",
    expiredDesc: "This order wasn't paid in time and has been closed.",
    expiredNoCharge: "You have not been charged. You can place a new order.",
    reorder: "Order again",

    refundedTitle: "This order was refunded",
    /**
     * ⚠️ Two previous versions were each wrong in the same way — vouching for
     *    something a human does later, not something code guarantees:
     *    "returned to your original payment method, usually within 1–3 business days"
     *    (a flow we cannot execute), then "the credits reversed" (equally unfounded).
     *
     * **Refunds are handled manually, never by code** (owner's call, 2026-12-04).
     * How much goes back, whether credits are clawed back and by how much, is the
     * operator's decision at that moment — not logic. dgc has no code that writes an
     * order as `refunded`, and the gateway protocol only has `create_pay_url` /
     * `verify_notify`. So legion cannot assert either half. See zh.ts for the evidence.
     */
    refundedDesc: () => "This order has been refunded. Refund timing depends on your payment provider, and your credit balance is shown on the account page.",
    refundedContact: "If you have questions, email 303359166@qq.com with the order number.",

    unknownTitle: "Payment status needs confirmation",
    unknownDesc: (raw: string) => `The server returned a status we don't recognise yet (${raw}).`,
    unknownDontPay: "Please do not pay again. Check your balance on the account page later, or email 303359166@qq.com.",
    checkAgain: "Check again",
    gotIt: "Got it",

    pollFailedTitle: "Couldn't check payment status",
    pollFailedDesc: "Three failed attempts in a row, so we can't confirm right now.",
    pollFailedSafe: "If you already paid, your credits are safe — the ledger is kept server-side, independent of this window.",
    later: "Later",
    recheck: "Check again",

    closeConfirmTitle: "Payment isn't finished",
    closeConfirmSub: (expires: string) => `This order is held for another ${expires}`,
    closeConfirmDesc: "If you close now, you can still finish the payment in your browser — credits are added automatically once it succeeds. You don't need to come back here.",
    closeConfirmDesc2: "This window just won't show the result. Check your balance on the account page.",
    keepWaiting: "Keep waiting",
    closeAnyway: "Close anyway",

    devBadge: "DEV",
    devFakeGateway: "dev environment — payments go through the fake gateway",
    devFakeGatewayHint: "Opening pay_url shows a fake checkout page with a \"simulate successful payment\" button. Clicking it marks the order as paid. This is expected, not a bug.",

    unsupported: "Top-up isn't available in this environment",
    notLoggedIn: "Please sign in before buying credits",
  },

  /**
   * **登录页**（issue #552）。
   *
   * ⚠️ 这里**没有** password / forgot / signup / oauth 这几个词 ——
   * 那是因为 legion 的登录方式真的不允许它们存在：
   * 邮箱验证码（两段式）、首次登录自动建号、没有密码。
   */
  auth: {
    /** 产品名 —— 跟侧栏顶部那个一致 */
    appName: "legion",
    title: "Sign in to legion",
    subtitle: "Sign in with a one-time code — no password needed.",

    /** 两条路：邮箱 / 手机 */
    channelEmail: "Email",
    channelPhone: "Phone",

    emailLabel: "Email",
    emailPlaceholder: "you@example.com",
    emailInvalid: "That doesn't look like an email",

    phoneLabel: "Phone number",
    phonePlaceholder: "138 0000 0000",
    phoneInvalid: "Enter an 11-digit phone number",

    sendCode: "Send code",

    codeLabel: "Code",
    /** 把码发到哪了 */
    codeSentTo: (email) => `Sent to ${email}`,
    codeInvalid: "Enter the 6-digit code",
    signIn: "Sign in",

    /** 倒计时未结束 */
    resendIn: (seconds) => `Resend in ${seconds}s`,
    resendNow: "Resend",

    /** 回到第一步（邮箱/号码打错了） */
    changeEmail: "Use a different one",

    /** 退出登录后在侧栏 toast 里说一句 */
    signedOut: "Signed out",

    // ── 等待中（**真会等 2-5 秒**）──
    sending: "Sending…",
    signingIn: "Signing in…",
    signingOut: "Signing out…",

    /**
     * 失败文案 —— 按 `reason` 分，不按 `message` 分。
     * `invalidRequest` 不能写 "please retry"：那是我方请求拼错，重试没用。
     */
    errBadCode: "That code is wrong or has expired",
    errRateLimited: "Too many requests — wait a moment",
    errSessionExpired: "Your session expired — sign in again",
    errNetwork: "Network problem — check your connection",
    errNotSignedIn: "Not signed in",
    errMisconfigured: "Service unavailable (configuration issue on our side)",
    errInvalidRequest: "Request failed — this is a legion bug, please report it",
    errUnknown: "Something went wrong — try again later",

    /** 退出失败 —— 界面仍显示已登录 */
    signOutFailed: "Sign-out failed — network or server problem, try again later",

    /** 启动时还在读登录态 */
    checking: "Checking sign-in status…",
  },

  workbenchEvent: {
    opened: (name, agent) => `Opened "${name}" · registered to ${agent}`,
    closed: (name, agent) => `Closed "${name}" · unmounted from ${agent} (history kept)`,
    // `collapsed` / `expanded` removed 2026-11-22 (open/close no longer says anything).
    // Toggling the panel is a **reversible visual state**, not an event worth a chat line.
    spokeForYou: (text) => `Workbench speaks for you: ${text}`,
    otherSession: (agent) =>
      `That came from ${agent}'s workbench · not this session's landing spot`,
  },

  status: {
    noUiTool: (tool, available) =>
      `No UI-bearing tool "${tool}" on the server (available: ${available})`,
    /** Building the bridge failed to read the app version (IPC error). Not fatal — says it out loud. */
    noVersion: (reason: string) => `Couldn't read the app version (the View will see an empty one): ${reason}`,
  },

  settings: {
    title: "Settings",
    close: "Close",

    groupAccount: "Account",
    navAccount: "My account",
    groupInterface: "Interface",
    groupPlatform: "Platform",
    groupAbout: "About",

    navAppearance: "Appearance",
    navShortcut: "Shortcuts",
    navGeneral: "General",
    navTools: "Platform tools",
    navProviders: "Model providers",
    navModel: "Models",
    navAuth: "Permissions",
    navAbout: "About legion",
    /* Open-source licenses (#1587) — reads the bundled THIRD-PARTY-NOTICES.md */
    navLicenses: "Open-source licenses",

    /* ⭐ Webhook receiver (#1534) — Gitea / CI POST here → mail inbox */
    navWebhook: "Webhook receiver",
    webhookSection: "Webhook receiver endpoint",
    webhookSectionHint:
      "External services POST events to /api/webhook and they land in the recipients' inbox as a message",
    webhookRunning: "Listening:",
    webhookNotRunning: "Not listening",
    webhookTargetUrlLabel: "Target URL",
    webhookTargetUrlEmpty: "Shown once address and port are filled",
    webhookTargetUrlHint:
      "Built from the listen address and port above — it only listens after you save and turn it on.",
    webhookBindLabel: "Listen address (IP)",
    webhookBindHint:
      "One IP only (e.g. 192.168.0.8). 0.0.0.0 is rejected — that's every interface; 127.0.0.1 is this machine only.",
    webhookPortLabel: "Port",
    webhookLoopbackHint:
      "Bound to loopback (127.0.0.1) only — if requests come from another machine, put this machine's NIC IP above.",
    webhookTokenLabel: "Authorization header token",
    webhookTokenHint:
      "In the caller's auth header put `Authorization: Bearer <token>` (or the token alone). After rotating, update the old value wherever it is set.",
    webhookRotate: "Rotate",
    webhookMutedLabel: "Mute list",
    webhookMutedHint:
      "Anyone switched on is skipped. One built-in rule: the trigger's own agent is never notified (CI events excepted — the trigger gets the CI result).",
    webhookMutedExtraLabel: "Also in the list (not in the agent roster)",
    webhookMutedRosterEmpty: "Could not read the agent roster — showing only saved entries",
    webhookUnparsedMuted: "Ignored entries (typo)",
    webhookSave: "Save & apply",
    licensesLoading: "Loading open-source licenses…",
    licensesFailedTitle: "Could not load the open-source licenses",
    licensesFailedHint: "This list ships with the installer (licenses/THIRD-PARTY-NOTICES.md). It is missing if the install is incomplete.",
    licensesRetry: "Retry",
    licensesExcerpt: (shown: number, total: number) => `Showing the first ${shown} of ${total} lines`,
    licensesMore: "View more",
    /* Feedback (#1234 / #1557) — the settings section */
    navFeedback: "Feedback",
    feedbackSub: "Hit a problem, or have an idea? Tell us directly.",
    feedbackCategoryLabel: "Type",
    feedbackCatBug: "Bug",
    feedbackCatIdea: "Idea",
    feedbackCatOther: "Other",
    feedbackMessageLabel: "Message",
    feedbackMessagePlaceholder: "What happened / what you would like",
    feedbackMessageHint: (n: number) => `Required, up to ${n} characters. Please leave out passwords and keys.`,
    feedbackContactLabel: "Contact (optional)",
    feedbackContactPlaceholder: "Email / WeChat / QQ",
    feedbackContactHint: "In case we need to follow up. Optional.",
    feedbackSubmit: "Send feedback",
    feedbackSubmitting: "Sending…",
    feedbackSent: "Sent — thanks for your feedback",
    feedbackQueued: "No network — saved locally, will retry automatically",
    feedbackRateLimited: "Too many submissions — will retry automatically later",
    feedbackAuthFailed: "Feedback channel is misconfigured — saved locally",
    feedbackEmpty: "Write something first",
    feedbackTooLong: (n: number) => `Too long (max ${n} characters)`,
    feedbackContactTooLong: (n: number) => `Contact is too long (max ${n} characters)`,
    feedbackRejected: "The server rejected the message",
    soon: "later",

    appearanceSub: "How legion looks",

    /* ── General (#155) — "no better home + global effect" ──
       ⚠️ This section's charter is "no better home AND global", **not** "misc bucket".
          It tends toward a junk drawer; ask first whether something belongs elsewhere. */
    generalSub: "Settings that belong nowhere else but affect everything",

    presenceSection: "Presence",
    presenceSectionHint:
      "How long legion waits without seeing any input before it decides you left. Agents use this to decide whether they may act on their own.",
    presenceIdleLabel: "Away after no input for",
    presenceIdleUnit: "{n}s",
    presenceIdleMinutes: "{n} min",
    presenceIdleSecondsOnly: "{n}s",

    /* MCP tool mounting (#1135) — attach TTL */
    mcpTtlSection: "MCP tool mounting",
    mcpTtlSectionHint:
      "After an agent attaches an MCP server, how long it may sit unused before being detached. Detaching leaves the server running — it only stops occupying the agent's context.",
    mcpTtlLabel: "Detach after unused for",
    mcpTtlForever: "Never",
    mcpTtlHintForever: "Default: stays attached until you detach it or restart legion.",

    /* Mail attachment cache cleanup (#1678 C2) — how many days disk blobs are kept */
    mailKeepSection: "Mail attachment cache cleanup",
    mailKeepSectionHint:
      "Incoming images / files are kept as a copy on this machine. Older than this many days, that copy is removed (the message itself stays).",
    mailKeepLabel: "Delete copies older than",
    mailKeepDays: "{n} days",
    mailKeepNever: "Never",
    mailKeepHintDefault: "Default: 30 days. Takes effect within an hour (the pump checks once an hour).",
    mailKeepHintNever: "Never = attachment files stay on disk until you delete them.",
    mailKeepSaveFailed: (why: string) => `Not saved: ${why}`,

    /* Launch at login (#1719) — the top card on the General page */
    autostartSection: "Launch at login",
    autostartHint:
      "Start legion automatically after you log in. Off by default — the startup entry is only written when you turn it on.",
    autostartLabel: "Launch at login",
    autostartOn: "On",
    autostartOff: "Off",
    autostartDetail:
      "Starts with the main window, just like opening it yourself. This reflects the actual system state — disabling it in Task Manager's Startup tab flips this back to Off.",
    autostartSaveFailed: (why: string) => `Not saved: ${why}`,

    /* Agent-turn-end system notification (2026-12-21) — toast when unfocused; sound is Windows'. */
    notifyOnDoneSection: "Notify on completion",
    notifyOnDoneHint:
      "When a partner finishes a turn and the window isn't in front of you, a system notification lets you know. No interruption while the window is focused.",
    notifyOnDoneLabel: "Notifications",
    notifyOnDoneOn: "On",
    notifyOnDoneOff: "Off",
    notifyOnDoneDetail:
      "On by default. The sound is controlled by Windows (volume / Focus assist) — legion doesn't set one. Click a notification to jump to that partner's chat.",

    /* ⭐ Trust list (#1283) — seen addresses + label. **Mark only, never block**
       ⚠️ Never word it as "allowlist" / "blocking": registering only changes the marker. */
    mailContactsSub:
      "People who have written to you, or been written to. Give one a name = registered — it only marks them: it never blocks mail and never lets you write out to them.",
    mailContactsLoading: "Loading the trust list…",
    mailContactsError: "Couldn't load the trust list",
    mailContactsRetry: "Try again",
    mailContactsEmpty: "Nobody has written yet",
    mailContactsEmptyHint:
      "Anyone who writes to you (or is written to) shows up here by itself — no typing an address.",
    mailContactsStateUnknown: "Unregistered",
    mailContactsRegisteredAs: "Registered: {label}",
    mailContactsMeta: "{received} received · {sent} sent · last {at}",
    mailContactsOnlyInList: "In the list only — no mail seen yet",
    mailContactsName: "Register",
    mailContactsRename: "Rename",
    mailContactsDelete: "Delete",
    mailContactsLabelPlaceholder: "Who is this? (required)",
    mailContactsNotePlaceholder: "Note (optional)",
    mailContactsLabelRequired: "A name is required",
    mailContactsSave: "Save",
    mailContactsCancel: "Cancel",
    mailContactsSaveFailed: (why: string) => `Not saved: ${why}`,
    mailContactsNote:
      "Registering only changes the marker (\"Unregistered\" → \"Registered: name\"): it does not block mail, change waking, or allow sending to them.",

    /** ⭐ Self-check line — the only way to tell this works, since silence is normal */
    presenceSelfCheck: "Now: {state} · {detail}",
    presenceStatePresent: "present",
    presenceStateAway: "away",
    presenceStateUnknown: "not known yet",
    presenceDetailIdle: "last input {n} ago",
    presenceDetailManual: "set manually",
    presenceDetailNoSignal: "no input received yet",
    presenceThresholdSuffix: " · away after {n} idle",

    presenceMenuPresent: "Present",
    presenceMenuAway: "Away",
    presenceMenuHint: "Manual \"Away\" stays until you switch back to Present",

    presenceBadgeAwayManual: "You set \"Away\" — agents act on their own",
    presenceBadgeAwayIdle: "You\u2019ve been away {n} — agents act on their own",

    /* ⭐ Work signature (2026-12-26) — the user's own line; an axis of its own, not presence */
    signatureMenuLabel: (sig: string) => `Signature: ${sig}`,
    signatureMenuEmpty: "Signature…",
    signatureDialogTitle: "Work signature",
    signatureDialogHint:
      "One line about how you are right now — partners see it. It doesn't change your Present / Away status.",
    signatureOptionNone: "No signature",
    signatureClear: "Clear signature",
    signatureEditList: "Edit list",
    signatureDoneEdit: "Done",
    signatureAddPlaceholder: "Write your own signature…",
    signatureAdd: "Add",
    signatureRemove: "Remove this option",
    signatureEmptyList: "No options — use Edit list to add a few",
    signatureConfirm: "OK",
    signatureSaveFailed: (why: string) => `Not saved: ${why}`,

    /* ⭐ Language (#859) — 中文 / English are **the same in both tables**:
       a language name must not be translated (whoever looks for it needs to find it). */
    languageSection: "Language",
    languageSectionHint: "Interface text, and the language reported to partners",
    languageSystem: "Follow system",
    languageSystemCurrent: (name: string) => `Now: ${name}`,
    languageSystemHint: "Changes with the system language",
    languageZh: "中文",
    languageEn: "English",
    languageZhSub: "Interface entirely in Chinese",
    languageEnSub: "Interface entirely in English",
    themeMode: "Theme",
    themeAuto: "Auto",
    themeLight: "Light",
    themeDark: "Dark",
    themeAutoHint: "Auto = follow the system appearance",

    themeAutoSub: "Follows system",
    themeLightSub: "Always light",
    themeDarkSub: "Always dark",
    preview: "Preview",
    previewText: "Body text Aa 中文",
    previewSecondary: "secondary text",

    enterAnim: "Report entrance",
    enterAnimHint: "When a report appears at the end of a turn, pick a transition",
    enterAnimA: "Fade in",
    enterAnimB: "Fade + rise",
    enterAnimC: "Fade + scale",
    enterAnimD: "Blur to clear",
    enterAnimSample: "Found the root cause. It was not introduced by this change.",

    /* ── Shortcuts (first real content: Enter-to-send) ── */
    shortcutSub: "How the keyboard behaves",
    submitMode: "Enter to send",
    submitModeHint: "Chat input only",
    submitModeSend: "Enter sends",
    submitModeSendHint: "Shift + Enter makes a new line",
    submitModeCmdEnter: "Ctrl / ⌘ + Enter sends",
    submitModeCmdEnterHint: "Enter only makes a new line",
    submitModeDoubleEnter: "Double Enter sends",
    submitModeDoubleEnterHint: "One press for a new line, two to send",
    submitModeNewline: "Enter only makes a new line",
    submitModeNewlineHint: "Sending requires the button",

    /* ── Command keybindings (#304) ── */
    hotkeys: {
      title: "Command keys",
      hint: "Click a key to change it, Esc to cancel",
      search: "Search commands…",
      empty: "No matching commands",
      unbound: "Unbound",
      recording: "Press keys…",
      reset: "Reset",
      resetAll: "Reset all",
      count: (n: number) => `${n} items`,
      clash: (name: string) => `Also bound to “${name}” — the later one wins, but you should know`,
      recordingHint: "Press a new combination…",
      group: {
        chat: "Chat",
        interface: "Interface",
        navigation: "Navigation",
      },
      cmd: {
        chatAbort: "Stop generating (press twice)",
        voiceInput: "Voice input (hold to speak)",
        settingsOpen: "Open settings",
        toggleSidebar: "Toggle sidebar",
        focusInput: "Focus input",
        agentNext: "Next partner",
        agentPrev: "Previous partner",
      },
    },

    toolBadge: "Platform tool",
    toolInherit: "Inherited by every agent by default (platform-injected, not MCP)",
    openDoc: "Open document",
    docPathPlaceholder: "/path/to/document.pdf",
    docOpened: (name, pages) => `Opened ${name} (${pages} pages)`,
    docOpenFailed: (why) => `Could not open: ${why}`,
    showCopyRule: "Always opens a copy; the original is never modified. Use Save As to keep it.",
    showHint: "Same implementation the agent's tool call uses",
    noDebugYet: "(No debug entry for this tool yet)",

    toolsSub: "Capabilities legion itself gives to agents. Every agent inherits them — nothing to install.",

    /* ── Platform tools: grouping (#410 section 3, 2026-11-12) ── */
    toolGroupPresent: "Present",
    toolGroupPresentSub: "What the user gets to see",
    toolGroupWeb: "Web",
    toolGroupWebSub: "Going out to the internet (costs credits)",
    toolGroupSelf: "Self-check",
    toolGroupSelfSub: "The agent inspecting itself",
    toolGroupTodo: "To-dos",
    toolGroupTodoSub: "Read & write to-dos",
    toolGroupOther: "Other",
    toolGroupOtherSub: "Not grouped yet",

    /**
     * ⭐ One human-facing sentence per tool.
     *
     * ⚠️ NOT the same thing as `ToolDescriptor.description` — that one is
     * written for the agent ("this is your eyes"). Unknown names fall back to
     * `toolSummary(description)`, so registering a new platform tool does not
     * *require* touching this table.
     */
    toolSummary: {
      legion_show: "Pushes a document to the user — always a copy, never the original",
      "legion-websearch": "Web search via dgc — costs credits per call, on by default, turn off anytime",
      // ⚠️ Must exist alongside the line above: omitting it silently falls back to
      //    the tool's `description`, which reads as a long instruction to the model.
      "legion-datapro":
        "Curated datasets (business registry / finance / academic) — costs credits per call, on by default, turn off anytime",
      legion_vision: "Looks at local images — screenshots, UI mocks, charts",
      legion_account: "Reads account & quota — balance, used today / this month",
      legion_audit: "Shows what the agent itself did (tool-call log, latest 20)",
      legion_audit_detail: "The full record of one call (verbatim, untruncated)",
      legion_audit_dump:
        "Dumps a whole day of calls with full outputs to a file; returns only the path",
      legion_chat_dump:
        "Dumps a whole day of chat history to a file; tool bodies stay as audit seq pointers",
      legion_todo_list: "Reads entries (raw query, no \"mine\" filter)",
      legion_todo_my: "Assigned to me, still open",
      legion_todo_status: "Counts only, no bodies — use this for the big picture",
      legion_todo_groups: "Structure: groups → lists → what is ungrouped",
      legion_todo_add: "Creates an entry",
      legion_todo_update: "Edits text / status / assignee / due / tags / star",
      legion_todo_note: "Appends a note (append-only, no edit or delete)",
      legion_todo_claim: "Claims = assign to me + set status doing, in one go",
      legion_todo_delete: "Cancels (soft delete; data kept, reversible; own items only)",
    } as Record<string, string>,

    toolDebug: "Debug",
    toolDebugCollapse: "Collapse",
    toolsEmpty: "Could not load the platform tool list.",
    toolsRetry: "Retry",

    /* ── Partners (4th section) — list + create agent ── */
    navPartners: "Partners",
    /** ⭐ Trust list (#1283) — right after Partners: people outside the house */
    navContacts: "Trust list",
    partnersSub: "Agents living on this machine",

    partnersLoading: "Looking…",
    partnersEmpty: "No partners yet.",
    partnersError: (why: string) => `Couldn't load partners: ${why}`,
    partnersRetry: "Try again",

    /* ── Contacts (v3) ── */
    partnersSearch: "Search partners…",
    /* ⚠️ "no match" and "none at all" are two different empties */
    partnersNoMatch: (q: string) => `No match for “${q}”`,
    partnersBack: "Back to list",
    partnersPickOne: "Pick a partner",
    partnerRemove: "Remove",

    /* ══════════════════════════════════════════════════════════
       Partner detail · "Channel" tab (2026-11-29) — WeChat iLink binding
       ══════════════════════════════════════════════════════════ */
    partnersTabDetail: "Details",
    partnersTabChannel: "Channels",

    channelWeixin: "WeChat",
    channelWeixinDesc: "Once connected, this partner can talk to you through WeChat.",
    channelNotBound: "Not connected",
    channelConnect: "Connect WeChat",
    channelBoundTo: (name: string) => `Bound to “${name}”`,
    channelBoundToSelf: "Connected",
    channelBoundToOtherHint: (name: string) =>
      `One WeChat account can only bind to one partner. To move it here, disconnect it from “${name}” first.`,
    channelConflictTitle: "Several partners store WeChat credentials",
    channelConflictBody: (names: string) =>
      `${names} all have a WeChat token. One account can only bind to one partner — WeChat is not working at all right now. Remove the extra ones.`,
    channelNoAgents: "No partners yet. Create one, then bind WeChat to it.",
    channelLoadFailed: (why: string) => `Couldn't read binding state: ${why}`,
    channelRetry: "Retry",
    channelDisconnect: "Disconnect",
    channelDisconnectConfirm:
      "After disconnecting, this machine won't receive or send for this WeChat account anymore. Nothing changes on WeChat's side. Continue?",
    channelCustomEndpoint: "(custom endpoint)",
    channelApplyFailed: (why: string) =>
      `The change was saved, but the send/receive loop didn't switch over: ${why}. Restart Legion once.`,

    /* ── MCP channel projection (#1229 ④) ── */
    channelMcpSection: "MCP channels (connected now)",
    channelMcpLoadFailed: (why: string) => `Couldn't read MCP servers: ${why}`,

    loginTitle: "Scan to sign in to WeChat",
    loginBindNote: (name: string) => `This account will be bound to “${name}” — its messages will only go there.`,
    loginScanHint: "Scan this code with WeChat on your phone",
    loginWaiting: "Waiting for scan…",
    loginScanned: "Scanned. Tap “Confirm” on your phone.",
    loginExpired: "The QR code expired.",
    loginExpiredRetry: "Get a new one",
    loginConfirmed: "Signed in",
    /** ⚠️ Only shown when hot-apply **failed** — the success path never says "restart". */
    loginRestartNote: "Saved, but it didn't take effect automatically — restart Legion to apply it.",
    loginApplying: "Applying… (up to a minute, don't close the window)",
    loginApplied: "Live — you can send and receive on WeChat now.",
    loginApplyFailed: (why: string) => `Saved, but couldn't apply automatically: ${why}`,
    loginCancel: "Cancel",
    loginNeedVerifyCode: "WeChat wants a numeric verification code. This version has no input for it yet.",
    loginAlreadyBound: "This WeChat account is already bound somewhere else.",
    loginFailed: (why: string) => `Sign-in failed: ${why}`,
    loginQrFailed: "Couldn't fetch the QR code. Try again.",
    loginUnknownStatus: (raw: string) => `Unexpected sign-in status from upstream (${raw}).`,

    avatarPickTitle: "Change avatar",
    toastAvatarAfterCreateFailed: (why: string) =>
      `Partner created, but the avatar didn't save: ${why}. Click its avatar in the detail pane to retry`,
    avatarSaveFailed: (why: string) => `Avatar didn't save: ${why}`,
    avatarPickHint: "Pick a shape and a color. It shows in the sidebar, the chat header, and beside every message from this agent.",
    avatarPreviewLabel: "Preview",
    avatarPreviewHint: "Hit Save when you like it",
    avatarShape: "Shape",
    avatarColor: "Color",

    avatarSection: "Avatars",
    avatarSectionHint: "How your partners look beside you",
    avatarAnim: "Animation",
    avatarAnimHint: "When off, avatars are still images",
    avatarFollow: "Follow the pointer",
    avatarFollowHint: "Their eyes track your cursor",
    watermarkSection: "Chat watermark",
    watermarkSectionHint: "The large, faint avatar behind the chat",
    watermarkOn: "Show watermark",
    watermarkOnHint: "When off, the chat area has a plain background",
    watermarkAnim: "Watermark animation",
    watermarkAnimHint: "A light breathing motion, so it is not a static decal",
    watermarkFollow: "Watermark follows the pointer",
    watermarkFollowHint: "The whole watermark turns toward your cursor — it is large, so it may pull attention",
    /* ── figure display mode (2026-11-14) ── */
    figureSection: "Diagrams",
    figureSectionHint: "How ```mermaid diagrams in replies are shown",
    figureModeExpanded: "Expanded",
    figureModeExpandedHint: "Shown up to 500px tall (long diagrams get clipped; open full screen for all of it)",
    figureModeCollapsed: "Collapsed",
    figureModeCollapsedHint: "Only a title row — click to expand",
    figureExpandHint: "Click to expand",
    figureFullScreen: "Full screen",
    figureClose: "Close",
    /** #677: the "save as PNG" button in the fullscreen lightbox */
    figureSavePng: "Save as image",
    figureSavePngFailed: "Failed to save image",
    figureFailRender: "⚠ Diagram failed to render — raw source below",
    figureFailLoad: "⚠ Diagram library failed to load — raw source below",
    figureFailTimeout: "⚠ Diagram library timed out loading — raw source below",
    /** #548: error summary with line number */
    figureErrorAtLine: (line: number, message: string) => `Line ${line}: ${message}`,
    /** #640 follow-up: say it when the source was auto-repaired */
    figureRepaired: (count: number) => `Auto-fixed ${count} quote(s) inside labels`,
    /** #640 follow-up: repair rule → how to avoid the pitfall */
    figureRepairHelp: {
      escapedQuote:
        "To put a double quote inside a label, write #34; — mermaid has no backslash escapes inside quotes.",
    },
    /* mermaid diagram type names (the label in the card header) */
    figureKinds: {
      chart: "Chart",
      flow: "Flowchart",
      sequence: "Sequence",
      classDiagram: "Class diagram",
      state: "State diagram",
      er: "ER diagram",
      gantt: "Gantt",
      pie: "Pie chart",
      mindmap: "Mind map",
      timeline: "Timeline",
      journey: "User journey",
      git: "Git graph",
      quadrant: "Quadrant",
      generic: "Diagram",
    },
    save: "Save",

    newPartner: "New partner",
    noMemory: "No memory yet",

    createTitle: "New partner",
    rowId: "Handle",
    cancel: "Cancel",

    idPlaceholder: "e.g. adai",
    idHint: "Lowercase letters, digits, underscore",
    idTooShort: "At least 2 characters",
    idTooLong: "At most 24 characters",
    idNoUpper: "No uppercase — use lowercase",
    idNoChinese: "No Chinese characters — this is its name",
    idNoSpace: "No spaces",
    idBadChars: "Only lowercase letters, digits, underscore",
    idReserved: (v: string) => `"${v}" is a reserved name, pick another`,
    idTaken: "A partner with this id already exists",

    nickLabel: "Nickname",
    /* Random English name (nickname = id) shuffle button — fills the two fields, does not submit */
    nameShuffle: "Another one",
    nickPlaceholder: "e.g. Addy",
    nickHint: "What you call it — the badge and the sidebar avatar both use this name.",
    nickRequired: "Required",
    nickTooLong: "At most 12 characters",
    nickAvatarHint: (a: string) => `Falls back to "${a}" if you don't pick one`,
    nickAvatarPicked: "Avatar picked — click the avatar above to change it",

    personalitySection: "Personality",
    personalityDesc: "Pick a few strokes. Leaving them unset is fine — let it grow.",
    notSet: "Not set",
    /** ⭐ Voice preference (#1510) — male/female voice for chat TTS */
    voiceLabel: "Voice",
    voiceFemale: "Female ♀",
    voiceMale: "Male ♂",
    /** Note label (2026-12-14) — a user-written tag, display-only, not in context */
    noteLabel: "Note",
    noteEdit: "Edit",
    notePlaceholder: "Role, responsibility… (up to 200 chars)",
    noteEmpty: "No note yet",
    /** aria-label for the growth bar (issue #443) — screen readers only */
    growthBar: "Memory growth progress",
    /**
     * Growth bar numbers (issue #443): `136 / 160 (24 to go)`
     *
     * ⚠️ No unit word — the Lv label and the bar right next to it already say
     *    what's being counted. Kept in step with the zh string on purpose.
     */
    growthAmount: (count: number, next: number, remaining: number) =>
      remaining > 0 ? `${count} / ${next} (${remaining} to go)` : `${count} / ${next}`,

    axisExpressiveness: "Expressiveness",
    axisThinking: "Thinking",
    axisPosture: "Posture",
    axisTemperament: "Temperament",
    terse: "Terse", verbose: "Talkative",
    rigorous: "Rigorous", divergent: "Divergent",
    proactive: "Proactive", easygoing: "Easygoing",
    calm: "Calm", warm: "Warm",

    customSection: "Impressions",
    customDesc: "One word for what it feels like to be around it.",
    customPlaceholder: "Type and press Enter",
    tagLimitHint: (left: number, max: number) => `${left} more, ${max} characters each.`,
    tagTooLong: (over: number) => `${over} over — remove a few`,
    tagFull: (max: number) => `${max} already — click × on a tag, or press Backspace`,
    tagDuplicate: (v: string) => `"${v}" is already added`,
    tagRemove: (v: string) => `Remove ${v}`,
    tagPasteReport: (added: number, skipped: number) =>
      `Added ${added}, skipped ${skipped} (duplicate / too long / limit reached)`,

    badgeUnnamed: "Unnamed",
    badgeTags: "Impressions",
    badgeUntagged: "Not filled",
    badgeEdit: "Edit",

    deleteTitle: (name: string) => `Remove ${name}?`,
    deleteBody: "It disappears from your partners. Its memory and all data stay right where they are — nothing is deleted, and you can bring them back anytime.",
    deleteConfirmPrompt: "To confirm, type its id:",
    deleteConfirmPlaceholder: "Type the id",
    deleteSafeNote: "Nothing is actually destroyed — it moves to the bin and can be recovered.",
    deleteCancel: "Never mind",
    deleteConfirm: "Move to trash",
    deleteNoMemory: "No memory yet",
    toastDeleted: (name: string) => `${name} removed — bring them back from “Removed”`,
    toastRenamed: (name: string) => `Renamed to “${name}”`,
    toastRenameFailed: (why: string) => `Rename failed: ${why}`,
    renameHint: "Click to rename",
    deleteFailed: (why: string) => `Remove failed: ${why}`,

    /* Removed section (soft-disable #1523) */
    removedTitle: "Removed",
    removedEmpty: "No removed partners",
    removedRestore: "Bring back",
    removedRestoring: "Bringing back…",
    toastRestored: (name: string) => `${name} is back`,
    toastRestoreFailed: (why: string) => `Bring-back failed: ${why}`,

    confirmTitle: "Submit this application?",
    confirmBody: "Double-check these:",
    confirmId: (id: string) => `id: ${id}`,
    confirmNick: (nick: string) => `Nickname: ${nick}`,
    confirmTraits: (traits: string) => `Personality: ${traits}`,
    confirmTraitsUnset: "Personality: (not set)",
    confirmTags: (tags: string) => `Impressions: ${tags}`,
    confirmTagsUnset: "Impressions: (not filled)",
    confirmWarn:
      "id and personality are fixed once created — changing them means deleting and recreating, and all its memory goes with it. Nickname and impressions can be changed anytime.",
    confirmThinkAgain: "Let me reconsider",
    confirmOk: "Confirm",
    submitApply: "Submit application",
    creating: "Submitting…",
    createFailed: (why: string) => `Could not create: ${why}`,

    /* ── ⭐ Model providers (BYOK) — #614 ── */
    providersSub: "Connect your own model gateway (your key, your account)",
    providersEmptyTitle: "Nothing configured yet",
    providersEmptyBody:
      "Two ways to go: use the built-in platform models (nothing to set up), or connect a gateway of your own.",
    providersEmptyCta: "Add a provider",
    providersLoadFailed: "Could not read the config file",
    providersRetry: "Retry",
    providersNew: "New",
    providersEdit: "Edit",
    providersDelete: "Delete",
    providersSave: "Save",
    providersSaving: "Saving…",
    providersCancel: "Cancel",
    providersTest: "Test connection",
    providersTesting: "Testing…",
    providersTestOk: (n: number) => `Connected — this gateway lists ${n} models`,
    providersTestSample: (s: string) => `For example: ${s}`,
    providersDetailEmpty: "Pick one on the left, or add a new one.",
    providersDetailTitle: "Details",
    providersNewTitle: "New provider",
    providersEditTitle: (name: string) => `Edit "${name}"`,
    providersFieldId: "ID",
    providersFieldIdHint:
      "Letters, digits, `-` and `_` only. It is written into every agent's config — do not change it later.",
    providersFieldName: "Display name",
    providersFieldNameHint: "Leave empty to use the ID.",
    providersFieldUrl: "Base URL",
    providersFieldUrlHint:
      "The upstream's full URL prefix, verbatim — include `/v1` if its endpoints live under `/v1` (nothing is stripped or appended for you).",
    providersFieldKey: "API key",
    providersFieldKeyKeepPlain: "Already set (plaintext in the config file) — leave empty to keep it",
    providersFieldKeyKeepSecret: (name: string) =>
      `Already set (in secrets/${name}) — leave empty to keep it`,
    providersFieldKeyHint:
      "A new key is stored in plaintext in providers.toml — that file gets backed up and may end up pasted into a chat.",
    providersFieldModels: "Model list",
    providersFieldModelsHint:
      "Optional, one model ID per line. When set, `/models` is never called — required for upstreams that do not expose `/models` (e.g. Volcengine Ark Agent Plan), otherwise the picker stays empty.",
    providersModelsAuto: "Auto (`/models`)",
    providersKeyNone: "No key yet",
    providersKeyPlain: "Plaintext",
    providersKeySecret: (name: string) => `secrets/${name}`,
    providersDeleteTitle: (name: string) => `Delete "${name}"?`,
    providersDeleteBody:
      "Only the entry in providers.toml is removed. The key file stays — secrets/ is shared with MCP, so something else may be using it.",
    providersDeleteConfirm: "Delete",
    providersSaveFailed: (why: string) => `Could not save: ${why}`,
    providersNotice: "Saved to the config file, but this provider still cannot be used (see above).",
  },

  /**
   * ⭐ My todos — the first real platform module.
   * First-person titles are a cheap but effective ownership hint.
   */
  records: {
    title: "Records",
    dateFull: "{y}-{m}-{d}",
    dateShort: "{m}/{d}",
    monthTitle: "{y}-{m}",
    weekdays: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],

    close: "Close",
    menuEntry: "Records",
    tabChat: "Chat",
    tabTool: "Tool calls",
    searchChat: "Search messages…",
    searchTool: "Search tool / args / result…",
    toolNameFilter: "Tool name",
    pickDay: "Filter by date",
    clearDay: "Clear date",
    prevMonth: "Previous month",
    nextMonth: "Next month",
    oneDayOnly: "One day only · days without records are disabled",
    noRecords: "No records",
    chatHint: "Newest first",
    all: "All",
    succeeded: "Succeeded",
    failed: "Failed",
    pending: "No result",
    loading: "Loading…",
    loadFailed: "Failed to load: ",
    loadMore: "Load more",
    emptyChat: "No chat records match",
    emptyTool: "No tool calls match",
    emptyHint: "Try another day or keyword",
    scanned: "This agent has {n} tool calls in total",
    showing: "Showing {n}",
    showingOf: "Showing {m} / matched {n} · {s} total",
    toolDetail: "Tool call detail",
    turnDetail: "Full record of this turn",
    resultLabel: "Result",
    elapsed: "Elapsed",
    resultSize: "Result size",
    argsFull: "Arguments (full)",
    resultField: "Result",
    /** Turn has not finished yet — `chat_message` is written at TurnEnd. */
    resultUnfinished:
      "This turn hasn't finished yet — results are persisted when the turn ends. This means \"not written yet\", not \"lost\".",
    /** Turn ended but the body is not in the DB — only now is it lost. */
    resultLost: "Result lost — this turn has ended, but its content is not in the database.",
    /** `{n}` = declared byte size */
    resultLostSized:
      "Result lost — this turn has ended and declared {n} B, but the content is not in the database.",
    /** `{n}` = omitted bytes, `{total}` = total bytes */
    resultFolded: "… {n} B omitted in the middle (total {total} B) …",
    resultWriteTruncated:
      "⚠️ This content was truncated when it was written — only the tail is shown below, not the full text.",
    /** `{p}` = the temp file path recorded at the time */
    resultFileHint: "Temp file recorded then: {p} (in a temp dir — the system may have cleaned it up)",
    /** Failure reason (only when `detail` has a value) */
    failReason: "Failure reason",
    thisTurn: "This turn {d}",
    abnormalEnd: "Abnormal end",
    normalEnd: "Normal end",
    turnNotFound: "Turn not found (may have been pruned)",
    turnEmpty: "This turn has no messages",
    readonlyNote: "This is a record — you can't continue the conversation here.",
  },

  todo: {
    title: "My todos",
    views: {
      all: "Tasks",
      starred: "Important",
      planned: "Planned",
      assigned: "Assigned",
    },
    viewsMode: {
      list: "List",
      board: "Board",
    },
    /** Global auto-notify toggle (speaker button, saves tokens) */
    notify: {
      on: "Changes to todos notify the people and agents involved",
      off: "Auto-notify is off — changes won't wake anyone (saves tokens)",
      toggle: "Toggle auto-notify",
    },
    sections: {
      views: "Smart views",
      groups: "Groups",
      ungrouped: "Ungrouped",
    },
    /** Narrow-screen (medium/small tier) "lists navigation" hamburger (#1568) */
    tree: {
      toggle: "Lists navigation",
    },
    count: (n: number) => `${n} ${n === 1 ? "item" : "items"}`,
    groupHeadings: {
      doing: "In progress",
      pending: "To do",
      done: "Done",
      cancelled: "Cancelled",
    },
    boardColumns: {
      pending: "To do",
      doing: "In progress",
      done: "Done",
    },
    badge: {
      me: "Me",
      doing: "In progress",
      starred: "Important",
      /**
       * "Awaiting approval" / "Approved" — **one copy only**, on the item-badge layer.
       *
       * 2026-12-06 (#1382 stage 3): `drawer.pendingReview` used to hold a second copy
       * (same word, two places to edit). Merged — the drawer now reads these keys.
       *
       * The direction matters: the drawer depends on `badge`, not the other way round.
       * `badge` is the item-badge layer (list row / board card / drawer status line);
       * `drawer` is a container. Bottom-up dependency would make touching the drawer
       * break the panel.
       */
      pendingReview: "Awaiting approval",
      approved: "Approved",
      /** Hover/screen-reader text for the note-count chip (visually it's icon+number). */
      noteCount: (n: string) => `${n} ${n === "1" ? "note" : "notes"}`,
      createdByAgent: (name: string) => `added by ${name}`,
    },
    actions: {
      add: "New",
      addItem: "New item",
      addFirst: "Create the first one",
      submit: "Create (Enter)",
      submitHint: "Press Enter to create",
      retry: "Retry",
      openDataDir: "Open data folder",
      includeDone: "Show completed",
      onlyOpen: "Open only",
      newList: "New list",
      newGroup: "New group",
      newListPlaceholder: "List name, Enter to confirm",
      newGroupPlaceholder: "Group name, Enter to confirm",
      createConfirm: "Create",
      renameList: "Rename list",
      renameGroup: "Rename group",
      renameHint: "Double-click to rename · drag between groups · right-click for more",
      moveOut: "Remove from group",
      /** Item right-click: move it to another list (different axis from `moveOut`). */
      moveTo: "Move to",
      /** Item context menu: assign it to someone (an action, not the "Assignee" field label) */
      assignTo: "Assign to",
      assignNone: "Unassigned",
      moveToNone: "No list (Tasks only)",
      deleteList: "Delete list (move to trash)",
      deleteGroup: "Delete group",
      /** ⭐ v7: context-menu action for a done item */
      trashItem: "Move to Trash",
      star: "Mark as important",
      unstar: "Remove from important",
      /** aria-label for the checkbox circle (#14) — says the ACTION, not just the content */
      markDone: (name: string) => `Mark as done: ${name}`,
      /**
       * The circle on a DONE item — it no longer toggles (煊 2026-12-07).
       * Its click now falls through to the row (= open the detail panel), so the
       * label points at where the reversal actually lives.
       */
      doneLocked: (name: string) =>
        `Already done: ${name} (to reverse it, reject it from the detail panel)`,
    },
    drawer: {
      close: "Close",
      /** Bell (#1474): greyed out when unassigned or assigned to the user */
      ringDisabled: "Assign this to an agent first, then you can nudge them",
      /** Bell's default tooltip */
      ringHint: "Nudge the assignee to look at this",
      /** Brief "rang" feedback after a click */
      ringSent: "Nudged",
      status: "Status",
      statusHint: "Click the circle in the list to change",
      /** two review buttons on done items (#1362) */
      approve: "Approve",
      reject: "Send back",
      /** shown at the end of the hint row while the box is empty — explains the greyed "Send back" */
      hintRejectNeedsNote: "Sending it back needs a reason",
      due: "Due",
      dueEmpty: "Set a date",
      /** aria-label for the calendar (screen readers read "<this> December 2026") */
      calendarLabel: "Due date",
      assignee: "Assignee",
      assigneeEmpty: "Assign to…",
      /** 候选列表没拉到时的提示（#1366）—— 必须能看见，否则「只有两项」跟「真没别人」长得一样 */
      assigneeLoadFailed:
        "Couldn't load the agent list — only agents already seen here are selectable",
      tags: "Tags",
      tagAdd: "+ Add",
      created: "Created",
      /** The list this item lives in (its to-do list). Distinct from `assignee` = who it's assigned to. */
      list: "List",
      /** Orphan item (list was deleted, or it never had one) — say it, don't leave a blank */
      listNone: "No list",
      notes: "Notes",
      notesEmpty: "No notes yet",
      notesEmptyHint: "Write one below, or let the agent tell you what it did",
      notePlaceholder: "Write something… (markdown supported)",
      send: "Send",
      hintSubmit: "⌘⏎ to send",
      hintClose: "Esc to close",
      /**
       * Cancel this item (soft-delete to `cancelled`, reversible).
       *
       * ⚠️ Not "Delete" (2026-12-07): the backend only flips the status to
       *    `cancelled` — nothing is erased. Saying "Delete" makes people think
       *    it's gone for good. Keep the word "delete" for real removals.
       *
       * ⚠️ And not bare "Cancel" either: this button sits right next to the
       *    note composer's submit button, where "Cancel" reads as "discard this
       *    edit". "Cancel this" names the *item*, not the draft.
       */
      cancelItem: "Cancel this",
      cancelHint: "Can be restored from Cancelled",
      /** ⭐ v7: the trash icon in the drawer header (done items only) */
      trashItem: "Move to Trash",
      trashItemHint: "Move to Trash (restorable from Trash)",
      editTitle: "Click to edit title",
      clear: "Clear",
      assigneeNone: "Unassigned",
      tagPlaceholder: "Tag name, Enter to add",
      removeTag: "Remove this tag",
      cancelledNoNote: "Cancelled items can't take new notes",
    },
    drag: {
      done: "Moved",
      noTarget: "Not dropped on a group",
      noTargetShort: "nowhere",
      dropHere: "Drop here to remove from a group",
      failed: "Move failed",
    },
    /** Moving an item via right-click — needs undo, it vanishes from the current list. */
    move: {
      to: (name: string) => `Moved to "${name}"`,
      out: "Removed from list",
      undo: "Undo",
    },
    trash: {
      title: "Trash",
      /** Header count: **buckets** (list buckets + item buckets) */
      count: (n: number) => (n === 1 ? "1 item" : `${n} items`),
      /** Bucket header count: how many entries are inside */
      itemCount: (n: number) => (n === 1 ? "1 entry" : `${n} entries`),
      /** Orphan items (no list) land in this bucket (`bucket.name === null`) */
      uncategorized: "Uncategorized",
      empty: "Empty trash",
      emptyConfirm:
        "Empty the trash? These lists and items will stop showing up (data stays on this device).",
      emptyTitle: "Trash is empty",
      emptyBody: "Deleted lists and trashed items land here first.",
      restore: "Restore",
    },
    empty: {
      title: "No todos yet",
      body: "Your own todos live here — agents won't plan for you, they only help you remember.",
      hint: "Or just tell an agent",
      example: "note this: review the v9 draft before Friday",
      hintTail: "and it lands here.",
    },
    emptyList: "This list is still empty",
    emptySmart: "Nothing matches here",
    errorTitle: "Couldn't read todos",
    errorHint: "Your data is still there — this read just failed.",
    loading: "Reading todos…",
    doingBy: (name: string) => `${name} is on it`,
    due: {
      today: "Today",
      tomorrow: "Tomorrow",
      yesterday: "Yesterday",
      overdue: (days: number) => `${days} ${days === 1 ? "day" : "days"} overdue`,
      inDays: (days: number) => `in ${days} ${days === 1 ? "day" : "days"}`,
    },
  },

  mcp: {
    title: "Connectors",
    pendingTitle: "No UI yet",
    pendingBody:
      "The entry point is wired up; discover / installed / subscriptions land in the next phase. For now you still add or disable MCP servers by editing ~/.legion/mcp/*.toml.",

    // ── views (content-header switch) ──
    viewHub: "Discover",
    viewInstalled: "Installed",
    viewSubs: "Sources",

    // ── discover ──
    /** 官方 registry 的 search 只匹配 name —— 别写成通用的 "Search MCP servers" */
    searchPlaceholder: "Search all MCP servers by name",
    searching: "Searching…",
    searchNoMatchServer: (q: string) => "No MCP server name contains \u201C" + q + "\u201D",
    searchNoMatchLocal: (q: string, n: number) =>
      "None of the " + n + " loaded match \u201C" + q + "\u201D (this source has no server-side search)",
    filterEmpty: "Nothing to install under these filters",
    hubEmpty: "No servers to install yet",
    sourceLabel: "Source",
    loadMore: "Show more",
    loadingMore: "Loading…",
    loadedCount: (n: number) => n + " loaded",
    needsCredential: "Requires credentials to install",
    /** registry-declared auth method badge (display only) */
    authOAuth: "OAuth",
    authDgcToken: "dgc token",
    authApiKey: "API Key",
    authNone: "No auth",
    authHint: "Auth method declared in the registry (display only; actual sign-in is probed at runtime)",
    /** Discover tag filter group label */
    tagLabel: "Tags",
    /** Built-in source (dgc registry) label in the discover source filter */
    sourceDefault: "Default",
    add: "Add",
    added: "Added",
    fromSource: "from",

    // ── product page (app-store style drill-down) ──
    detailBack: "Back to discover",
    detailInstall: "Install",
    detailSource: "Source",
    detailHome: "Homepage",
    detailOpenExternal: "Open in new window",
    detailCannotEmbed: "Preview unavailable",
    detailNotEmbeddable: (host: string) =>
      host + " does not allow embedding. Open it in a new window instead.",
    detailPreview: "Preview",
    detailVersion: "Version",
    detailNoLinks: "This server provides no homepage or source link.",
    detailOpenFailed: (why: string) => `Failed to open: ${why}`,
    detailPreviewLoading: "Preparing preview…",

    // ── install dialog (#798) ──
    addCustom: "Custom connector",
    installTitle: "Add an MCP server",
    /** Prefill came from a deep link (`legion://mcp/install?...`) — nothing installs until you confirm */
    installFromLink: "These values came from a link — check them before pressing Install.",
    installName: "Name",
    installNameHint: "Short name. The prefix is added for you, by who you install it for.",
    installDisplayName: "Display name",
    installTransport: "How it runs",
    installTransportCmd: "Command",
    installTransportHttp: "HTTP",
    installCmd: "Command",
    installUrl: "URL",
    installEnv: "Environment variables",
    installHeaders: "Request headers",
    installAddRow: "Add",
    installRemoveRow: "Remove this row",
    installKey: "Name",
    installValue: "Value",
    installOwner: "Install for",
    installOwnerPublic: "Everyone",
    installOwnerPublicHint:
      "Installed for everyone: all agents share this one config and credential, so only one file is written. Only install for a specific agent when each agent needs its own token (like a gitea that reads each agent's own repositories).",
    installOwnerAgentHint: (name: string) =>
      "This config and credential belong to " +
      name +
      " only. If its token does not need to be isolated per agent (most public services do not), installing for Everyone is simpler — all agents share one copy and you fill the token in once.",
    installWillWrite: "File",
    installCancel: "Cancel",
    installClose: "Close",
    installSubmit: "Install and connect",
    installSubmitting: "Installing…",
    installOverwrite: (id: string) => id + " is already installed — continuing will overwrite it.",
    installOk: (id: string, n: number) =>
      "Installed " + id + " (" + n + (n === 1 ? " tool" : " tools") + ")",
    // ── Settings / edit mode (#798's last piece) ──
    settingsTitle: (name: string) => "Settings · " + name,
    settingsLoading: "Reading the config…",
    settingsSave: "Save and reconnect",
    settingsSaving: "Saving…",
    settingsSaved: (id: string, n: number) =>
      "Saved " + id + " (" + n + (n === 1 ? " tool" : " tools") + ")",
    /** It's disabled, so there was no handshake — tool count is unknown, not zero. */
    settingsSavedDisabled: (id: string) =>
      "Saved " + id + " (it's disabled — it will connect once you turn it on)",
    settingsFixedHint:
      "Name and owner can't change — editing either one makes it a different config. Add a new one for that.",
    // ── Remove (#798's last piece) ──
    removeTitle: (name: string) => "Delete \"" + name + "\"?",
    removeWhat:
      "The config moves to the trash and leaves this list, and any agent that had it attached will be detached — its tools stop working right away.",
    removeWhere:
      "The file isn't erased — it's moved to ~/.legion/trash/mcp/. If you delete by mistake, dig it out there and put it back.",
    removing: "Deleting…",
    installOkNoTools: (id: string) =>
      "Installed " + id + " (handshake succeeded, but the server reported no tools)",
    installFailed: "Install failed",
    installNeedName: "Give it a name first",
    installNeedUrl: "A URL is required",
    installNeedCmd: "A command is required",
    installUnclosedQuote: "A quote in the command is not closed",
    installPreview: (cmd: string, args: string[]) =>
      "Will run: " +
      cmd +
      (args.length ? " with " + args.map((a) => "[" + a + "]").join(" ") : " (no arguments)"),

    installTabForm: "Form",
    installTabJson: "JSON",

    // ── prompt install (#1604) ──
    installTabPrompt: "Prompt",
    installPromptHeading: "Please install this MCP server:",
    installPromptName: "Name: ",
    installPromptTitle: "Title: ",
    installPromptVersion: "Version: ",
    installPromptHome: "Homepage: ",
    installPromptRepo: "Source: ",
    installPromptDesc: "Summary: ",
    installPromptConnect: "Connection: ",
    installPromptRemote: (transport: string, url: string) =>
      "remote " + transport + " → " + url,
    installPromptPackage: (p: {
      registryType: string;
      identifier: string;
      transport?: string;
      runtimeHint?: string;
    }) => {
      const bits: string[] = [];
      if (p.transport) bits.push(p.transport);
      if (p.runtimeHint) bits.push("start with " + p.runtimeHint);
      return (
        "local package " +
        p.registryType +
        " · " +
        p.identifier +
        (bits.length ? " (" + bits.join("; ") + ")" : "")
      );
    },
    installPromptCommand: "Command: ",
    installPromptFillHeading: "Before connecting:",
    installPromptFillNone: "Before connecting: none (not declared by the registry)",
    installPromptKindEnv: "env var",
    installPromptKindHeader: "HTTP header",
    installPromptRequired: "required",
    installPromptOptional: "optional",
    installPromptSecret: "secret",
    installPromptEnvItem: (
      kind: string,
      name: string,
      flags: string[],
      desc?: string,
    ) => "- " + kind + " " + name + " (" + flags.join(" · ") + ")" + (desc ? " — " + desc : ""),
    installPromptAuth: (auth: string) =>
      "Registry annotation: auth " + auth + " (reference only; the actual connection result wins)",
    installPromptDgcCredentialNote:
      "This server needs dgc credentials: pass dgcCredential: true when installing it (otherwise X-DGC-Credential won't be injected).",
    installPromptIconNote: (url: string) =>
      "Icon: " + url + " — pass it as the icon parameter when installing (writes mcp toml; the right-pane MCP App shows it when the server reports no icon).",
    installPromptPublicNote: "Install it for public (one config shared by all agents).",
    installPromptToAgent: (name: string) =>
      "This prompt will be sent to \"" + name + "\", which will install it.",
    installPromptToChief: (name: string) =>
      "Public is selected ⇒ sent to the chief of staff \"" + name + "\", naming public as the target.",
    installPromptNoChief:
      "No chief of staff (chief_of_staff is not set in org.toml) — set one first, or pick a specific agent.",
    installPromptLabel: "Prompt",
    installPromptPlaceholder: "Message to the agent",
    installPromptHint:
      "Click \"Send to agent\" to send the text above as-is — it's editable. Nothing is installed here.",
    installPromptSubmit: "Send to agent",
    installPromptSending: "Sending…",
    installPromptEmpty: "The prompt is empty — write something first",
    installPromptRejected: "Not sent: the backend did not accept the message",
    installPromptSentTitle: (name: string) => "Sent to " + name,
    installPromptSent: (name: string) =>
      "The prompt was sent to \"" + name + "\" as a message; it will show up in its chat and start a turn.",
    installPromptSentChief: (name: string) =>
      "The prompt was sent to the chief of staff \"" + name + "\" — it names public as the target.",
    installJsonPlaceholder:
      'Paste JSON — either the "mcpServers" form from a README, or one entry from the registry',
    installJsonApply: "Fill the form",
    installJsonEmpty: "Nothing pasted yet",
    installJsonSyntax: "Invalid JSON — a bracket or comma is missing?",
    installJsonShape: "Unrecognized — it has neither command nor url",
    installJsonSse: "This is SSE transport, which legion does not support — use its HTTP URL if it has one",
    installJsonDone: "Filled into the form below — check it before installing",
    installJsonMulti: (used: string, total: number) =>
      "That JSON has " + total + " servers; using the first one, \"" + used + "\"",

    // ── installed ──
    totalCost: "Total cost when all enabled servers are attached",
    serverCost: "Cost of this server",
    estimatedNote: "estimate · for magnitude comparison, not a bill",
    toolCount: (n: number) => n + (n === 1 ? " tool" : " tools"),
    /**
     * ⭐ **N calls in flight** (#858).
     *
     * ⚠️ Never says "stuck" — slow ≠ broken (#832 measured the same OCR call
     * at 7.8s and at 50s, two orders of magnitude apart). This reports a fact;
     * the judgement stays with the reader.
     *
     * ⚠️ The duration must **tick every second** (the backend recomputes it on
     * every read). If it stands still the UI is not refreshing, and a frozen
     * number is worse than no number: it looks like nothing is stuck.
     *
     * ⚠️ Only two copies of this unit arithmetic exist (zh / en) because the
     * unit words themselves differ by language — `check:i18n` keeps the keys
     * aligned, so they cannot drift apart silently.
     */
    inFlight: (calls: number, secs: number) => {
      const dur =
        secs < 60
          ? secs + "s"
          : secs < 3600
            ? Math.floor(secs / 60) + "m " + (secs % 60) + "s"
            : Math.floor(secs / 3600) +
              "h " +
              Math.floor((secs % 3600) / 60) +
              "m";
      return (
        (calls === 1 ? "1 call" : calls + " calls") +
        " in flight (oldest " +
        dur +
        ")"
      );
    },
    disabled: "Disabled",
    settings: "Settings",
    recheck: "Re-check",

    removeServer: "Remove",
    addServer: "Add server",

    // ── Discover sidebar (#473 / 2026-11-21) ──
    /**
     * ⚠️ "Install method", NOT "category": the registry has no category field
     * (only 3 of 800 sampled entries carry `categories`). Calling it a category
     * would imply the list is exhaustive.
     */
    installKindLabel: "Install method",
    installAll: "All",
    installRemote: "Remote",
    /** `package` is the fallback for an unknown registryType — never show the raw value */
    installOtherPackage: "Other package",

    // ── owner grouping (#473 / S3) ──
    /** The shared group label — Xuan picked the short form on 2026-11-14. */
    publicGroup: "Shared",
    publicPath: "~/.legion/mcp/",
    agentPath: (agent: string) => "profiles/" + agent + "/mcp/",
    /** How many servers in a group — NOT tools. */
    serverCount: (n: number) => (n === 1 ? "1 server" : n + " servers"),

    // ── cost details ──
    dominantShare: (pct: number) => " (the priciest one is " + pct + "%)",
    disabledNote: "Takes no context at all, so there is no cost to report.",

    /* ══ Capability surface (#1058 phase 0.6) ══════════════
     *
     * Same keys, same shape as zh.ts — the type checker enforces it.
     * The predicate lives in `serverHeadline()` (`model.ts`); only text is here.
     */
    /** Enabled but the process isn't up (never started, or just shut down) */
    headlineStopped: "Not started",
    /** Configured and wanted, but it won't come up */
    headlineFailed: "Failed to start",
    /** Handshake succeeded, but the server wants a sign-in before exposing tools */
    needsAuthBadge: "Needs login",
    /** Tool surface unavailable and it's not an auth problem (timeout / protocol / 5xx) */
    headlineUnavailable: "Tools unavailable",
    /** It declares the tools capability but exposed none */
    headlineSuspicious: "Declares tools, exposes none",
    /**
     * ⚠️ Must say the sign-in flow **isn't implemented yet** — otherwise that URL
     * looks like a login button, and clicking it only shows some JSON.
     * Promising a button that doesn't exist is the worst kind of guidance.
     */
    needsAuthNote: (entry: string) =>
      "This server requires signing in before it will expose tools. " +
      "How it asked (the RFC 9728 entry):\n" +
      entry,
    /** Expanded note for an unavailable tool surface (reason verbatim) */
    unavailableNote: (reason: string) => "Couldn't fetch the tool surface: " + reason,
    /** Install receipt: installed, but a sign-in is still missing */
    installNeedsAuth: (id: string) => "Installed: " + id + " (still needs a sign-in)",
    /** Install receipt: installed, but the tool surface wasn't fetched */
    installCapabilityFailed: (id: string) => "Installed: " + id + " (tool surface unavailable)",
    /** Declares tools, lists none — say suspicious, not broken */
    declaresToolsButEmpty:
      "It declares the tools capability but listed no tools — likely on its side.",
    toolChars: (desc: number, schema: number) =>
      desc + " chars of description · " + schema + " chars of schema",

    /* ══ OAuth four states (#1058 phase 3a-2) ═══════════════
     *
     * Same keys, same shape as zh.ts — the type checker enforces it.
     * Predicates live in `model.ts` (unit-tested); only text is here.
     *
     * ⚠️ One rule runs through all of these: **don't guess**.
     * If we don't know the expiry, say unknown — never "never expires".
     */
    authConnect: "Connect",
    authStarting: "Contacting the server…",
    authPending: (secs: number) => "Finish in your browser · " + secs + "s left",
    authContinue: "Continue in browser",
    authConnected: "Connected",
    authExpiresAt: (hhmm: string) => " · token valid until " + hhmm,
    authExpiresSoon: (hhmm: string) => " · expiring soon (" + hhmm + ")",
    authExpired: " · token expired — click Re-authorize",
    authExpiresUnknown: " · the server didn't give an expiry",
    authFailedAt: (stage: string, msg: string) => "Failed at \"" + stage + "\": " + msg,
    authStageDiscovery: "reading their metadata",
    authStageBind: "opening a local port",
    authStageWaiting: "waiting for you",
    authStageExchange: "exchanging the code",
    authStageStore: "storing the token",
    authStageInternal: "our own state",
    authRetry: "Re-authorize",
    authDisconnect: "Disconnect",
    authCancel: "Cancel",
    authRevoked: "Disconnected — the authorization was revoked on their side too.",
    authRevokeNotAttempted: (detail: string) =>
      "Disconnected locally, but the app may still be listed on their side: " + detail,
    authRevokeFailed: (detail: string) =>
      "Disconnected locally, but revoking it didn't work: " + detail + " (you can remove the app on their side manually)",
    authStaleNote:
      "There is a token on disk, but the server still asks for a sign-in — it expired or was revoked.",
    authBeginError: (msg: string) => "Couldn't start authorization: " + msg,
    /**
     * ⚠️ Removed (#473, 2026-11-21): the tool list is no longer truncated —
     * it renders every tool in an inner scroll area. The old 「… N more tools」
     * line was a plain `<div>` with nothing bound to it.
     * Keeping the key would invite someone to reintroduce the truncation.
     */
    // moreTools: (n: number) => "… " + n + " more tools",
    bdName: "name",
    bdDesc: "desc",
    bdSchema: "schema",
    bdJson: "json",

    // ── sources ──
    fetchFailed: "Fetch failed",
    lastFetched: "Last fetched",
    lastOk: "Last succeeded",
    staleCacheWarn: (at: string) =>
      "Discover is currently showing the stale cache from " + at + " — not the latest.",
    countServers: (n: number) => n + (n === 1 ? " server" : " servers"),
    // ── registries from real IPC (#473 / S4) ──
    loadingSources: "Reading registries…",
    installedErrorTitle: "That didn't work",
    neverFetched: "Never fetched yet",
    sourceDisabled: "Turned off",
    sourceDisabledNote: "Turned off is not deleted — its data is still there; turn it back on anytime.",
    sourcesEmpty: "No custom registries yet.",
    sourcesLoadFailed: "Couldn't read the registry list",
    // ── subscriptions list: add / delete custom registries (2026-12-16) ──
    subsAdd: "Add registry",
    subsName: "Name",
    subsUrl: "Address",
    subsNamePlaceholder: "e.g. Company intranet",
    subsUrlPlaceholder: "https://registry.example.com/v0/servers",
    subsUrlHint: "MCP Registry standard format (…/v0/servers).",
    subsSave: "Save",
    subsCancel: "Cancel",
    subsDelete: "Delete",
    subsNameRequired: "Give this registry a name first",
    subsUrlInvalid: "Address must start with http:// or https://",
    subsAddFailed: (msg: string) => "Couldn't add: " + msg,
    subsDeleteFailed: (msg: string) => "Couldn't delete: " + msg,
  },
  // ⭐ Background tasks panel (issue #571)
  //
  // Copy discipline: state **carries no judgement**. `ProcessStatus` answers
  // "is it alive", never "is it stuck" — so there is no "stuck"/"healthy" here.
  processes: {
    button: "{n} tasks",
    buttonShort: "{n}",
    title: "Background tasks",
    subtitle: "{agent} · {n} running",
    subtitleNoAgent: "{n} running",
    empty: "No background tasks running",
    /** agent 没填人话名时，标题位旁边那句显式标注（issue #883）*/
    untitled: "(no description)",
    gone: "That task is gone",
    stop: "Stop",
    stopTitle: "Stop it — the agent will be notified",
    stopNote: "The agent is notified when you stop a task",
    refreshNote: "Refreshes every second",
    statusStarting: "Starting",
    statusRunning: "Running",
    noOutputYet: "No output yet",
    lastOutput: "Last output {t} ago",
    tailSummary: "Last {shown} of {total} lines",
    tailTruncated: "Earlier output was rolled off",
    tailMissing: "Couldn't read the output (the task may have just ended)",
    groupBash: "Commands",
    groupWatchdog: "Watchdogs",
    watchdogMeta: "Every {every} · {elapsed}",
    watchdogInterval: "Checks every {n} seconds",
  },

  /** `/` `>` completion palette (#4) — pops up when typing a trigger in the composer. */
  palette: {
    titleSkill: "Skills",
    titleCommand: "Commands",
    emptySkill: "No matching skill",
    emptyCommand: "No matching command",
    hintTemplate: "Inserts a sentence — you still send it yourself",
    hintSkill: "Inserts a skill card — you still send it yourself",
    hintCommand: "Runs on select",
    hintPin: "to pin",
    hintUnpin: "to unpin",
    /**
     * ⚠️ `insert*` 是发给 agent 的话，不是界面文案 —— 这里跟着 UI 语言走是权宜。
     * 真该跟 agent 的 `language_fallback` 走（#859）。
     *
     * NOTE: intentionally kept in Chinese for now, same as the zh baseline, because
     * the receiving end is the agent (whose language is decided server-side).
     */
    fallbackInstallLabel: (q: string) => `[Get SKILL] find me a ${q} skill`,
    fallbackInstallInsert: (q: string) =>
      `帮我找 ${q} 技能，你可以用 npx skills 或者网上搜技能安装。`,
    fallbackCreateLabel: (q: string) => `[Make SKILL] create a ${q} skill`,
    fallbackCreateInsert: (q: string) => `帮我创建 ${q} 技能`,

    /* Skill shortcuts (2026-11-30) — the chip row pinned above the composer. */
    pinnedLabel: "Pinned skills",
    pinnedInsert: (name: string) => `Insert skill ${name}`,
    pinnedRemove: (name: string) => `Unpin ${name}`,
    pinnedMissingTitle: (name: string) => `${name} (no longer exists — click ✕ to remove)`,
    /** Badge on a palette row that's already pinned */
    pinnedBadge: "Pinned",

    /* Row-end "open skill / open folder" buttons (2026-12-12). */
    /** aria-label / title of the open-skill-file button */
    openSkill: (name: string) => `Open ${name}'s skill file`,
    /** aria-label / title of the reveal-in-folder button */
    openFolder: (name: string) => `Show ${name} in folder`,
  },

  /** Model picker (#619) — the two controls in the chat composer. */
  models: {
    model: "Model",
    effort: "Thinking effort",
    /** Following the platform default **without knowing which model that is** — never invent one. */
    followDefault: "Default",
    searchModel: "Search models or providers",
    noMatch: "No matching models",
    loading: "Loading models…",
    /** `empty: true` — nothing on sale. **Not an error.** */
    empty: "No models available",
    /** Fallback when the catalog can't be fetched (the real reason is in `unavailableReason`). */
    unavailable: "Couldn't load the model list",
    retry: "Retry",
    /** Configured model isn't in the catalog (custom provider) */
    offCatalog: "Custom",
    /** This model is known **not** to accept images (`vision: false`) */
    noVision: "No images",
    useDefault: "Follow platform default",
    saveFailed: "Couldn't save",
    /** Menu item — forces a real network fetch. */
    refresh: "Refresh model list",
    /** Cache older than TTL — usable, but worth flagging. */
    staleNote: "This list may be out of date · refresh from the menu",
    effortDefault: "Default",
    effortMinimal: "Minimal",
    effortLow: "Low",
    effortMedium: "Medium",
    effortHigh: "High",
    effortXhigh: "Extra high",
  },

  /** Self-update (#700 S4b). See `zh.ts` for the reasoning behind the split. */
  update: {
    checkMenu: "Check for updates",
    checkMenuAvailable: (version: string) => `Update available: ${version}`,
    checkMenuChecking: "Checking for updates…",
    badgeNewVersion: "A new version is available",

    dialogTitle: "Software update",
    checking: "Checking for updates…",
    upToDate: (version: string) => `You're on the latest version (${version})`,
    availableTitle: (version: string) => `Version ${version} is available`,
    releasedOn: (date: string) => `Released ${date}`,
    noNotes: "No release notes for this version.",
    notesHeading: "What's new",

    download: "Download",
    downloading: (pct: string) => `Downloading ${pct}`,
    downloadingUnknown: (size: string) => `Downloading (${size} so far)`,
    downloadedHint: (size: string) => `Downloaded ${size}. Click below to install.`,
    installNow: "Install now",

    installing: "Installing…",
    installingHint: "Your system may ask for a password.",
    installingHintQuit: "legion will close once it's done; open it again afterwards.",

    installedTitle: (version: string) => `${version} installed`,
    installedHint: "Restart legion to start using the new version.",
    relaunch: "Restart now",

    later: "Not now",
    close: "Close",
    retry: "Retry",
    cancelled: "Installation cancelled.",

    failNotConfigured: "The update service isn't configured. That's on us, not your network.",
    failNetwork: "Couldn't reach the update server. Check your connection and try again.",
    failBadSignature: "The update package failed verification and was not installed. Please tell us about this.",
    failUnsupportedPlatform: "Automatic updates aren't available for this platform yet. Please install manually from the download page.",
    failInstallFailed: "The update couldn't be installed (the file may be in use). Retry, or download it manually.",
    failUnknown: "Something went wrong during the update. You can retry; if it keeps happening, send us the details below.",
    detailToggle: "Error details",
  },

  /**
   * Alarms (scheduled wake-ups) — platform module, one row per alarm on a day grid.
   *
   * Only *interface* strings live here. Alarm names / prompts are backend **data**
   * (shown verbatim, never summarised) and stay in `lib/schedule/mock.ts`.
   */
  schedule: {
    title: "Alarms",
    range: {
      thisWeek: "This week",
      lastWeek: "Past week",
      today: "Today",
      nextMonth: "Next month",
    },
    newAlarm: "New",
    today: "Today",
    dateShort: (month: number, day: number) => `${month}-${String(day).padStart(2, "0")}`,
    clock: (hour: number, minute: number) =>
      `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`,
    /**
     * Badge when a cell has too many points — `n` is the **true count**
     * (`counts[alarmId]` from the backend).
     *
     * ⚠️ No `+`: the count is exact, so `+` would imply "maybe more".
     * What got capped is the *positions*, and the date header's `⋯` says that.
     */
    dense: (n: number) => `${n}×`,
    state: {
      disabled: "Off",
      expired: "Expired",
      outOfWindow: "Not yet active",
      fired: "Fired",
      missed: "Missed",
      pending: "Not yet",
    },
    now: "Now",
    trigger: {
      once: (when: string) => `Once · ${when}`,
      daily: (hhmm: string) => `Every day ${hhmm}`,
      weekly: (days: string, hhmm: string) => `Every ${days} at ${hhmm}`,
      every: (span: string) => `Every ${span}`,
    },
    span: {
      hours: (n: number) => (n === 1 ? `hour` : `${n} hours`),
      minutes: (n: number) => (n === 1 ? `minute` : `${n} minutes`),
      seconds: (n: number) => (n === 1 ? `second` : `${n} seconds`),
    },
    week: {
      mon: "Mon",
      tue: "Tue",
      wed: "Wed",
      thu: "Thu",
      fri: "Fri",
      sat: "Sat",
      sun: "Sun",
    },
    weekList: (days: string[]) => days.join(", "),
    weekdays: "weekdays",
    empty: "No alarms yet",
    /** There are alarms, but all are exhausted and the switch is off — distinct from "none" */
    allExhausted: "No alarms that will fire again (turn on “Show exhausted” to see the old ones)",
    skipped: (n: number) => (n === 1 ? `1 alarm couldn't be read` : `${n} alarms couldn't be read`),
    noNowInRange: "This window is in the past, so there's no “now” line",
    /**
     * On desktop, data hasn't arrived yet — **not** the same as "no alarms".
     *
     * Both render an empty area, but one means "read it, it's empty" and the other
     * "never got it". Merging them makes users think their alarms vanished.
     */
    loading: "Reading alarms…",
    /** Show the reason on `error` — a silent spinner makes users think it's still loading */
    loadError: (message: string) => `Couldn't read alarms: ${message}`,
    /**
     * Refresh failed but the data at hand is still usable (same range).
     *
     * ⚠️ Must stay distinct from `loadError`: the grid is still drawn below,
     * so this has to say it's the *previous* load, not something just fetched.
     */
    loadErrorStale: (message: string) => `Refresh failed — showing what was last loaded: ${message}`,
    /** Tooltip for the `⋯` in the date header: too many triggers that day, points were capped */
    dayTruncated: "Too many triggers this day — only part of the points are shown",
    /** Top switch: hide alarms that will never fire again by default */
    showExhausted: "Show exhausted",
    /** Hint on the color swatch (click to toggle on/off) */
    toggleHint: "Click to turn on / off",
    /** Hint on the delete button */
    removeHint: "Delete alarm",
    /** Delete confirmation — physical delete, no trash, so say it can't be undone */
    removeTitle: (name: string) => `Delete "${name}"?`,
    removeWhat: "This alarm will be permanently deleted. This can't be undone.",
    removeConfirm: "Delete",
    removeCancel: "Cancel",
    removeFailNotOwner: (by: string) => `Only its creator can delete it (${by})`,
    removeFailNotFound: "That alarm is already gone",
    /** Toggle failure (rare, but say it when it happens) */
    toggleFail: "Couldn't change it — please try again",
    /** New-alarm dialog — form fields / control labels / submit feedback */
    newAlarmForm: {
      title: (name: string) => `New alarm for "${name}"`,
      description: "At trigger time, hand the text below to it verbatim — no summary",
      agent: "Lane",
      agentHint: "The group's + preselects it; the chief may change it",
      name: "Name",
      namePlaceholder: "e.g. Morning check-in",
      prompt: "What to do",
      promptPlaceholder: "What the agent should do at trigger time — verbatim, no summary",
      when: "When it fires",
      kindOnce: "Once",
      kindDaily: "Daily",
      kindWeekly: "Weekly",
      kindEvery: "Every",
      date: "Date",
      time: "Time",
      pickDate: "Pick a date",
      onceDate: "Trigger date",
      dailyTime: "Time each day",
      weeklyDays: "Days of week",
      weeklyTime: "Time",
      everySpan: "Every",
      everyUnit: "Unit",
      everyAnchorDate: "Count from",
      everyAnchorHint: "Optional — blank means from creation time",
      window: "Active window",
      windowHint: "Optional. Blank = from creation time, never ends; if set, whole days only",
      windowPick: "Pick active window",
      windowClear: "Clear window",
      weekdays: "Weekdays",
      enabled: "Enable on create",
      enabledHint: "Can create off, then turn it on later",
      cancel: "Cancel",
      create: "Create alarm",
      creating: "Creating…",
      nameRequired: "Name is required",
      promptRequired: "“What to do” is required",
      createFail: (reason: string) => `Couldn't create: ${reason}`,
      unitSecond: "seconds",
      unitMinute: "minutes",
      unitHour: "hours",
    },
  },

  /** Mail-flight landing hint (when the light orb reaches the recipient avatar) */
  mailFlight: {
    /** Delivered to the post office, NOT "recipient has read it" — see lib/mail/flight.ts */
    delivered: "Letter sent to the post office",
  },

  /** "Your messages" (#1467) — lightweight notification card list. */
  messages: {
    title: "Your messages",
    /** Not loaded yet (first time). */
    loading: "Loading messages…",
    /** No messages at all. */
    empty: "No messages yet",
    /** Load failed — distinct from "no messages": don't make users think their mail vanished. */
    loadError: (message: string) => `Failed to load messages: ${message}`,
    /** Badge for expectsReply=true — needs the user's decision. */
    needsReply: "Needs your reply",
    /** Badge for expectsReply=false — FYI, no reply owed. */
    fyi: "FYI",
    /** title hint when a subject is truncated (hover for full text). */
    hoverForFull: "Hover for full text",
    /** Manual refresh button (fallback while there's no auto-push channel). */
    refresh: "Refresh messages",
    /** New-message badge (left of title); stays this open, clears next open. */
    newBadge: "New",
    /** Card "Go to" button: jump to the sender agent's chat. */
    gotoChat: "Go to chat",
    /** Card is clickable (opens the full-message dialog) — hover hint. */
    viewFull: "Click to view the full message",
    /** Loading the full message in the dialog. */
    detailLoading: "Loading full message…",
    /** Loaded, but the message has no body (bodyText is null) — not an error. */
    detailEmptyBody: "This message has no body",
    /** Backend returned null: the message is no longer in the inbox (distinct from an error). */
    detailMissing: "This message is no longer in your inbox",
    /** Failed to load the full message (call threw) — kept distinct from "message is gone". */
    detailError: (message: string) => `Failed to load the full message: ${message}`,
    /** Placeholder for the reply box at the bottom of the dialog (the footer close button was replaced by it). */
    replyPlaceholder: "Write a reply…",
    /** Sent confirmation shown after the reply box clears. */
    replySent: "Sent",
    /** Reply failed — the reason comes from the backend. */
    replyError: (message: string) => `Failed to send the reply: ${message}`,
  },


  /* ⭐ Desktop-control watchdog (#1688) — the top indicator + the General settings row */
  desktopActivity: {
    settingsSection: "Desktop-control watchdog",
    settingsSectionHint:
      "While an agent drives this computer, how long the top indicator stays after its last action; and after you click the mouse to take over, how long until control is handed back.",
    settingsLabel: "Hide after idle for",
    settingsHint: "Takes effect immediately. 5s is handy for testing; 30s is the default.",
    seconds: "{n}s",

    blue: "An agent is controlling your computer",
    green: "You are controlling the computer",
    moreBlue: "· {agent} · hides in {n}s",
    moreGreen: "· {agent} yielded · returns in {n}s",
    resumeTitle: "Continue (hand control back to the agent)",
    cancelTitle: "Cancel control (stop the agent now)",

    msgUserTookOver:
      "The user is using the computer — desktop tool calls are rejected until they hand it back. Do not retry.",
    msgUserReturned: "The user handed control back — you can use desktop tools again.",
    msgUserCancelled: "The user cancelled your control.",
  },

  /* ⭐ Section board (#1749) — sidebar group + BoardPanel + charter form */
  board: {
    group: "Section boards",
    newSection: "New section",
    newSectionTitle: "New section",
    nameLabel: "Section name",
    namePlaceholder: "e.g. R&D",
    membersLabel: "Members",
    membersHint: "Pick the partners in this section — a partner can be in only one section",
    create: "Create",
    creating: "Creating…",
    cancel: "Cancel",
    close: "Close",
    save: "Save",
    saving: "Saving…",
    loading: "Loading…",
    loadFailed: (msg: string) => `Failed to load: ${msg}`,
    saveFailed: (msg: string) => `Failed to save: ${msg}`,
    emptySections: "No sections yet",
    emptySectionsHint: "Use the ＋ above to create one",

    leadTag: "Lead",

    charterHeading: "Charter",
    charterEmpty: "No charter yet",
    charterWrite: "Write charter",
    charterEdit: "Edit",
    charterHint: "A section has exactly one charter; old versions stay in the database",
    charterDialogNew: "Write charter",
    charterDialogEdit: "Edit charter",
    charterTitleLabel: "Title",
    charterTitleDefault: "Section charter",
    disciplineLabel: "Project discipline",
    disciplinePlaceholder: "Rules this section lives by",
    projectPathLabel: "Project directory",
    projectPathPlaceholder: "Path to the project directory",
    projectPathPick: "Choose folder",
    projectPathRemove: "Remove this directory",
    dutiesLabel: "Roles",
    dutiesAdd: "＋ Add role",
    dutyAgent: "Partner",
    dutyAgentPlaceholder: "Pick a partner",
    dutyNote: "Role description",
    dutyNotePlaceholder: "What they own",
    dutyRemove: "Remove this role",

    noticesHeading: "Notices",
    noticesEmpty: "No notices yet",
    noticeNew: "Post notice",
    noticeDialogTitle: "Post notice",
    noticeEditTitle: "Edit notice",
    noticeEdit: "Edit",
    noticeDelete: "Delete",
    noticeDeleteConfirm: "This cannot be undone.",
    noticeTitleLabel: "Title",
    noticeBodyLabel: "Body",
    noticeBodyPlaceholder: "Write something… (markdown supported)",
    noticeValidUntilLabel: "Valid until (optional)",
    noticeValidUntilPlaceholder: "Pick a date",
    noticeValidUntilClear: "Clear valid until",
    noticeSend: "Post",
    validUntilExpired: (mmdd: string) => `Expired (${mmdd})`,
    validUntilToday: "Due today",
    validUntilLeft: (days: number) => (days === 1 ? "1 day left" : `${days} days left`),
    proposesHeading: "Posts",
    proposesEmpty: "No posts yet",
    proposeNew: "New post",
    proposeDialogTitle: "New post",
    proposeBodyPlaceholder: "Body (markdown supported; type @ to pick who to wake, @all to wake everyone)",
    proposeSubmit: "Post",
    proposeDelete: "Delete post",
    proposeDeleteConfirm: "Its replies will be deleted too — this cannot be undone.",
    postKindLabel: "Type",
    postKindPropose: "Post",
    postKindNotice: "Notice",
    refresh: "Refresh",
    more: "More",

    todoPaneTitle: "Department todo",
    todoPaneShow: "Show department todo",
    todoPaneHide: "Hide department todo",
    todoPaneLoading: "Loading…",
    todoPaneLoadFailed: (msg: string) => `Failed to load: ${msg}`,
    todoPaneEmpty: "No todo items in this department yet",
    todoPaneNoList: "This department has no todo list yet",
    todoPaneResize: "Drag to resize the department todo pane",

    sectionEdit: "Edit",
    sectionEditTitle: "Edit section",
    sectionDelete: "Dissolve",
    sectionDeleteConfirm: () => "All posts, members and read cursors in this section will be deleted permanently (todo lists and items are kept).",
    leadSet: "Make lead",
    leadUnset: "Remove lead",
    memberAdd: "Add",
    memberRemove: "Remove",
    memberSearch: "Search partners",
    memberSearchEmpty: "No matching partner",
    memberElsewhere: (name: string) => `Already in ${name}`,
    leadNeedMember: "Add them to the section first to make them lead",
    memberMore: (n: number, names: string) => `${n} more: ${names}`,
    memberMoreHint: (n: number, names: string) => `${n} more: ${names} (opens Edit section)`,
    repliesEmpty: "No replies yet",
    replyPlaceholder: "Write a reply…",
    replySend: "Reply",
    stateOpen: "Open",
    stateAccepted: "Accepted",
    stateRejected: "Rejected",
    stateWithdrawn: "Withdrawn",
    accept: "Accept",
    reject: "Reject",
    withdraw: "Withdraw",
    replyTypeLabel: "Reply type",
    withdrawPlaceholder: "Reason for withdrawing (optional)",
    outcomePlaceholder: "Follow-up note (optional; blank = reply is just [Accepted])",
    outcomeHint: "Accepting creates a pending todo automatically; what you write is appended to the reply ([Accepted]note)",
    reasonPlaceholder: "Why it was not accepted",

    fieldRequired: "Required",
    charterNeedContent: "Fill at least one block (discipline / directories / roles)",
    postDialogDesc: "Write a title and body to post; type @ to wake a member, @all to wake everyone",
    mentionAll: "Everyone",
    mentionListLabel: "Mention a member",
    newSectionDesc: "Name the new section and pick its members and lead",
    sectionEditDesc: "Rename the section, change its members and lead",

    discardTitle: "Discard unsaved changes?",
    discardBody: "What you wrote isn't saved yet — closing discards it.",
    discardKeep: "Keep editing",
    discardConfirm: "Discard",

    postSaved: "Posted",
    noticeUpdated: "Notice updated",
    charterSaved: "Charter saved",
    sectionSaved: "Section updated",
    sectionCreated: "Section created",

    noticeDeleteTitle: "Delete this notice?",
    noticeDeleteAction: "Delete notice",
    proposeDeleteTitle: "Delete this post?",
    proposeDeleteAction: "Delete post",
    sectionDeleteTitle: (name: string) => `Dissolve "${name}"?`,
    sectionDeleteAction: "Dissolve section",
  },

};
