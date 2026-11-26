/**
 * 工具结果**该怎么显示** —— 全部是纯函数（判据抠在这里，DOM 那层只负责画）。
 *
 * 判据来源：issue #387 的 A1–A7，逐条对应在下面。
 *
 * ## ⚠️ 这个文件存在的理由
 *
 * 界面上「结果」那一格里，`undefined` 有三种完全不同的含义：
 *
 * | 真相 | 该说的话 |
 * |---|---|
 * | 轮次还在跑，`chat_message` 还没写 | 「这一轮还没写完」——**不是**「没落库」 |
 * | 轮次收尾了，正文却不在 | 「结果丢了」——**这时候才该说丢** |
 * | 有正文，只是很大 | 给头 ± 尾，并说清掐掉了多少 |
 *
 * 把这三件事混成一句「内容没有落库」（旧文案）就是在撒谎 —— 而这句话
 * 会让人以为「做不到」，实际是「还没做 / 没做」。
 *
 * 实测（2026-11-24 真库，37104 条调用）：
 *
 * | | 条数 |
 * |---|---|
 * | 还没写（turn 行都不存在） | **232** |
 * | 真丢了（turn 在、正文不在） | **6** |
 * | 正常 | 36866 |
 *
 * ⇒ 旧文案描述的「几乎不存在的那件事」是少数，而它把 232 条常见情况说错了。
 */

/**
 * 超过多少字节就折叠成头 ± 尾。
 *
 * A1/A2 的依据（issue #387 §2.1 实测，4685 条结果）：
 *
 * | 大小 | 占比 |
 * |---|---|
 * | < 500 B | 36% |
 * | 500 B – 2 KB | 44% |
 * | 2 KB – 10 KB | 22% |
 * | 10 KB – 50 KB | 2% |
 *
 * ⇒ 80% 在 2 KB 以内。**为了 2% 给 98% 加交互是净损失**，所以默认全显示，
 * 阈值定在 4 KB（2%–22% 那个边界上，人排查看头（发生了什么）和尾（结论/报错），
 * 中间是数据）。
 */
export const RESULT_FOLD_THRESHOLD_BYTES = 4096;

/** 折叠时保留的头部字节 */
export const RESULT_HEAD_BYTES = 1024;

/** 折叠时保留的尾部字节 */
export const RESULT_TAIL_BYTES = 1024;

const ENC = new TextEncoder();

/**
 * UTF-8 字节数。
 *
 * ## ⚠️ 别用 `string.length`
 *
 * 那是 **UTF-16 code unit** 数：中文 1 个字符 = 1 个 length 但 **3 字节**，
 * emoji 1 个字符 = 2 个 length 但 4 字节。而 `result_size`、这个阈值的单位
 * 全是**字节**。拿 length 比字节 ⇒ 中文结果会被多算一倍以上才折叠，
 * 而英文/JSON 结果折叠得太早。
 */
export function utf8Bytes(s: string): number {
  return ENC.encode(s).length;
}

/**
 * 这份正文是不是**写入时就被截断**了。
 *
 * ## ⚠️ 这个前缀不在本仓
 *
 * 它是 `ides-core`（外部依赖）在工具结果落库前写的标记，形状：
 *
 * ```text
 * [tool output too large — 42.4 KiB, 1 lines; full content saved to file]
 * path: /var/folders/.../T/ides-tool-output-xxxx/out_call_00_yyyy.txt
 * Up to 40 lines from the start and up to 200 from the end are shown below. ...
 *
 * --- first 40 lines ---
 * <开头>
 * ... ... 中间省略 N 行 ... ...
 * --- last 200 lines ---
 * <尾巴>
 * ```
 *
 * ⇒ 本仓 grep 不到这个字符串（我找过了，0 命中）。**这条判据有寿命**：
 * `ides-core` 改文案它就失效，而且失效时不报错、只是不再提示。
 * 真失效时的表现是「明明只有尾巴，界面却当成全文」——所以下面
 * [`truncatedFilePath`] 那条 path 是第二道判据，两条一起看。
 *
 * ## 寿命已经免付一次（2026-11-26）
 *
 * `ides-core` #90（rev `d2cc445` → `7bee569`）把预览从「只取尾巴」改成
 * 「头 + 尾」，header 那句 `Only the last 200 lines are shown below.`
 * 换成了 `Up to 40 lines from the start and up to 200 from the end …`。
 *
 * ⇒ **前缀和 `path:` 行都没动 ⇒ 判据没失效，一行代码都不用改。**
 * 这不是运气：上面两条判据故意只挂在**两种形状共同的部分**上，
 * 而 header 那句一直在变（旧版本它本来就在编数字）。
 *
 * ⚠️ 但库里的**历史消息仍是旧文案**（升 rev 不会重写历史）
 * ⇒ 两种形状**同时存在**，判据不能只认新的。
 *
 * 实测（2026-11-24 真库）：105 条，全部是这个前缀。
 */
