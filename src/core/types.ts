export interface GitAccount {
  id: string;
  name: string;
  email: string;
  color: string;
  /** Optional label e.g. work / personal */
  note?: string;
  createdAt: string;
  updatedAt: string;
}

export interface GitRepoConfig {
  path: string;
  name: string;
  userName: string;
  email: string;
  accountId?: string;
  createdAt: string;
  updatedAt: string;
}

/** Maps a git host (domain) to an account — auto-applies when a repo's origin matches. */
export interface GitHostConfig {
  id: string;
  host: string;
  accountId: string;
  note?: string;
  createdAt: string;
  updatedAt: string;
}

export interface RecentProject {
  id: number;
  path: string;
  name?: string;
  lastOpenedAt: string;
}

/** Parent folder that groups multiple git repos (e.g. D:\\dev\\projects\\workspace) */
export interface GitWorkspace {
  id: number;
  path: string;
  name: string;
  createdAt: string;
}

export interface GitScannedRepo {
  path: string;
  name: string;
}

/** Result of `git_list_branches`: local heads, plus remote-tracking refs with
 *  the remote segment stripped (`origin/feature/x` → `feature/x`) so both
 *  lists key on the same plain branch name. No network. */
export interface GitBranchList {
  current: string;
  local: string[];
  remote: string[];
}

/** One commit a push would take along, with the paths it touched (`git_pending_commits`). */
export interface GitPendingCommit {
  hash: string;
  subject: string;
  when: string;
  files: string[];
}

/** `scope` says which comparison range the backend used: `upstream` (the branch has one),
 *  `remoteTracking` (no upstream but a same-named remote-tracking ref), `unpushed`
 *  (commits on no remote ref at all) or `noCommits` (unborn HEAD). `basis` is the ref name
 *  for the first two; empty for the rest. */
export interface GitPendingCommits {
  branch: string;
  scope: string;
  basis: string;
  commits: GitPendingCommit[];
  /** Real count in the range; `commits` is capped, `truncated` says so. */
  total: number;
  truncated: boolean;
}

export type AppTheme = 'light' | 'dark' | 'system' | 'silver';

/** 桌宠形象 id：换装顺序与帧清单在 lib/petSkins，这里只定设置项能存的取值。 */
export type PetSkinId = 'panda' | 'orb' | 'custom';

export interface AiHubChips {
  workspace: boolean;
  git: boolean;
  dirty: boolean;
}

/** AI call sites that can bind a preferred model (else fall back to default). */
export type AiScene = 'aiHub' | 'report' | 'commit';

export type AiSceneModels = Partial<Record<AiScene, string>>;

/**
 * 侧栏菜单自定义（菜单管理页写入）。权威导航结构在 `lib/navStructure.tsx`，
 * 这里只存覆盖量；任何字段缺失/损坏都会被 `normalizeNavCustomization` 清洗回默认。
 */
export interface NavCustomization {
  /** 菜单默认布局迁移版本；保留用户迁移后的再次排序与换组。 */
  layoutVersion?: number;
  /** 显示名覆盖：导航项用页签 id，分组用 `group:<分组 id>`；删除键 = 恢复默认文案。 */
  renames: Record<string, string>;
  /** 导航项 → 分组 id（覆盖默认分组）。 */
  itemGroups: Record<string, string>;
  /** 导航项完整顺序（新版本新增页签按默认顺序补齐）。 */
  itemOrder: string[];
  /** 分组完整顺序（含自定义分组）。 */
  groupOrder: string[];
  /** 用户新建的分组 id（组名存 renames[`group:<id>`]）。 */
  customGroups: string[];
}

/** 企微线上排障 SkyWalking 环境：测试 / 生产 */
export type WecomSkywalkingEnv = "test" | "prod";

/** 单套 OAP 配置（地址 / 请求头 / 时区） */
export interface WecomSkywalkingProfile {
  addr?: string;
  header?: string;
  /** UTC 偏移分钟数；undefined 跟随本机，0 表示 UTC */
  timezoneOffsetMinutes?: number;
}

export type WecomSkywalkingProfiles = {
  test?: WecomSkywalkingProfile;
  prod?: WecomSkywalkingProfile;
};

/**
 * 单个企微机器人完整配置（凭据 + 回答 + 准入 + 排障/文档）。
 * 本地 `id` 稳定；企微侧 `botId` 可在扫码后写入。
 */
