"""生成 v4 密度对比页：复制 v3 的界面 4 份，套不同密度档并排显示。"""

import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(HERE, "../main/v3-workbench-ownerless.html"), encoding="utf-8").read()
style = re.search(r"<style>(.*?)</style>", src, re.S).group(1)
i0 = src.index('<div class="app"')
i1 = src.index("<script>", i0)
app_html = src[i0:i1].rstrip()
# 去掉 id（复制多份会重复）；CSS 全用 class，所以安全
app_html = app_html.replace('<div class="app" id="app"', '<div class="app"')
app_html = re.sub(r'\sid="[^"]*"', "", app_html)

# ============ 4 档密度 ============
D = {
    "d0": dict(
        label="D0 · 现状", sub="v3 原样（不改）", accent="#6b6b75",
        titlebar=44, rail=76, railbtn=48, raillabel=10, railicon=22,
        sessions=268, sesspad="0 12px 12px", panehead=52,
        av=42, avfont=15, sessgap=11, sesspadin=9, sessname=13.5, sessprev=12,
        chathead=56, avsm=30, chattitle=14, chatsub=11.5,
        msgspad="34px 30px", msgsgap=28, who=12, bubble=14, bubblepad="11px 16px",
        composer=200, composerpad=14, ph=14, round=34, bodygap=12,
    ),
    "d1": dict(
        label="D1 · 舒适", sub="小幅收紧", accent="#70a6d2",
        titlebar=40, rail=64, railbtn=42, raillabel=9.5, railicon=20,
        sessions=248, sesspad="0 10px 10px", panehead=46,
        av=38, avfont=14, sessgap=9, sesspadin=7, sessname=13, sessprev=11.5,
        chathead=48, avsm=28, chattitle=13.5, chatsub=11,
        msgspad="24px 24px", msgsgap=20, who=11.5, bubble=13.5, bubblepad="10px 14px",
        composer=140, composerpad=12, ph=13.5, round=30, bodygap=10,
    ),
    "d2": dict(
        label="D2 · 紧凑 ⭐", sub="推荐", accent="#6fae86",
        titlebar=36, rail=56, railbtn=38, raillabel=9, railicon=19,
        sessions=230, sesspad="0 8px 8px", panehead=40,
        av=34, avfont=13, sessgap=8, sesspadin=6, sessname=12.5, sessprev=11,
        chathead=42, avsm=26, chattitle=13, chatsub=10.5,
        msgspad="16px 16px", msgsgap=14, who=11, bubble=13, bubblepad="8px 12px",
        composer=88, composerpad=10, ph=13, round=27, bodygap=8,
    ),
    "d3": dict(
        label="D3 · 极紧", sub="能塞多少塞多少", accent="#f0b862",
        titlebar=32, rail=48, railbtn=34, raillabel=8.5, railicon=18,
        sessions=212, sesspad="0 6px 6px", panehead=36,
        av=30, avfont=12, sessgap=7, sesspadin=5, sessname=12, sessprev=10.5,
        chathead=38, avsm=24, chattitle=12.5, chatsub=10,
        msgspad="12px 12px", msgsgap=10, who=10.5, bubble=12.5, bubblepad="7px 10px",
        composer=72, composerpad=8, ph=12.5, round=24, bodygap=6,
    ),
}


def css_for(k, v):
    if k == "d0":
        return ""  # 原样，不覆盖
    p = f'.app[data-density="{k}"]'
    return f"""
{p} .titlebar {{ height: {v['titlebar']}px; flex: 0 0 {v['titlebar']}px; }}
{p} .rail {{ width: {v['rail']}px; flex: 0 0 {v['rail']}px; }}
{p} .rail-btn {{ width: {v['railbtn']}px; height: {v['railbtn']}px; }}
{p} .rail-btn svg {{ width: {v['railicon']}px; height: {v['railicon']}px; }}
{p} .rail-label {{ font-size: {v['raillabel']}px; margin-bottom: 2px; }}
{p} .sessions {{ width: {v['sessions']}px; flex: 0 0 {v['sessions']}px; padding: {v['sesspad']}; }}
{p} .pane-head {{ height: {v['panehead']}px; flex: 0 0 {v['panehead']}px; }}
{p} .av {{ width: {v['av']}px; height: {v['av']}px; flex: 0 0 {v['av']}px; font-size: {v['avfont']}px; }}
{p} .session {{ gap: {v['sessgap']}px; padding: {v['sesspadin']}px; }}
{p} .sess-name {{ font-size: {v['sessname']}px; }}
{p} .sess-prev {{ font-size: {v['sessprev']}px; margin-top: 2px; }}
{p} .chat-head {{ height: {v['chathead']}px; flex: 0 0 {v['chathead']}px; }}
{p} .av-sm {{ width: {v['avsm']}px; height: {v['avsm']}px; font-size: {round(v['avsm']*0.45)}px; }}
{p} .chat-title {{ font-size: {v['chattitle']}px; }}
{p} .chat-sub {{ font-size: {v['chatsub']}px; }}
{p} .msgs {{ padding: {v['msgspad']}; gap: {v['msgsgap']}px; }}
{p} .msg {{ gap: {max(4, v['msgsgap']//3)}px; }}
{p} .who {{ font-size: {v['who']}px; }}
{p} .bubble {{ font-size: {v['bubble']}px; padding: {v['bubblepad']}; }}
{p} .composer {{ height: {v['composer']}px; padding: {v['composerpad']}px; margin-bottom: 12px; }}
{p} .composer .ph {{ font-size: {v['ph']}px; }}
{p} .composer-bar {{ gap: {max(6, v['composerpad']-4)}px; }}
{p} .round {{ width: {v['round']}px; height: {v['round']}px; font-size: {round(v['round']*0.5)}px; }}
{p} .app-body {{ gap: {v['bodygap']}px; padding: 0 {max(4, v['bodygap']//2)}px {max(4, v['bodygap']//2)}px; }}
"""


