/**
 * **新建伙伴的默认名字 —— 从内置英文人名表里随机抽一个，id 与昵称同名**。
 *
 * ## 为什么是一张内置表，而不是 faker 那类库
 *
 * id 的规则是 `^[a-z0-9_]{2,24}$`（`contract.ts` 的 `createAgent` 注释 /
 * `PartnersSection` 的 `idError` / 后端校验三处同源）—— **中文名进不了 id**。
 * faker 的 `zh_CN` locale 吐的是中文名，过不了那道校验；为了抽一个词背一份
 * locale 数据不划算。这张表里的每个名字**本身就是合法 id**：全小写字母、
 * 2–12 字符（昵称上限是 12 码点）、避开 Windows 保留名（con / prn / aux / nul /
 * com1-9 / lpt1-9）。
 *
 * ## 撞名
 *
 * 已占用的 id（在编 + 已移除，由调用方传进来）**先滤掉再抽** ⇒ 抽出来的一定不撞。
 * 表全被占满时返回 `null`（调用方留空，让人自己填，不硬编一个不合法或撞名的）。
 *
 * ## rng 可注入（AGENTS.md §2.4）
 *
 * 跟 `randomAvatarSpec` 一样是纯函数：同一串 rng ⇒ 同一个结果，单测不用赌运气。
 *
 * ## 为什么不自动提交
 *
 * `id` 是身份（创建后不可改，见 contract.ts），所以只**预填**进表单，
 * 人看着不对可以改、也可以点「换一个」，提交还是走原来那个「安装/创建」按钮。
 */

/** 英文人名表（按字母序）。⚠️ 改这张表要同步过 `agent-name.test.ts` 的三条断言 */
export const AGENT_NAME_POOL: readonly string[] = [
  "aaron",
  "alice",
  "amber",
  "april",
  "asher",
  "austin",
  "ava",
  "basil",
  "bella",
  "benny",
  "bianca",
  "blake",
  "bonnie",
  "caleb",
  "carmen",
  "clara",
  "cleo",
  "colin",
  "cora",
  "daphne",
  "darius",
  "declan",
  "dina",
  "dora",
  "eden",
  "elias",
  "ellie",
  "elsa",
  "ember",
  "emil",
  "erin",
  "esther",
  "ezra",
  "felix",
  "fern",
  "finn",
  "flora",
  "gideon",
  "gina",
  "greta",
  "hank",
  "harper",
  "hazel",
  "hector",
  "helen",
  "hugo",
  "ines",
  "iris",
  "isaac",
  "ivan",
  "jade",
  "jasper",
  "jill",
  "jonah",
  "jude",
  "june",
  "kai",
  "kira",
  "lara",
  "leo",
  "leona",
  "liam",
  "lily",
  "lina",
  "lola",
  "lucas",
  "lucy",
  "luna",
  "mabel",
  "marco",
  "maren",
  "mason",
  "maya",
  "miles",
  "milo",
  "mira",
  "nadia",
  "nina",
  "nora",
  "olive",
  "otis",
  "owen",
  "paige",
  "pearl",
  "quinn",
  "rhea",
  "rico",
  "rosa",
  "ruby",
  "sadie",
  "sara",
  "seth",
  "silas",
  "simon",
  "sofia",
  "sonia",
  "stella",
  "tessa",
  "theo",
  "toby",
  "wade",
  "wendy",
  "willa",
  "xander",
  "yuri",
  "zara",
  "zeke",
  "zoe",
];

/** `randomAgentName` 的返回值：id 与昵称同名 */
export interface RandomAgentName {
  id: string;
  nickname: string;
}

/**
 * 抽一个改名候选。
 *
 * @param rng   返回 `[0, 1)` 的随机源，默认 `Math.random`。单测注入受控值。
 * @param taken 已被占用的 id（在编 + 已移除）—— 命中的名字直接不进候选池。
 */
export function randomAgentName(
  rng: () => number = Math.random,
  taken: Iterable<string> = [],
): RandomAgentName | null {
  const used = new Set(taken);
  const pool = AGENT_NAME_POOL.filter((n) => !used.has(n));
  if (pool.length === 0) return null;
  // ⚠️ Math.min 夹一道：Math.random 契约是 [0,1)，但注入的假 rng 可能返回 1
  //    （测试边界就故意这么做）⇒ 夹住就不会拿到 undefined。
  const name = pool[Math.min(pool.length - 1, Math.floor(rng() * pool.length))]!;
  return { id: name, nickname: name };
}