export interface WecomBotProfile {
  /** 本地稳定 UUID */
  id: string;
  /** 企微 Bot ID；未绑定时可空 */
  botId?: string;
  /** DPAPI enc:v1:… 密文 */
  botSecret?: string;
  botDisplayName?: string;
  /** 本机备注（区分用途，如下「生产排障」）；不下发企微/引擎 */
  remark?: string;
  enabled?: boolean;
  corpId?: string;
  corpSecret?: string;
  selfIntro?: string;
  dmPolicy?: string;
  groupPolicy?: string;
  requireMention?: boolean;
  allowUsers?: string[];
  allowGroups?: string[];
  pairedUsers?: string[];
  permission?: string;
  repoPath?: string;
  engine?: "tianji" | "dsh" | "codex" | string;
  dshModel?: string;
  dshEffort?: string;
  codexModel?: string;
  codexEffort?: string;
  /** 天玑引擎选中的模型（AIModelConfig.id）；空 = 跟随「场景模型 → 默认模型」 */
  tianjiModel?: string;
  /** 天玑引擎的思考强度：low | medium | high；空 = 模型默认 */
  tianjiThinking?: string;
  answerMode?: "auto" | "doc" | "doc_code" | "code" | "linked" | string;
  docDir?: string;
  enhanceDmEnabled?: boolean;
  enhanceGroupEnabled?: boolean;
  enhanceDm?: string;
  enhanceGroup?: string;
  skywalkingAddr?: string;
  skywalkingHeader?: string;
  skywalkingTimezoneOffsetMinutes?: number;
  skywalkingEnv?: WecomSkywalkingEnv;
  skywalkingProfiles?: WecomSkywalkingProfiles;
  autoUpdateEnabled?: boolean;
  autoUpdateTime?: string;
  releaseBranch?: string;
  webhookUrl?: string;
  webhookFeishu?: string;
  webhookDingtalk?: string;
  docgenCron?: string;
  docgenEngine?: "inherit" | "tianji" | "dsh" | string;
  docgenDshModel?: string;
  docgenDshEffort?: string;
  /** 文档更新（天玑档）的模型（AIModelConfig.id）；空 = 跟随「场景模型 → 默认模型」 */
  docgenTianjiModel?: string;
  /** 文档更新（天玑档）的思考强度：low | medium | high；空 = 模型默认 */
  docgenTianjiThinking?: string;
  docgenRepoPath?: string;
  docgenDocDir?: string;
  docgenLookbackDays?: number;
  docgenSyncSources?: boolean;
  docgenRepoAllowlist?: string[];
  docgenSystemPrompt?: string;
  docgenQualityPrompt?: string;
  docgenPreview?: boolean;
  docgenFullInit?: boolean;
  docgenQualityCheck?: boolean;
  docgenQualityGate?: boolean;
  docgenPollRelease?: boolean;
  autoCommit?: boolean;
  autoPush?: boolean;
  maxJobs?: number;
  createdAt?: number;
}

