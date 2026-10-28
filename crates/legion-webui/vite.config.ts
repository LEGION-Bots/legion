/// <reference types="vitest/config" />
import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

export default defineConfig({
  plugins: [svelte()],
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
