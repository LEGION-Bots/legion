/// <reference types="vitest/config" />
import { readFileSync } from "node:fs";
import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";

/**
 * ⭐ 应用版本号的**唯一前端来源** = `tauri.conf.json`（2026-11-04 加）。
 *
 * ## 为什么不再在 TS 里写死
 *
 * 打 0.2 之前，`host.ts` 的 `HOST_INFO.version` 和 `mock-adapter.ts` 的
 * `APP_VERSION` 各写死了一个 `"0.1.0"` —— 跟 `Cargo.toml` / `tauri.conf.json`
 * 一起，**同一个事实有四个来源**。
 *
 * 后果不是「可能不一致」，是**必然不一致**：发版时改了两处、忘了另两处，
 * 而界面/工作台看到的版本号**不会报错**，只会悄悄说谎。
 *
 * ## 为什么读 `tauri.conf.json` 而不是 `Cargo.toml`
 *
 * 判据：**谁决定产物**。打包出来的 app/dmg 的版本号来自 `tauri.conf.json`，
 * Finder 里看到的、dmg 文件名里的都是它。前端显示「我是哪个版本」应该跟
 * **产物**一致，而不是跟 Rust crate 的版本一致。
 *
 * ⚠️ 剩下 `Cargo.toml` 那份是 Tauri 固有的（`env!("CARGO_PKG_VERSION")` 给
 * `getVersion` 命令用），两个文件必须同版本 —— 这条靠人守，写在这里是为了
 * 下次改版本时**知道有两处**。
 */
const tauriConf = JSON.parse(
  readFileSync(fileURLToPath(new URL("./src-tauri/tauri.conf.json", import.meta.url)), "utf8"),
) as { version: string };

export default defineConfig({
  // ⚠️ `tailwindcss()` 只负责编译 `tailwind.css`（@theme + utilities），
  //    不做任何样式注入 —— 实际层叠全看 src/tailwind.css 里的 @layer 声明。
  plugins: [svelte(), tailwindcss()],
  define: {
    __APP_VERSION__: JSON.stringify(tauriConf.version),
  },
  resolve: {
    alias: {
      $lib: fileURLToPath(new URL("./src/lib", import.meta.url)),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  test: {
    include: ["src/**/*.test.ts"],
    // ⚠️ **钉死时区**，否则 CI（UTC）和本地（UTC+8）跑出不同结果。
    //
    // `src/lib/records/date.test.ts` 里断言了「UTC 20:00 在东八区是次日」这类事实 ——
    // 在 UTC 机器上跑会全红，在 +8 机器上全绿 ⇒ 典型「本地绿、CI 红」。
    //
    // 钉在 UTC+8（不是 UTC）：因为**断言的是东八区语义**，
    // 而用户和开发都在东八区。钉 UTC 的话测试会变成「验 UTC 代码」，
    // 跟实际使用场景脱节。
    env: { TZ: "Asia/Shanghai" },
  },
});