export interface AppSettings {
  theme: AppTheme;
  language: 'zh-CN' | 'en-US';
  sidebarCollapsed: boolean;
  autoStart: boolean;
  /** Last selected git repo path for workbench/commit */
  currentGitRepo?: string;
  /** Last selected workspace in Reverse Engineering. */
  reverseDocProjectId?: string;
  /** Global shortcut for ai-hub (e.g. Ctrl+Alt+K) */
  aiHubShortcut?: string;
  /** Persisted context chip toggles for ai-hub */
  aiHubChips?: AiHubChips;
  /** Repos given full-diff context in ai-hub (empty = auto = current repo) */
  aiHubFocusRepos?: string[];
  /** Folders added from the ai-hub workspace picker (persisted; services rescan on boot). */
  aiHubExtraFolders?: string[];
  /** Single repos added from the ai-hub workspace picker. */
  aiHubExtraRepos?: string[];
  /** Sidebar menu customization (menu manager page): renames / order / custom groups. */
  navCustomization?: NavCustomization;
  /** @deprecated Prompt-optimize task removed; kept so old settings JSON still parses. */
  aiHubLastTask?: string;
  /** 任务模式（chat / code / doc / data / research / ops），决定工具子集与上下文采集。 */
  aiHubTaskMode?: string;
  /** 产品轨：code | work。与任务模式正交；work 默认按 doc 收窄工具。 */
  aiHubTrack?: 'code' | 'work';
  /** Predict the next prompt after every answer (one extra model call per round). */
  aiHubSuggest?: boolean;
  /** 编辑档的写入也先弹 diff 确认（默认关）。 */
  agentDiffConfirm?: boolean;
  /** 「以后都允许」记住的 action_kind（如 `cmd:npm`、`git:commit`），上限 20 条。 */
  agentAlwaysAllow?: string[];
  /** 「以后都允许」按仓库记（key = 工作区根路径），选了仓库时优先用它而不是全局。 */
  agentAlwaysAllowByRepo?: Record<string, string[]>;
  /** 「以后都允许」再细到分支：仓库 → 分支 → action_kind 列表。拿到分支时记这一层。 */
  agentAlwaysAllowByBranch?: Record<string, Record<string, string[]>>;
  /** diff 确认按仓库覆盖（key = 工作区根路径）；缺省回落全局 `agentDiffConfirm`。 */
  agentDiffConfirmByRepo?: Record<string, boolean>;
  /** 天玑可以抓取的域名（空 = 不给 web_fetch 工具，除非 webTier=open）。 */
  agentWebAllow?: string[];
  /** 联网策略：off / allowlist（默认）/ open。 */
  agentWebTier?: "off" | "allowlist" | "open" | string;
  /** 搜索服务商：brave / tavily；空 = 不下发 web_search。 */
  agentWebSearchProvider?: string;
  /** 搜索 API key（只存本机 settings）。 */
  agentWebSearchKey?: string;
  /** 允许天玑派只读子代理（task 工具，默认关）。 */
  agentSubagents?: boolean;
  /** 子代理可写（write_file / edit_file / run_command，默认关；仅编辑档及以上生效，复用父回合审批与撤销）。 */
  agentSubagentWrite?: boolean;
  /** 只读调用并发执行（默认开；关掉就逐个跑，步骤顺序更好读）。 */
  agentParallelReads?: boolean;
  /** 429 / 5xx 自动重试（默认开；关掉直接报错，避免重复计费）。 */
  agentRetries?: boolean;
  /** 搜索时仍屏蔽 .gitignore 里的文件（默认开）。 */
  agentGrepIgnore?: boolean;
  /** 长任务先让天玑用 update_plan 列步骤（默认关）。 */
  agentPlanFirst?: boolean;
  /** 思考强度（auto / off / low / medium / high）；缺省 auto，仅部分模型线路生效。 */
  agentThinkingMode?: "auto" | "off" | "low" | "medium" | "high";
  /** 每轮上下文预算（token，默认 48000；越大多带历史，也越贵）。 */
  agentContextTokens?: number;
  /** 单条工具结果回灌上限（字符，默认 12000）。 */
  agentResultCap?: number;
  /** Anthropic 走流式（默认开；某些网关 SSE 支持不好时可关）。 */
  agentAnthropicStream?: boolean;
  /** MCP 总开关（默认开；关掉这一轮不列任何 MCP 工具）。 */
  agentMcpEnabled?: boolean;
  /** 复用两分钟内的上下文缓存（默认开；关掉每问一次都重新采集 git 数据）。 */
  agentFreshContext?: boolean;
  /** 每日 token 预算（0 / 缺省 = 不限），只用于提醒，不阻断提问。 */
  aiUsageDailyBudget?: number;
  /** 工作待办：每日到点提醒未完成项（默认关）。 */
  workTodoRemindEnabled?: boolean;
  /** 提醒时间 HH:mm（默认 09:30）。 */
  workTodoRemindTime?: string;
  /** 上次提醒日期 YYYY-MM-DD（后端 Job 写入，同步到 app_settings）。 */
  workTodoRemindLastDate?: string;
  /** Show desktop floating bubble for ai-hub */
  aiHubBubbleEnabled?: boolean;
  /** Physical screen position of the bubble */
  aiHubBubblePos?: { x: number; y: number };
  /** 桌宠形象（缺省时读旧 localStorage 键 qa-bubble-pet）。 */
  aiHubPetSkin?: PetSkinId;
  /** 桌宠窗边长（逻辑 px，96 / 112 / 128 / 160；主窗下发，后端按它算位置）。 */
  aiHubPetSize?: number;
  /** 安静模式：不冒话、不做主动情绪反应，只保留状态动画。 */
  aiHubPetQuiet?: boolean;
  /** 桌宠好感度 0–100：影响话术档、腮红与撒花密度（无仪表盘 UI）。 */
  aiHubPetAffinity?: number;
  /** 今日已问候日期 `YYYY-MM-DD`，避免一天内重复早安。 */
  aiHubPetGreetedOn?: string;
  /** 首次运行说过一次「右键有菜单 / 双击叫我」的引导，之后不再重复。 */
  aiHubPetHintShown?: boolean;
  /** One-shot tip after first close-to-tray */
  trayHintShown?: boolean;
  /** Preferred model id per AI scene (missing → global default). */
  aiSceneModels?: AiSceneModels;
  /** User-defined AI Hub profiles (builtins are merged at runtime). */
  aiHubProfiles?: AiHubProfile[];
  /** Active AI Hub profile id (builtin:* or custom). */
  aiHubProfileId?: string;
  /** 个人微信 iLink Bot 通道 */
  weixinEnabled?: boolean;
  /** DPAPI enc:v1:… 密文 */
  weixinBotToken?: string;
  weixinBotId?: string;
  weixinUserId?: string;
  /** 默认 https://ilinkai.weixin.qq.com；扫码 confirmed 后可能跳转 */
  weixinBaseUrl?: string;
  /** 企微智能机器人通道（多 bot：每 bot 独立配置；扁平 wecom* 仅作迁移源） */
  /** 已绑定机器人列表（每项独立凭据 / 工作区 / 引擎 / 准入 / 文档） */
  wecomBots?: WecomBotProfile[];
  /** 设置页 / 逆向文档页当前编辑的本地 profile id */
  wecomActiveBotId?: string;
  /** @deprecated 迁入 wecomBots 后只读 */
  wecomEnabled?: boolean;
  /** @deprecated 迁入 wecomBots 后只读 */
  wecomBotId?: string;
  /** DPAPI enc:v1:… 密文 */
  /** @deprecated 迁入 wecomBots 后只读 */
  wecomBotSecret?: string;
  /** 自建应用 Corpid：文档/日程/智能表格等业务 Open API 用（选填） */
  wecomCorpId?: string;
  /** DPAPI enc:v1:… 密文 */
  wecomCorpSecret?: string;
  wecomBotDisplayName?: string;
  /** 当前 active bot 的本地备注镜像（来自 wecomBots[].remark） */
  wecomBotRemark?: string;
  /** Full-sentence identity answer; empty uses the built-in default. */
  wecomSelfIntro?: string;
  /** pairing | allowlist | open | disabled */
  wecomDmPolicy?: string;
  /** allowlist | open | disabled */
  wecomGroupPolicy?: string;
  wecomRequireMention?: boolean;
  wecomAllowUsers?: string[];
  wecomAllowGroups?: string[];
  wecomPairedUsers?: string[];
  /** read | workspace | review | full；默认 read */
  wecomPermission?: string;
  /** 空 = 用 currentGitRepo */
  wecomRepoPath?: string;
  /** 回话引擎：tianji（默认，内置天玑）| dsh（DeepSeek Harness，常驻 ACP 进程） */
  wecomEngine?: "tianji" | "dsh" | string;
  /** DSH 引擎选中的模型（ACP 的不透明 value：`["provider","model"]`）；空 = DSH 默认路由 */
  wecomDshModel?: string;
  /** DSH 引擎的思考强度；空 = provider 默认 */
  wecomDshEffort?: string;
  /** 天玑引擎选中的模型（AIModelConfig.id）；空 = 跟随「场景模型 → 默认模型」 */
  wecomTianjiModel?: string;
  /** 天玑引擎的思考强度：low | medium | high；空 = 模型默认 */
  wecomTianjiThinking?: string;
  /** 问答模式：auto 按问题意图分流（默认）/ doc 文档优先 / doc_code 文档+代码回退 / code 仅代码 */
  wecomAnswerMode?: "auto" | "doc" | "doc_code" | "code" | "linked" | string;
  /** 逆向文档目录（相对工作区），默认 doc */
  wecomDocDir?: string;
  /** 私聊上下文增强提示词开关（默认关） */
  wecomEnhanceDmEnabled?: boolean;
  /** 群聊上下文增强提示词开关（默认关） */
  wecomEnhanceGroupEnabled?: boolean;
  /** 私聊增强提示词（走引擎的问答回合注入；上限 2000 字） */
  wecomEnhanceDm?: string;
  /** 群聊增强提示词（走引擎的问答回合注入；上限 2000 字） */
  wecomEnhanceGroup?: string;
  /** SkyWalking OAP 地址（空 = 不下发排障工具）；始终镜像当前环境档案 */
  wecomSkywalkingAddr?: string;
  /** SkyWalking 可选 header（Key: Value，鉴权版 OAP 用）；始终镜像当前环境档案 */
  wecomSkywalkingHeader?: string;
  /** OAP 时区的 UTC 偏移分钟数；undefined 跟随本机，0 表示 UTC；始终镜像当前环境档案 */
  wecomSkywalkingTimezoneOffsetMinutes?: number;
  /** 线上排障当前 SkyWalking 环境；默认 prod */
  wecomSkywalkingEnv?: WecomSkywalkingEnv;
  /** 测试 / 生产各存一套 OAP 三件套；扁平字段镜像当前 env */
  wecomSkywalkingProfiles?: WecomSkywalkingProfiles;
  /** 每日自动更新逆向文档：开关 */
  wecomAutoUpdateEnabled?: boolean;
  /** 每日自动更新时间（HH:MM），默认 23:00 */
  wecomAutoUpdateTime?: string;
  /** 跟踪的 release 分支名，默认 release */
  wecomReleaseBranch?: string;
  /** 企微群机器人 webhook（DPAPI enc:v1:… 密文或完整 URL/key） */
  wecomWebhookUrl?: string;
  /** 飞书自定义机器人 webhook（完整 URL，enc:v1:） */
  wecomWebhookFeishu?: string;
  /** 钉钉自定义机器人 webhook（完整 URL，enc:v1:） */
  wecomWebhookDingtalk?: string;
  /** 可选 5 段 unix cron；非空则覆盖每日 HH:MM */
  wecomDocgenCron?: string;
  /** 文档更新引擎：inherit（跟随「回答设置」的引擎，默认）| tianji | dsh */
  wecomDocgenEngine?: "inherit" | "tianji" | "dsh" | string;
  /** 文档更新（DSH 档）的模型；空 = 沿用「回答设置」的 DSH 模型 */
  wecomDocgenDshModel?: string;
  /** 文档更新（DSH 档）的思考强度；空 = 沿用「回答设置」的 DSH 思考强度 */
  wecomDocgenDshEffort?: string;
  /** 文档更新（天玑档）的模型（AIModelConfig.id）；空 = 跟随「场景模型 → 默认模型」 */
  wecomDocgenTianjiModel?: string;
  /** 文档更新（天玑档）的思考强度；空 = 模型默认 */
  wecomDocgenTianjiThinking?: string;
  /** 文档自动更新自己的工作区（绝对路径）；空 = 沿用「回答设置」的工作区（与问答隔离，互不影响） */
  wecomDocgenRepoPath?: string;
  /** 文档自动更新自己的文档目录（相对工作区，默认 doc）；空 = 沿用「回答设置」的文档目录 */
  wecomDocgenDocDir?: string;
  /** 文档自动更新回溯天数（0=不限制，默认 7，上限 30） */
  wecomDocgenLookbackDays?: number;
  /** 采集前先同步来源仓（fetch + 仅快进）；默认关 */
  wecomDocgenSyncSources?: boolean;
  /** 文档自动更新：变更来源子仓白名单（绝对路径）；空=仅文档目录所在仓 */
  wecomDocgenRepoAllowlist?: string[];
  /** 文档更新 system 提示词模板（占位符 {doc_dir}/{branch}/{commits}/{files}/{diff}）；空=内置默认 */
  wecomDocgenSystemPrompt?: string;
  /** 质量自检 system 提示词模板（占位符 {doc_dir}/{branch}/{files}/{summary}）；空=内置默认 */
  wecomDocgenQualityPrompt?: string;
  /** 注入更新提示词的技能名（项目 .ai-workbench/skills 或全局 harness 技能）；空=不注入 */
  wecomDocgenSkill?: string;
  /** 文档轮次是否启用 MCP 工具（默认关；无人值守，需显式开启并勾选服务） */
  wecomDocgenMcpEnabled?: boolean;
  /** 放开给文档轮次的 MCP 服务名（服务级白名单；未勾选的服务不会列工具） */
  wecomDocgenMcpServers?: string[];
  /** 文档轮次是否放开只读 git / LSP 工具（默认开；关掉回到旧的只读文件工具集） */
  wecomDocgenGitTools?: boolean;
  /** 预览模式：产物保留独立 worktree */
  wecomDocgenPreview?: boolean;
  /** 全量建档：忽略采集点，从当前 HEAD 建初始文档（一次性动作） */
  wecomDocgenFullInit?: boolean;
  /** 更新后再跑只读质量自检 */
  wecomDocgenQualityCheck?: boolean;
  /** 质量自检发现阻断项时停止提交与发布（默认开） */
  wecomDocgenQualityGate?: boolean;
  /** 轮询 origin/release 超前后自动跑 */
  wecomDocgenPollRelease?: boolean;
  /** 文档更新后自动 commit（默认开；关掉会导致下次因脏工作区跳过） */
  wecomAutoCommit?: boolean;
  /** commit 后 push 到远端（默认关） */
  wecomAutoPush?: boolean;
  /** 企微全局活动回合上限（默认 2，整数 1–32；不是 OAP HTTP 并发） */
  wecomMaxJobs?: number;
  /** 天玑 OpenAI 兼容端点（外部 OpenAI 兼容客户端接入用） */
  tianjiApiEnabled?: boolean;
  tianjiApiPort?: number;
  /** DPAPI enc:v1:… 密文；空 = 不鉴权 */
  tianjiApiKey?: string;
  tianjiApiPermission?: string;
  /** 空 = 用 currentGitRepo */
  tianjiApiRepoPath?: string;
}

