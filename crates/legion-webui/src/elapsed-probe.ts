/**
 * 耗时 ticker probe —— 验 #266 的**三种状态**，一次铺全（状态墙思路）。
 *
 * 判据（同 code-probe）：**看到什么就是什么** ——
 * 不手抄样式、不模拟逻辑，直接 mount 真组件、传真数据。
 *
 * ⚠️ 为什么不远征操作主界面：这里要验的是「三种状态各自长什么样」，
 * 而主界面上只会出现其中一种，要看全得手动跑三轮 —— 那是运气，不是验证。
 */
import { mount } from "svelte";
import ElapsedProbe from "$lib/components/ElapsedProbe.svelte";

mount(ElapsedProbe, { target: document.getElementById("app")! });
