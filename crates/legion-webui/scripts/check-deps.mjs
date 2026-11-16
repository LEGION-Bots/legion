#!/usr/bin/env node
/**
 * 前端闸门的**入口自检** —— 依赖装歪了就报「怎么修」，别报 `not recognized`。
 *
 * ## 为什么要有这个脚本
 *
 * issue #342：`node_modules/.bin` 某次凭空消失，于是四条闸门
 * （`typecheck` / `test` / `check:*`）全部跑不了，报的是：
 *
 *     'svelte-check' is not recognized as an internal or external command
 *
 * 那句话**只说了坏，没说怎么修**。当时为了继续干活我用
 * `node node_modules/vitest/vitest.mjs run` 这类绝对路径绕过去 ——
 * 而**绕过去就等于放弃了标准入口**，代价立刻显现：
 * 绕行期间 `npm run typecheck` 一次没跑通，`svelte-check` 报的 4 个 error 一直挂着
 * （那 4 个错误在 vite HMR 下完全不报）。
 *
 * ⇒ 判据：**故障要报出「怎么修」，不能只报「坏了」。**
 *
 * ## 它拦什么（只拦一种，故意收窄）
 *
 * `node_modules/.bin` 不存在。
 *
 * 这是 #342 的**准确症状**，也是 `npm run <bin>` 失败的直接原因。
 * 不去猜「装得完不完整」—— 那是 `npm ci` 的事，各闸门自己会在坏的地方报错。
 * 这个脚本只负责：**别让人看到一句看不懂的 `not recognized`**。
 *
 * ## 顺带多说一句：`preinstall` 守卫**拦不住 `npm ci`**（2026-11-16 实测）
 *
 * 本想用 `package.json` 的 `preinstall` 检测「worktree 里的 node_modules 是 junction
 * ⇒ 拒装」，让所有 worktree 自动带上这道闸。**实测不成立**：
 *
 * | 命令 | `preinstall` 跑的时候 node_modules 还在吗 | junction 目标内容 |
 * |---|---|---|
 * | `npm ci` | **不在**（`lstat` ENOENT） | **被清空**（0 项） |
 * | `npm install` | **不在**（`lstat` ENOENT） | 完好（只是链接被摘掉） |
 *
 * ⇒ npm 先删/摘 `node_modules`、**再**跑 `preinstall`。等你检测得着，早晚了。
 * ⇒ 真正的护栏只能落在「共享目标别放主仓」这类结构层，不在 npm 钩子里。
 *
 * 用法：作为各闸门的 `pre<name>` 钩子自动跑（见 package.json），不用手动调。
 */

import { existsSync, lstatSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const NM = join(ROOT, "node_modules");
const BIN = join(NM, ".bin");

// 快通道：99% 的情况走这里，两个 stat 就结束（不发子进程、不读文件）
if (existsSync(BIN)) process.exit(0);

const GREEN = "\x1b[32m";
const RED = "\x1b[31m";
const YELLOW = "\x1b[33m";
const DIM = "\x1b[2m";
const BOLD = "\x1b[1m";
const OFF = "\x1b[0m";

const lines = [];
const say = (s = "") => lines.push(s);

say(`${RED}${BOLD}✗ 前端依赖装歪了${OFF} —— node_modules/.bin 不存在，依赖它的闸门一条都跑不了。`);

// —— 现场（能说多少说多少，帮下一个人少猜五分钟）——
if (!existsSync(NM)) {
  say(`  ${DIM}node_modules 整个不存在${OFF}`);
} else {
  let link = "";
  try {
    if (lstatSync(NM).isSymbolicLink()) link = "（是**链接**：junction / symlink）";
  } catch {
    /* 读不到就算了，不影响结论 */
  }
  let n = -1;
  try {
    n = readdirSync(NM).length;
  } catch {
    /* 同上 */
  }
  say(`  ${DIM}node_modules 在，${n} 项，但没有 .bin${OFF}${link ? YELLOW + " " + link + OFF : ""}`);

  // ⚠️ `node_modules/.package-lock.json` 是 npm 写完的标记。它在而 .bin 不在
  //    ⇒ 不是“装到一半断了”，是装完之后 .bin 被单独删了（#342 当年的形态）。
  //    它不在 ⇒ 典型的 reify 中途失败：先写包目录、最后才建 .bin。
  if (n > 0) {
    if (existsSync(join(NM, ".package-lock.json"))) {
      say(`  ${DIM}（安装看起来跑完了，唯独 .bin 没了 ⇒ 像是装完之后被删的）${OFF}`);
    } else {
      say(`  ${DIM}（没有 .package-lock.json ⇒ 像是安装中途断了：npm 先写包目录、最后才建 .bin）${OFF}`);
    }
  }
}

say("");
say(`${GREEN}怎么修（幂等，几秒）${OFF}`);
say("");
say(`  ${BOLD}cd crates/legion-webui && npm ci${OFF}`);
say("");
say(`  ${DIM}⚠️ 如果这个目录是 worktree 且 node_modules 是链接 ⇒ 别在这里装，去主仓装：${OFF}`);
say(`  ${DIM}   cd <主仓>/crates/legion-webui && npm ci${OFF}`);
say(`  ${DIM}   （npm ci 是「先清空再装」，而链接指向主仓那一份 ⇒ 会把主仓的清掉。见 issue #342）${OFF}`);
say("");
say(`${DIM}⚠️ 安装前先停掉正在跑的 dev server：lightningcss 的 .node 被占用会让 ci 在同一个地方再挂一次。${OFF}`);
say("");
say(`${YELLOW}⚠️ 别用绝对路径绕（node node_modules/xxx/xxx.mjs）—— 绕过去等于放弃标准入口，${OFF}`);
say(`${YELLOW}   而标准入口是唯一被 CI 逐字复制的那条命令（#342 的真实代价）。${OFF}`);

console.error(lines.join("\n"));
process.exit(1);