/** Named AI Hub preset: role + optional temperature/model. */
export interface AiHubProfile {
  id: string;
  name: string;
  /** i18n key for built-in display names (aihub namespace). */
  nameKey?: string;
  /** Extra system guidance appended after the mode prompt. */
  systemRole?: string;
  temperature?: number;
  modelId?: string;
  builtin?: boolean;
}

/** Writes are always `'prompt'`; `'text'` only appears in old rows until loadSnippets migrates. */
export type SnippetKind = 'prompt' | 'text';

export interface Snippet {
  id: string;
  name: string;
  content: string;
  tags: string;
  /** JSON array of param names or comma-separated */
  params: string;
  useCount: number;
  favorite?: boolean;
  lastUsedAt?: string;
  createdAt: string;
  updatedAt: string;
  /** Always `'prompt'` after migration — reusable prompt template. */
  kind?: SnippetKind;
  /** Legacy import compatibility. Non-general values merge into tags on load. */
  scenario?: string;
}

export type WorkTaskStatus = 'open' | 'done';

/** Structured todo; `workDate` null = backlog. Tags are comma-separated like Snippet.tags. */
export interface WorkTask {
  id: string;
  title: string;
  notes: string;
  tags: string;
  status: WorkTaskStatus;
  workDate?: string | null;
  pinned: boolean;
  createdAt: string;
  updatedAt: string;
  doneAt?: string | null;
}

