#!/usr/bin/env python3
"""表情包查询：read index.json（脚本同目录），按关键词过滤后只返回少量命中片段。

设计要点：
- 索引 2.4MB / 7934 条，绝不整份打印；search 默认最多 8 条、硬上限 30。
- 产出是 markdown 图片片段 ![表情包:名](url)，直接拼进回复即可（legion 渲染远程图）。
- 两源 URL 前缀不同，索引里用 source 字段区分；结果标注来源。
"""
import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
INDEX = os.path.join(HERE, "index.json")
MAX_HITS = 30
DEFAULT_HITS = 8


def load():
    with open(INDEX, encoding="utf-8") as f:
        return json.load(f)


def cmd_info(args):
    d = load()
    print(f"index: {d['generated_at']} | 共 {d['count']} 条")
    for s in d["sources"]:
        print(f"  - {s['id']}: {s['count']} 条 | {s['repo']} | license={s['license']}")
    print("提示：图片走远程 URL，离线/内网渲染不出来；命中即用即弃，别整份读索引。")


def cmd_categories(args):
    d = load()
    kw = (args.keyword or "").strip().lower()
    buckets = {}
    for it in d["items"]:
        if args.source and it["source"] != args.source:
            continue
        c = it["category"]
        if kw and kw not in c.lower():
            continue
        key = (it["source"], c)
        buckets[key] = buckets.get(key, 0) + 1
    if not buckets:
        print("（无匹配分类）")
        return
    for (src, c), n in sorted(buckets.items(), key=lambda x: (-x[1], x[0][0], x[0][1])):
        print(f"{n:5d}  {src:14s}  {c}")


def cmd_search(args):
    d = load()
    toks = [t for t in args.keyword.lower().split() if t]
    if not toks:
        print("用法：search <关键词> （可多个词，空格分隔）")
        return
    limit = max(1, min(args.limit, MAX_HITS))

    hits = []
    for it in d["items"]:
        if args.source and it["source"] != args.source:
            continue
        hay = (it["name"] + " " + it["category"]).lower()
        score = sum(1 for t in toks if t in hay)
        if score == 0:
            continue
        hits.append((score, it))
    # 命中词多的排前；同分保持索引原序（稳定）
    hits.sort(key=lambda x: -x[0])
    total = len(hits)

    if not hits:
        print(f"（无命中：{args.keyword}）")
        if args.source:
            print(f"  已限定来源 {args.source}，可去掉 --source 再试。")
        return

    shown = hits[:limit]
    print(f"命中 {total} 条，显示前 {len(shown)} 条（关键词：{args.keyword}）：")
    for _, it in shown:
        tag = f"{it['source']}/{it['category']}"
        print(f"![表情包:{tag}]({it['url']})")
    if total > len(shown):
        print(f"… 另有 {total - len(shown)} 条，调大 --limit（上限 {MAX_HITS}）或关键词收窄。")


def main():
    p = argparse.ArgumentParser(description="表情包索引查询（ChineseBQB + EmojiPackage）")
    sub = p.add_subparsers(dest="action", required=True)

    s = sub.add_parser("search", help="按关键词搜图，返回 markdown 图片片段")
    s.add_argument("keyword", help="关键词，可多个词空格分隔")
    s.add_argument("-n", "--limit", type=int, default=DEFAULT_HITS)
    s.add_argument("--source", choices=["chinesebqb", "emojipackage"])
    s.set_defaults(func=cmd_search)

    c = sub.add_parser("categories", help="列分类及条数")
    c.add_argument("keyword", nargs="?", default="", help="可选：按分类名过滤")
    c.add_argument("--source", choices=["chinesebqb", "emojipackage"])
    c.set_defaults(func=cmd_categories)

    i = sub.add_parser("info", help="索引来源与边界")
    i.set_defaults(func=cmd_info)

    args = p.parse_args()
    if not os.path.isfile(INDEX):
        print(f"索引缺失：{INDEX}", file=sys.stderr)
        sys.exit(2)
    args.func(args)


if __name__ == "__main__":
    main()
