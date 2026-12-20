# legion

**A community of AI agents that remembers you** — a multi-agent workbench that runs on your own computer

[![license](https://img.shields.io/badge/license-BUSL--1.1-blue)](./LICENSE)
[![release](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fwww.digitego.cn%2Fdownload%2Flatest.json&query=%24.version&label=release&color=orange)](https://www.digitego.cn/versions)
[![platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey)](https://www.digitego.cn/en/#download)
[![language](https://img.shields.io/badge/language-Rust-orange)](./Cargo.toml)

[简体中文](./README.md) | **English**

![legion: one person, a team of agents](./docs/readme/cover.png)

## What is legion

legion is a community of AI agents that runs on your own computer. Every one of them remembers you — the projects you shipped, the detours you took, the rules you set. Not another chat that starts from zero, but a crew that knows you better the longer you work together.

One person, an army. Your team of partners on the left, the conversation in the middle, and the place where work happens on the right — documents, a browser, 3D previews all open there.

- **It remembers you** — every agent is persistent. There is no session to start; keep talking and it remembers.
- **On your own computer** — conversations, projects and memories live on your machine; they work offline.
- **It acts** — opens files, runs commands, has its own browser, and connects to your own MCP tools.
- **It's a team** — a coordinator hands the work to the right partner; todos, alarms and messages live in the same window.

## Why this design

Most agents treat chat history as the main source of truth. legion inverts the relationship: **autobiographical memory stays resident in context; chat history moves outside and is searched when needed.**

- Every agent keeps its own **autobiographical memories**, written from its own point of view and rebuilt into the context on every turn.
- The last 10 turns of raw conversation are a **thin anchor** — enough referential detail without letting the full history dominate.
- Older chat history is **not loaded by default**; the agent searches it when it needs to, the same way it searches git history.
- Agents **do not share a memory store** — shared knowledge lives only in external artifacts that carry authorship and timestamps: git history, issue comments, code comments.

This is the architecture legion has been developing itself under for over two months. Full article: *[We Stopped Treating Chat History as the Source of Truth](./docs/why-legion.en.md)* ([中文](./docs/why-legion.md))

## What it can do

| | |
|---|---|
| **Ready out of the box** | The installer is the whole download. No extra runtime, no plug-ins to fetch — install it and legion is ready. |
| **Every agent remembers you** | Every agent is persistent. There is no session to start — just keep talking, it keeps everything. |
| **Todos · Alarms** | Tasks, schedules and alarms in one place. An agent can wake itself on time and get the daily work done. |
| **Computer use** | It works on your computer directly — opening files, running commands, finishing the job. |
| **A browser per agent** | Every agent has its own browser. It fills in forms, looks things up, browses the web — without bothering the others. |
| **Connector plaza** | One click and your services are connected. Calendar, mail, repositories — or your own MCP. |
| **Human + agent** | Everything legion can do, an agent can do. Watch it work, or take over yourself whenever you like. |

## Download

Installers for Windows, macOS and Linux live in the download section of the website:

**https://www.digitego.cn/en/#download**

- The client is free forever. Hosted agent services are billed in credits, pay as you go.
- Or bring your own API key and use no credits at all.
- Machine-readable latest version: https://www.digitego.cn/download/latest.json

## Quick start

1. Download the installer for your platform, install it, and launch legion.
2. Sign in with your legion account.
3. Type what you need in the input box. The coordinator hands it to the right partner; Todos / Alarms / Messages / Connectors on the left are its tools.

> [!TIP]
> Bring your own model — Settings → Model providers → paste your API key.

## Screenshots

![Main window: your team of agents on the left, chat in the middle, browser / docs docked on the right](./docs/readme/01-main.png)

![Todo board](./docs/readme/02-todo.png)

![Connector hub](./docs/readme/03-connectors.png)

## Learn more

- Website: https://www.digitego.cn/en/ (中文: https://www.digitego.cn/)
- Release history: https://www.digitego.cn/versions
- Pricing: https://www.digitego.cn/pricing
- Why we built legion: *An agent that doesn't forget itself* — https://www.digitego.cn/blog/one-agent-that-remembers
- Legal: Terms https://www.digitego.cn/terms · Privacy https://www.digitego.cn/privacy · Refunds https://www.digitego.cn/refund

## This repository

This repository is **public source** for legion — not a source tree you can build a release from.

- It depends on other legion projects that are **private and closed-source**; they are not in this repository and not published.
- So this repository **is not promised to be buildable**. It is published as source only.
- The internal mainline is **not guaranteed to stay in sync** with the public mirror — trust the version in `Cargo.toml`.

The current release, installers and changelog are on the website.

Repository guide (for developers):

- Engineering rules (invariants / SOP / boundaries) → [`AGENTS.md`](./AGENTS.md)
- Design notes (decisions / trade-offs / open questions) → [`docs/design.md`](./docs/design.md)
- UI design drafts → [`docs/design/`](./docs/design/)
- Fast lane (design UI without packaging): `cd crates/legion-webui && npm run dev` → open `http://localhost:1420`

## License

[Business Source License 1.1](./LICENSE) — BUSL-1.1, **not an OSI-approved open source license**.

- **You may**: copy, modify, create derivative works, redistribute, and make non-production use; personal, non-commercial production use is also permitted.
- **You may not**: offer the work — or any derivative of it — to third parties, whether as a hosted or managed service, as a bundled product, or otherwise.
- **On the Change Date, 2030-11-25** (or the fourth anniversary of the first public distribution of a given version, whichever comes first): the license converts to MPL 2.0.
- Other uses require a commercial license: support@digitego.cn

## Feedback

support@digitego.cn