/** @deprecated Migrated to {@link WorkTask} backlog. */
export interface Draft {
  id: string;
  title: string;
  content: string;
  pinned: boolean;
  createdAt: string;
  updatedAt: string;
}

/** One row of the model's own checklist (the `update_plan` tool). */
export interface AiHubPlanStep {
  /** 后端按位置发的稳定 id（s1…s8）：模型每轮重发整张清单，前端靠它保持行身份。 */
  id?: string;
  title: string;
  status: 'pending' | 'in_progress' | 'done';
}

/**
 * 内容块协议（与 `aiHub/harness.ts` / Rust `agent_protocol::Block` 对齐）。
 * 存在 `AiHubTurn.blocks` 里，跨轮发给模型；UI 仍主要看 `content` / `steps`。
 */
export type AiHubBlock =
  | { kind: 'text'; text: string }
  | { kind: 'image'; mediaType: string; data: string }
  | { kind: 'tool_use'; id: string; name: string; input: unknown }
  | { kind: 'tool_result'; toolUseId: string; output: string; isError?: boolean };

/** Retry diagnostics from the model transport; optional for older saved conversations. */
export interface AiHubRetryInfo {
  kind: 'http' | 'connection' | 'fallback' | 'stream' | 'reasoning' | 'empty';
  model: string;
  nextModel?: string;
  status?: number;
  attempt?: number;
  maxRetries?: number;
  waitMs?: number;
  outputTokens?: number;
}

/** One Q&A exchange inside a ai-hub session. */
export interface AiHubTurn {
  role: 'user' | 'assistant';
  content: string;
  /** Copy and save keep the whole reply (polish, translate, summary, daily report). */
  keep?: 'whole';
  /** Tool steps from an agent turn. Not sent as the visible answer. */
  steps?: { tool: string; status: string; summary: string; arg?: string; detail?: string; retry?: AiHubRetryInfo }[];
  /**
   * 模型可见的内容块（含 tool_use / tool_result）。有则 `turnsToMessages` 透传；
   * 旧会话没有此字段时回退到纯文本 + steps 摘要。
   */
  blocks?: AiHubBlock[];
  /** The model's plan for this round, kept so the checklist survives a reload. */
  plan?: AiHubPlanStep[];
  /** The agent stopped at its round / action cap; the thread offers「继续」. */
  limited?: boolean;
  /** Wall-clock ms of the streamed round, kept so an exported session shows cost. */
  elapsedMs?: number;
  promptTokens?: number;
  completionTokens?: number;
  /** Folded notes for rounds that fell outside the verbatim window. */
  digest?: boolean;
  /** 这一轮带上的上下文字符数（system + 对话）。 */
  contextChars?: number;
  /** 估算的上下文预算占比 0..1。 */
  budgetRatio?: number;
  /** 有内容被压缩的轮数。 */
  trimmedRounds?: number;
  /** 上游 prompt cache 命中的输入 token。 */
  cacheHitTokens?: number;
  /** 这一轮改过文件时的快照令牌（= requestId），用来「撤销这次改动」。 */
  undoToken?: string;
  /**
   * 回答这一轮用的模型 id（同一会话可逐轮切换）。user 轮记下提问时所选模型，
   * assistant 轮记下真正回答的模型（主模型失败降级到 fallback 时即 fallback 的 id）。
   */
  modelId?: string;
  /** 回答模型的展示名，持久化后即便模型被删也能在气泡上标注「由 X 回答」。 */
  modelName?: string;
}

