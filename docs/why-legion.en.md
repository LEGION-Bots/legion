# We Stopped Treating Chat History as the Source of Truth

> An inverted memory architecture for continuous individual agents
>
> Xuan Deng ([@kaluluosi](https://x.com/kaluluosi)) · first published on X, 2026-12-19 · [original post](https://x.com/kaluluosi/status/2134269777627775485) · [中文](./why-legion.md)

Most agent memory systems treat the conversation history as the primary source of truth and memory as an external plugin. We did the opposite. After running a multi-agent system on its own codebase for over two months, we found that this inversion produced more stable long-term behavior than we expected.

## The Problem with Chat-History-Centric Design

In most current agent architectures, the working context is built primarily from the conversation history (sometimes compressed, sometimes retrieved). External memory systems are treated as optional supplements. This design implicitly assumes that what was said in the conversation is a reliable representation of the current state of the world.

In real software projects, this assumption frequently breaks. Code changes, issues get closed by other agents, pull requests get merged, and requirements shift. When chat history remains the dominant context, agents tend to over-trust their own previous statements and under-weight actual changes in the repository. They become anchored to an outdated conversational reality.

## Inverting the Relationship

![GNM · three-layer memory](./readme/why-three-layer-memory.jpg)

In Legion, we inverted this relationship:

- **Autobiographical memory is resident context.** Each agent maintains a continuously updated set of autobiographical memories (we call them rem entries). These are written from the agent's own perspective and are always present in the context window.
- **Recent raw conversation is a thin anchor.** Only the last 10 turns of raw dialogue are included by default. This preserves immediate referential detail and attention without letting the full history dominate.
- **Full chat history is external.** Older conversation is not loaded by default. Agents can search it when needed, the same way they search git history or issue comments.

The context is rebuilt on every turn in a sawtooth pattern:

- Top: a slowly evolving self-identity summary (refreshed every ~20 turns)
- Middle: last 10 turns of raw conversation
- Bottom: recent autobiographical memories

The agent itself has no direct write access to its memory. A separate sidecar process distills new rem entries after each turn. This separation is deliberate.

## Nested Corrections and Reconciliation

Because memory is append-only and self-referential, corrections are handled by creating new memories that explicitly reference older ones. When a user says "I was wrong earlier," the system does not rewrite history. It adds a new entry that cites the previous claim and records the correction. Over time this creates a lightweight chain of self-referential memories.

We also observed a useful side effect: when an agent's autobiographical memory conflicts with the current state of the repository, the agent tends to investigate the discrepancy rather than defend the memory or the old chat log. It behaves more like someone noticing that an object has moved than someone insisting the object must still be where they last saw it.

## Memory Isolation Between Agents

Agents do not share a memory store. Each has its own autobiographical memory. Shared project knowledge lives only in external artifacts that already carry authorship and timestamps: git history, issue comments, code comments, and chat search. This mirrors how human teams operate—people do not share a hippocampus. Pooling subjective memory tends to blur identity and flatten behavior.

## What We Observed After Two Months

Legion has been developing itself using this architecture. Over roughly two months:

- The codebase stayed under 240k lines with balanced additions and deletions.
- Significant refactoring work remained stable.
- Agents spontaneously began notifying relevant peers on cross-module issues and reporting back to the agent that assigned them work.
- Daily feature work and bug fixes largely progressed without manual orchestration.

We did not design most of these coordination behaviors explicitly. They emerged from the combination of continuous individual identity, memory isolation, and external artifacts as the shared source of truth.

## Limitations

This approach is not free. The quality of the sidecar distillation matters a great deal, because agents treat their autobiographical memory as relatively trustworthy. The system has also not yet been tested on fully autonomous large-scale architectural changes without human direction-setting. And while nested corrections work cleanly for occasional human mistakes, we have not stress-tested extremely frequent or contradictory revisions.

## Closing

The core claim is simple: in long-running, multi-agent software work, treating conversation history as the primary context creates a systematic bias toward outdated conversational reality. Making autobiographical memory resident, and conversation history external and queryable, appears to reduce that bias while preserving individual continuity. The two-month self-development run suggests this inversion is at least viable. Whether it is generally preferable remains an open question, but it is no longer just a theoretical one.

---

中文: [我们不再把聊天记录当作事实来源](./why-legion.md) · Original post on X: <https://x.com/kaluluosi/status/2134269777627775485>