export function isWriteTruncated(content: string): boolean {
  return content.startsWith("[tool output too large");
}

/**
 * 从截断标记里取回**落盘文件路径**（取不到就 `undefined`）。
 *
 * ⚠️ 这个路径**很可能已经不存在了**：实测它们都在 `/var/folders/...T/`，
 * 系统会清（issue #387 §2.5 原话：「实测今早那几个已经没了」）。
 * 所以界面上只能把它当**线索**摆出来，不能说「去那个文件看全文」。
 */
export function truncatedFilePath(content: string): string | undefined {
  const m = /^path: (.+)$/m.exec(content);
  return m ? m[1].trim() : undefined;
}

/**
 * 结果的四种呈现。
 *
 * ⚠️ 这是**三态不塌缩**：`unfinished` 和 `lost` 绝不合并成同一个「没有」。
 */
export type ResultView =
  /** 轮次还没收尾 —— `chat_message` 是 TurnEnd 才写的，所以正文天然还没有 */
  | { kind: "unfinished" }
  /** 轮次收尾了，正文却不在 —— 这个才是真的丢了 */
  | { kind: "lost"; declaredBytes?: number }
  /** 全显示（A1：默认不折叠） */
  | {
      kind: "whole";
      text: string;
      bytes: number;
      /** 写入时就被截断了（见 [`isWriteTruncated`]）—— 那这份也不是真全文 */
      writeTruncated: boolean;
      filePath?: string;
    }
  /** 太大，折叠成头 ± 尾（A2），并**说清丢了多少**（A3） */
  | {
      kind: "folded";
      head: string;
      tail: string;
      /** 原文一共多少字节 */
      bytes: number;
      /** 头 + 尾一共给了多少字节 */
      keptBytes: number;
      /** 掐掉多少字节 —— A3：「不许静默少给」 */
      omittedBytes: number;
      writeTruncated: boolean;
      filePath?: string;
    };

/**
 * 把「原始数据」翻成「界面该说什么」——**唯一入口**。
 *
 * @param args.result       `chat_message.content` 原样（没有就是 `undefined`）
 * @param args.turnEnded    这一轮收尾了没（`chat_turn.end_reason` 有值）
 * @param args.declaredBytes 当时声明的结果字节数（`chat_tool_call.result_size`）。
 *                          只在「丢了」时用来说「有过，多大」
 */
export function presentResult(args: {
  result?: string;
  turnEnded: boolean;
  declaredBytes?: number;
}): ResultView {
  const { result, turnEnded } = args;

  // 没有正文 —— 只有两句话能说，而且它们不一样
  if (result === undefined || result === null) {
    if (!turnEnded) return { kind: "unfinished" };
    return args.declaredBytes === undefined
      ? { kind: "lost" }
      : { kind: "lost", declaredBytes: args.declaredBytes };
  }

  const bytes = utf8Bytes(result);
  const writeTruncated = isWriteTruncated(result);
  const filePath = writeTruncated ? truncatedFilePath(result) : undefined;

  if (bytes <= RESULT_FOLD_THRESHOLD_BYTES) {
    return { kind: "whole", text: result, bytes, writeTruncated, filePath };
  }

  const head = headWithin(result, RESULT_HEAD_BYTES);
  const tail = tailWithin(result, RESULT_TAIL_BYTES);
  const keptBytes = utf8Bytes(head) + utf8Bytes(tail);

  return {
    kind: "folded",
    head,
    tail,
    bytes,
    keptBytes,
    // 理论上恒 > 0（否则就不会走折叠这条），但保持是算出来的，不是常数
    omittedBytes: bytes - keptBytes,
    writeTruncated,
    filePath,
  };
}

/** 取前 `maxBytes` 字节，**按字符边界切**（不切开 UTF-8 / 代理对） */
function headWithin(s: string, maxBytes: number): string {
  // 常见路径先算一次，够短就整个给（省掉逐字符遍历）
  if (utf8Bytes(s) <= maxBytes) return s;
  let bytes = 0;
  let cut = 0;
  for (const ch of s) {
    const b = utf8Bytes(ch);
    if (bytes + b > maxBytes) break;
    bytes += b;
    cut += ch.length; // `ch.length` 是 1（BMP）或 2（代理对），正好对上 slice 的下标
  }
  return s.slice(0, cut);
}

/** 取后 `maxBytes` 字节，同样按字符边界切 */
function tailWithin(s: string, maxBytes: number): string {
  if (utf8Bytes(s) <= maxBytes) return s;
  // 按**码点**切，代理对不会被拆成两半
  const chars = Array.from(s);
  let bytes = 0;
  let start = chars.length;
  while (start > 0) {
    const b = utf8Bytes(chars[start - 1]);
    if (bytes + b > maxBytes) break;
    bytes += b;
    start -= 1;
  }
  return chars.slice(start).join("");
}