/** One file a turn can still undo (see `agent_undo.rs`). */
export interface AgentUndoFile {
  /** Absolute path as recorded by the turn. */
  path: string;
  /** How the turn touched it; decides what undo does. */
  kind: 'write' | 'create' | 'delete' | 'move';
  /** Destination of a `move` entry. */
  to: string;
  bytes: number;
}

/** A persisted ai-hub conversation (multi-turn). */
export interface AiHubSessionScope {
  root: string;
  focus: string[];
  track: 'code' | 'work';
}

export interface AiHubSession {
  id: string;
  /** Short label derived from the first question. */
  title: string;
  /** Legacy task snapshot (always "none" after prompt-optimize removal). */
  task: string;
  total: number;
  createdAt: string;
  updatedAt: string;
  scope?: AiHubSessionScope | null;
}

export interface AiHubContextInfo {
  covered: number;
  compacted: boolean;
  degraded?: boolean;
  estimatedTokens: number | null;
  inputBudget: number | null;
  /** Full provider request breakdown; absent in older persisted usage snapshots. */
  budget?: ModelBudget;
  totalInputTokens?: number;
  usageKind?: 'request' | 'compaction';
}

export interface AiHubTranscriptPage {
  turns: AiHubTurn[];
  start: number;
  total: number;
  revision: number;
  legacy: string;
  context: AiHubContextInfo;
}

/** A persisted JSON tool history record (input/output snapshot). */
export interface JsonToolHistoryItem {
  id: number;
  timestamp: number;
  input: string;
  output: string;
  path: string;
  ok: boolean;
  nodes: number;
  chars: number;
}

export interface GitRepoSummary {
  path: string;
  name: string;
  branch: string;
  dirtyCount: number;
  ahead: number;
  behind: number;
  hasUpstream: boolean;
  userName: string;
  userEmail: string;
  isGit: boolean;
  error?: string | null;
}

/**
 * One repo from the batched `git_summarize_repos` call: everything the repo
 * cards and the changelist need, gathered with two git subprocesses.
 * `status` is only filled when the caller asked for it (see gitCache modes).
 */
export interface RepoBatchItem extends GitRepoSummary {
  hasCommits: boolean;
  originUrl: string;
  status: GitStatusEntry[];
  /** merge | rebase | cherry-pick | revert while git is mid-operation. */
  operation?: GitOperation | null;
  /** Unmerged (conflicted) paths right now. */
  conflictCount?: number;
}

export type GitOperation = 'merge' | 'rebase' | 'cherry-pick' | 'revert';

export interface GitStatusEntry {
  path: string;
  indexStatus: string;
  workTreeStatus: string;
  /** `conflicted` = unmerged (UU/AA/DD/AU/UA/DU/UD); only the resolver stages it. */
  group: 'staged' | 'unstaged' | 'untracked' | 'conflicted' | string;
}

export interface GitMergeState {
  operation: GitOperation | null;
  conflicted: string[];
  /** MERGE_MSG without git's comment block. */
  message: string;
  oursLabel: string;
  theirsLabel: string;
}

export type MergeSegment =
  | { kind: 'same'; text: string }
  | { kind: 'conflict'; ours: string; base: string; theirs: string };

export interface GitConflictFile {
  kind: 'content' | 'deletedByThem' | 'deletedByUs' | 'deletedBoth';
  /** All versions are UTF-8 text; otherwise only whole-file choices are offered. */
  textual: boolean;
  ours: string | null;
  base: string | null;
  theirs: string | null;
  segments: MergeSegment[];
  oursLabel: string;
  theirsLabel: string;
}

export interface GlobalState {
  settings: AppSettings;
  git: {
    accounts: GitAccount[];
    repoConfigs: GitRepoConfig[];
    hostConfigs: GitHostConfig[];
  };
  recentProjects: RecentProject[];
  gitWorkspaces: GitWorkspace[];
  webPlugins: WebPlugin[];
  userScripts: UserScript[];
  scriptTemplates: ScriptTemplate[];
  hostProfiles: HostProfile[];
  cursorAccounts: CursorAccount[];
  aiModels: AIModelConfig[];
  cloudflaredProfiles: CloudflaredNamedProfile[];
  snippets: Snippet[];
  workTasks: WorkTask[];
  aiHubSessions: AiHubSession[];
  mcpServers: McpServer[];
}

/**
 * An MCP (Model Context Protocol) server the user configured. The agent starts it over
 * stdio per call (`cmd /c <command> <args>`) and exposes its tools as `mcp_<name>_<tool>`.
 */
export interface McpServer {
  id: string;
  /** Shown in tool names and step lines; keep it short and ASCII. */
  name: string;
  /** Program to run, e.g. `npx` or `D:\tools\mcp-fs.exe`. */
  command: string;
  /** Argument line as typed; quotes group arguments. */
  args: string;
  /** Disabled servers are not offered to the model at all. */
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}

/** An application discovered by scanning the system. */
export interface InstalledAppInfo {
  display_name: string;
  exe_path: string;
  publisher: string;
  version: string;
  icon?: string; // base64 PNG, optional
}

