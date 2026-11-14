/// <reference types="vitest/config" />
import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";

/**
 * ⭐ 应用版本号**不经过这里**了（2026-11-14，#365）。
 *
 * ## 曾经的做法，和它为什么废了
 *
 * 2026-11-04 加过一个 `define: { __APP_VERSION__: ... }`：构建时读
 * `src-tauri/tauri.conf.json` 的 `version`，注入成全局常量。当时的判据是
 * 「**谁决定产物**」—— 打包 dmg 的版本号来自那个文件，所以前端该跟它对。
 *
 * 后来 #285 把版本号单源到 `Cargo.toml`（`tauri.conf.json` 的 `version` 键
 * 删掉，Tauri 2 缺省自动读 `src-tauri/Cargo.toml` 的 `package.version`，
 * 一路 `version.workspace = true` 通到根 `Cargo.toml`）。**那一步是对的。**
 *
 * 但没人数过这个消费者：键没了 ⇒ `tauriConf.version` 是 `undefined` ⇒
 * `JSON.stringify(undefined)` 返回的是 **`undefined`**（不是字符串 `"undefined"`）
 * ⇒ 打包进 bundle 就是 `void 0`。**dmg 里实锤过**：
 *
 *     name:"legion",version:void 0
 *
 * ## 现在只有一条路
 *
 *     HOST_INFO / 关于页 → ipc.call("getVersion")
 *                        → #[tauri::command] get_version()
 *                        → env!("CARGO_PKG_VERSION")   ← 编译期常量，跟着 cargo bump 走
 *
 * 判据从「谁决定产物」换成 **「谁是真的单一真相源」**：`Cargo.toml` 的
 * workspace 版本是 cargo release 真正 bump 的那一行，`env!` 是编译期烙进去的
 * —— 它**不可能**跟 Cargo.toml 漂。而读文件的这条路每多一个消费者，就多一次
 * 「单源化时漏掉一处」的机会（这次就漏了一个）。
 *
 * ✅ 因此 `vite.config.ts` 里**不再有任何版本号逻辑** —— 想拿版本，走 IPC。
 * ⚠️ 别再加回 `define.__APP_VERSION__`，也别在 TS 里写死字符串：那都是第二个源。
 */
export default defineConfig({
  // ⚠️ `tailwindcss()` 只负责编译 `tailwind.css`（@theme + utilities），
  //    不做任何样式注入 —— 实际层叠全看 src/tailwind.css 里的 @layer 声明。
  plugins: [svelte(), tailwindcss()],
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