def card(k, v):
    # ⚠️ app_html **本身**就是 <div class="app" …> —— 不能再套一层（踩过：会嵌套）
    #    直接在它上面补一个 data-density 属性即可
    inner = app_html.replace('<div class="app"', f'<div class="app" data-density="{k}"', 1)
    return f"""
  <section class="card" data-d="{k}">
    <header>
      <span class="dot" style="background:{v['accent']}"></span>
      <b>{v['label']}</b>
      <span class="sub">{v['sub']}</span>
      <span class="nums">composer {v['composer']} · rail {v['rail']} · 会话行 ~{v['sesspadin']*2 + v['av']} · 正文 {v['bubble']}px</span>
    </header>
    <div class="frame">{inner}</div>
  </section>"""


overrides = "".join(css_for(k, v) for k, v in D.items())
cards = "".join(card(k, v) for k, v in D.items())

html = f"""<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<title>legion 界面密度对比 · 4 档</title>
<style>
{style}

/* ============ 对比页布局（不改 v3 原稿）============ */
html, body {{ height: auto; overflow: auto; }}
body {{ background: #08080a; margin: 0; }}
.page-head {{
  position: sticky; top: 0; z-index: 99; backdrop-filter: blur(12px);
  background: rgba(8,8,10,.86); border-bottom: 1px solid #1e1e24;
  padding: 12px 18px; display: flex; align-items: baseline; gap: 14px; flex-wrap: wrap;
}}
.page-head h1 {{ font-size: 15px; font-weight: 600; color: #e6e6ec; margin: 0; }}
.page-head .desc {{ font-size: 11.5px; color: #6b6b75; }}
.page-head .zoom {{ margin-left: auto; display: flex; gap: 6px; align-items: center; }}
.page-head button {{
  font: inherit; font-size: 11.5px; padding: 4px 10px; border-radius: 6px;
  border: 1px solid #2a2a33; background: #16161c; color: #a5a5b1; cursor: pointer;
}}
.page-head button.on {{ border-color: #3a4a5a; color: #8fc6e0; }}

.wrap {{
  display: grid; grid-template-columns: 1fr 1fr; gap: 14px; padding: 14px 18px 40px;
}}
.card {{ border: 1px solid #232329; border-radius: 12px; background: #0e0e13; overflow: hidden; }}
.card header {{
  display: flex; align-items: center; gap: 9px; padding: 9px 13px;
  border-bottom: 1px solid #1c1c22; font-size: 12.5px;
}}
.card .dot {{ width: 7px; height: 7px; border-radius: 50%; }}
.card b {{ color: #e6e6ec; font-weight: 600; }}
.card .sub {{ color: #8f8f99; }}
.card .nums {{ margin-left: auto; font-size: 10.5px; color: #55555f; font-family: ui-monospace, Menlo, monospace; }}

.frame {{ position: relative; overflow: hidden; background: #08080a; }}
.frame .app {{
  position: absolute; left: 0; top: 0;
  transform-origin: top left;
  border-radius: 0; box-shadow: none;
  /* ⚠️ 窗口高度从设计稿的 1004 改成 760 —— 两件事：
     ① 让 4 档一屏可见（不用滚动就能对比）
     ② 760 更贴近真实使用（实测窗口 882 高，app 区 ~830）
     四档都用同一个高度 ⇒ 对比依然公平；消息区高度差 = 密度差的体现 */
  height: 760px;
}}

/* 密度覆盖（就是将来要落到源码的那组数字）*/
{overrides}
</style>
</head>
<body>

<div class="page-head">
  <h1>legion 界面密度 · 4 档对比</h1>
  <span class="desc">同一个界面（has-wb-open）· 同一窗口尺寸 · 只改尺寸不改结构</span>
  <span class="zoom">
    <button data-z="1" class="on">并排概览</button>
    <button data-z="2">放大细看</button>
  </span>
</div>

<div class="wrap" id="wrap">
{cards}
</div>

<script>
  const wrap = document.getElementById('wrap');
  const RATIO = 760 / 1929;

  function layout() {{
    const cols = wrap.dataset.cols === '1' ? 1 : 2;
    wrap.style.gridTemplateColumns = 'repeat(' + cols + ', 1fr)';
    document.querySelectorAll('.frame').forEach(f => {{
      const w = f.clientWidth;
      if (!w) return;
      const s = w / 1929;
      const app = f.querySelector('.app');
      app.style.transform = 'scale(' + s + ')';
      f.style.height = Math.round(760 * s) + 'px';
    }});
  }}

  document.querySelectorAll('.zoom button').forEach(b => {{
    b.addEventListener('click', () => {{
      document.querySelectorAll('.zoom button').forEach(x => x.classList.remove('on'));
      b.classList.add('on');
      wrap.dataset.cols = b.dataset.z;
      requestAnimationFrame(layout);
    }});
  }});

  window.addEventListener('resize', layout);
  // 跑三次：CSS 加载 / 字体 / grid 布局各可能改变 frame 宽度（第 1 次量不准）
  layout();
  requestAnimationFrame(layout);
  window.addEventListener('load', layout);
  setTimeout(layout, 120);
</script>
</body>
</html>
"""

open(os.path.join(HERE, "v4-density-compare.html"), "w", encoding="utf-8").write(html)
print("written:", len(html), "bytes")