/** A desktop app window the workbench can host. Rust: `desktop_embed::DesktopWindowInfo`. */
export interface DesktopWindowInfo {
  /** Image name matched on, without the `.exe` suffix. */
  processName: string;
  pid: number;
  title: string;
  /** Win32 class of the adopted window; shown on hover so a wrong pick is visible. */
  class: string;
  /** True when the window is currently parented into the workbench window. */
  attached: boolean;
  /**
   * Diagnostic code when the adopted window shows nothing (empty when fine).
   * Backend verify: `gone` | `not-child` | `minimized` | `maximized` | `invisible` | `size`.
   * UI-only: `kill-failed` | `restore-failed`.
   */
  warning: string;
}

/**
 * Outcome of a relayout: `ok` moved, `reparented` the app had un-parented
 * itself and we took it back, `replaced` the old frame was destroyed and a
 * fresh window was adopted, `lost` nothing to show any more.
 */
export interface DesktopRelayoutResult {
  state: "ok" | "reparented" | "replaced" | "lost";
  title: string;
  class: string;
  warning: string;
}

/**
 * One top-level window seen for a process, hidden and owned ones included.
 * Rust: `desktop_embed::DesktopWindowCandidate`. Shown when adoption fails,
 * and listed in the window picker.
 */
export interface DesktopWindowCandidate {
  /** Image name of the owning process, without the `.exe` suffix. */
  processName: string;
  pid: number;
  /** Window handle as hex (`0x00010123`). */
  hwnd: string;
  /** Win32 window class, e.g. `SunAwtFrame` for JetBrains IDEs. */
  class: string;
  title: string;
  visible: boolean;
  /** Has an owner window (usually a dialog, sometimes a launcher helper). */
  owned: boolean;
  /** Window area in physical pixels; the largest is the main frame. */
  area: number;
  /** Window width in physical pixels, for the picker's "W × H" label. */
  width: number;
  height: number;
  /** This handle is the one the auto-pick would adopt; the picker badges it. */
  recommended: boolean;
  /** This handle is the window embedded right now. */
  current: boolean;
}

/**
 * A desktop app that is running right now and could be hosted here — one row
 * per process. Rust: `desktop_embed::DesktopRunningApp`. Powers the library's
 * "running now" list and the status dots in the app bar.
 */
export interface DesktopRunningApp {
  /** Image name, without the `.exe` suffix. */
  processName: string;
  pid: number;
  /** Representative window handle as hex. */
  hwnd: string;
  title: string;
  class: string;
  /** Absolute executable path, when Windows let us read it. */
  exePath: string | null;
  visible: boolean;
}

/** One process holding a queried port. Rust: `port_commands::PortListener` (camelCase). */
export interface PortListener {
  queriedPort: number;
  pid: number;
  proto: "TCP" | "UDP" | string;
  /** e.g. ["0.0.0.0", "[::]"] — a `[` prefix means IPv6. */
  localAddrs: string[];
  state: string;
  processName: string;
  exePath: string;
  /** "" | "system-pid" | "critical-process" — non-empty means the backend refuses to kill it. */
  protection: string;
}

export interface PortKillResult {
  port: number;
  killedPids: number[];
  failed: string[];
  stillListening: PortListener[];
  portReleased: boolean;
}

export interface HostProfile {
  id: string;
  name: string;
  content: string;
  createdAt: string;
  updatedAt: string;
}

export interface WebPlugin {
  id: string;
  name: string;
  url: string;
  addedAt: string;
  group: string;
  tags: string;
  order: number;
  lastOpenedAt: string;
  openCount: number;
  hotkey: string;
  isPreset: boolean;
}

export interface UserScript {
  id: string;
  name: string;
  description: string;
  matchPatterns: string[];  // 支持多个匹配模式
  code: string;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
  /** 从网址导入时记录的原始链接，本地手写的脚本为空 */
  sourceUrl?: string;
  /** 来自内置预设模板时的预设 id（如 nexus-batch），用于一键更新 */
  presetId?: string;
}

/** 用户自定义脚本模板（常用站点-脚本页「我的模板」），内置模板之外的补充 */
export interface ScriptTemplate {
  id: string;
  name: string;
  description: string;
  matchPatterns: string[];
  code: string;
  createdAt: string;
  updatedAt: string;
}

