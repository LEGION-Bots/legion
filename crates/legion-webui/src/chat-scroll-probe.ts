/**
 * #191 切会话落位 probe 的挂载入口。
 *
 * 用法（CDP）：
 * ```js
 * await window.__probe.switchTo("t1", 1093)   // 切到长会话
 * window.__probe.measure()                     // 看几何
 * ```
 */
import { mount } from "svelte";
import Probe from "$lib/dev/ChatScrollProbe.svelte";

const target = document.getElementById("app");
if (!target) throw new Error("probe: #app 不存在");

mount(Probe, { target });