export interface CursorAccount {
  id: string;
  name: string;
  email: string;
  color: string;
  backupPath: string;
  profileDir?: string;
  profileInitialized?: boolean;
  gitUserName?: string;
  gitEmail?: string;
  /** Local memo only — not used for auto-login */
  password?: string;
  notes?: string;
  isLoggedIn: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface CloudflaredNamedProfile {
  id: string;
  name: string;
  hostname: string;
  localUrl: string;
  /** token | config — how to authenticate the named tunnel */
  authMode: "token" | "config";
  /** Required when authMode is token */
  token?: string;
  /** Required when authMode is config — path to config.yml */
  configPath?: string;
  createdAt: string;
  updatedAt: string;
}

export type AuthType = 'api' | 'token_plan';

/** Explicit provider metadata, bound to one endpoint and model; never contains credentials. */
export interface ModelCapabilityCache {
  provider: string;
  baseUrl: string;
  model: string;
  contextWindowTokens?: number;
  maxOutputTokens?: number;
}

/** Budget resolved by the backend for both previews and desktop requests. */
export interface ModelBudget {
  model: string;
  modelName: string;
  modelWindow: number;
  windowSource: 'manual' | 'provider' | 'catalog' | 'fallback';
  windowReference?: string;
  configuredLimit?: number;
  effectiveWindow: number;
  modelMaxOutputTokens?: number;
  outputSource: 'provider' | 'catalog' | 'unknown';
  outputReference?: string;
  outputMode: 'auto' | 'manual';
  requestedOutputTokens: number;
  outputReserve: number;
  schemaTokens: number;
  inputBudget: number;
  compactTrigger: number;
  thinkingBudget?: number;
  limitations: string[];
}

export interface AIModelConfig {
  id: string;
  name: string;
  provider:
    | 'openai'
    | 'anthropic'
    | 'deepseek'
    | 'ollama'
    | 'longcat'
    | 'agnes'
    | 'openrouter'
    | 'google'
    | 'groq'
    | 'mistral'
    | 'xai'
    | 'moonshot'
    | 'mimo'
    | 'zhipu'
    | 'qwen'
    | 'siliconflow'
    | 'together'
    | 'custom';
  apiKey: string;
  authType: AuthType;
  baseUrl: string;
  model: string;
  temperature: number;
  maxTokens: number;
  contextWindowTokens?: number;
  /** Missing means manual for configurations created before automatic output budgeting. */
  outputBudgetMode?: 'auto' | 'manual';
  capabilityCache?: ModelCapabilityCache;
  isDefault: boolean;
  createdAt: string;
  updatedAt: string;
  /** Last connection test, persisted so the verdict survives a restart. */
  lastTest?: AIModelTestResult | null;
  /** Accepts images: needed for the AI hub to operate the computer (完全权限). */
  vision?: boolean;
  /**
   * 模态来源：`auto` 用名称规则库推断（默认）、`text` / `vision` 为用户手动锁定。
   * `vision` 是运行时真值（后端只认它）；`visionMode` 决定它怎么来：
   * auto 时由 `resolveVision()` 根据 provider+model 现算，手动则直接采信。
   */
  visionMode?: 'auto' | 'text' | 'vision';
}

export interface AIModelTestResult {
  ok: boolean;
  /** ISO timestamp of the test. */
  at: string;
  /** Backend message: empty when it passed, otherwise the failure reason. */
  message: string;
}

export interface DshInstance {
  pid: number;
  port: number;
  auth_url?: string;
  waiting_for_login?: boolean;
  auth_patch_warning?: string;
}

export type RuntimeKind = "node" | "jdk" | "maven" | "python";

export interface RuntimeVersion {
  kind: string;
  version: string;
  path: string;
  binPath: string;
  source: string;
  active: boolean;
  custom: boolean;
  onMachinePath?: boolean;
}

export interface RuntimeSwitchPlan {
  needsElevation: boolean;
  reason?: string | null;
}

export interface RuntimeSwitchResult {
  message: string;
  version: string;
  verified: boolean;
  verifiedVersion?: string | null;
  elevated: boolean;
  /** Version list after the switch, so the page needn't rescan. */
  list?: RuntimeVersion[];
}

/** A runtime release that can be downloaded and installed by the app. */
export interface InstallableVersion {
  version: string;
  lts: boolean;
  installed: boolean;
}

/** 应用内升级：某个 release 的更新日志与安装包资产（后端 `update_fetch_release_info`）。 */
export interface ReleaseInfo {
  /** 实际取到的版本，可能与请求的不同（tag 命名不一致时）。 */
  version: string;
  notes: string | null;
  setupUrl: string | null;
  setupSize: number;
  msiUrl: string | null;
  htmlUrl: string;
  /** true = GitHub API 没答上来（多半是匿名配额 403），日志缺失但直链兜底拿到了安装包。 */
  degraded: boolean;
}

export interface DownloadedInstaller {
  path: string;
  size: number;
}

/**
 * `app:update_progress` 事件负载。与 runtime/dsh 的 `{stage, percent, message}` 刻意不同形：
 * 进度文案一律由前端按 stage + 字节数用 i18n 拼，后端不再下发中文字串（en-US 会漏中文）。
 */
export interface UpdateProgress {
  stage: string;
  percent: number;
  downloaded: number;
  /** 0 = 服务端没给 Content-Length，只能显示已下载字节数。 */
  total: number;
}

export interface CursorUpdateState {
  installDir: string;
  exePresent: boolean;
  stagingPresent: boolean;
  backupBytes: number;
  files: string[];
  stage: string;
  attempt: number;
  /** New build already in place, but the "update in progress" markers survived. */
  stuck: boolean;
  running: boolean;
  message: string;
}

export interface CursorCleanupResult {
  removedFiles: number;
  freedBytes: number;
  message: string;
}

export interface GlobalStore {
  getState: () => GlobalState;
  setState: (partial: Partial<GlobalState> | ((state: GlobalState) => GlobalState)) => void;
  subscribe: (listener: (state: GlobalState) => void) => () => void;
}

/** 企微 DSH 引擎：把托管的 acp profile 镜像 DSH 的 web 配置后的结果。 */
export type DshMirrorReport = {
  source: string;
  target: string;
  bundles: number;
  dropped: string[];
  patchEntries: number;
  linked: boolean;
  syncedAt: number;
  warning: string | null;
};

export type DshModelOption = {
  /** ACP 的不透明取值（`["provider","model"]` 的 JSON） */
  value: string;
  name: string;
  description: string | null;
};

export type DshModelGroup = {
  group: string;
  name: string;
  options: DshModelOption[];
};

/** DSH 引擎可用模型（ACP `configOptions` 的解析结果）。 */
export type DshModelCatalog = {
  current: string;
  groups: DshModelGroup[];
  effort: { current: string; options: DshModelOption[] } | null;
};

/** An isolated ACP configuration probe; acknowledgement is not a model-use observation. */
export type DshModelCapabilities = {
  model: string;
  name: string;
  status: "supported" | "unsupported" | "unknown";
  effort: { current: string; options: DshModelOption[] } | null;
  checkedAt: string;
};
