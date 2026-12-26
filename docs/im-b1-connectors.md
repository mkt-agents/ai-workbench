# IM 工业材 B1 联调与生产补偿

在「能力中心 → 能力资源」导入目录技能包并登记相应连接器，再在 IM 方案绑定技能包版本和连接器。操作员使用所属机器人准入配置中的平台用户 ID。测试提交和生产发送需要可执行操作的方案。连接器检查会验证本机配置，实际数据和隔离状态在执行时由证据服务核验。

先用素材链接验收隔离联调，保持「正式发送」关闭以验收生产补偿预览。能力中心默认折叠「服务鉴权」「附件上传」和「正式发送设置」。服务要求鉴权时再填写对应凭据。使用素材链接时，「附件上传」整组可以留空。IM 私聊指令由 Workbench 宿主执行，无需登记 Python 或勾选脚本入口。证据服务地址由业务服务维护方提供，接口约定见下文。

| 用途 | 基本配置（另填连接器名称） | 私聊指令 |
| --- | --- | --- |
| 隔离联调 | 本机或远程测试 Assistant 根地址、测试证据服务地址、获准素材主机名、操作员 ID | `B1联调 工业材 图片 <素材HTTPS链接>` |
| 生产补偿预览 | 完整的 Report HTTPS 回调地址、生产证据服务地址、操作员 ID | `补偿预览 <原消息号>` |

表中的基本配置需要填齐。Report 地址用于绑定预览中的生产目标，关闭正式发送时也需要填写。操作员 ID 填机器人准入配置里的平台用户 ID。

## 隔离联调

B1 隔离联调用授权素材在隔离测试环境重跑识别，采集 OCR、NLP 和回调证据。交接包提供流程、脚本和参考资料。部署时在能力中心登记测试 Assistant、素材主机、证据服务和操作员名单，使用附件时还需配置测试 Platform。

- `b1-test` 的 `addr` 可填本机根地址（例如 `http://127.0.0.1:8080`）或远程测试 Assistant 的 HTTP(S) 根地址。裸域名按 HTTPS 处理。Workbench 自动追加 `/api/steel/ai/recognize`。
- `resourceHost` 填已授权素材的 HTTPS 主机。`evidenceUrl` 填部署核验和只读采集服务的地址。`header` 是可选的证据服务 Authorization 值。无凭据的本机夹具可使用回环 HTTP。
- 本机回环地址使用 Workbench 的临时回调监听，最终回调服务须能访问本机。远程 Assistant 需要可接收回调的非回环 HTTPS 证据服务。Workbench 通过该服务取得本轮回调地址，并在查询状态时读取回调证据。
- 在私聊发送 `B1联调 <工业材|建材> <图片|文件> <HTTPS素材URL>` 表示授权用该地址测试。工作台登记请求号、核验服务隔离并确认回调地址，再通过 Assistant 提交。
- 配置测试 Platform 后，可在同一条私聊消息中附上单份文件，并发送 `B1联调 <工业材|建材> 上传附件`。`uploadAddr` 填站点根 HTTPS 地址，`uploadHeader` 填专用 Bearer 凭据，`uploadTenant` 可选。无凭据的回环 HTTP 可用于夹具。附件命令仅在平台提供同条消息文本和媒体时可用。工作台核验隔离出口和上传目标，上传后仅接受配置的 HTTPS 素材主机。附件最大 12 MB，支持 PNG、JPEG、WEBP、Excel、PDF 和 Word。
- 同一方案可绑定多个 B1 隔离联调连接器。多项绑定时，从方案页或机器人回复复制标识，在素材 URL 或上传附件指令的末尾加 `--connector <标识>`。标识由资源 ID 生成，修改显示名称后仍可使用。只有一个绑定时可省略。
- 通过 `B1联调状态 <请求号>` 查询原连接器的受理、回调、OCR/NLP 刷新和原件核对。绑定或授权变化导致无法查询时，机器人会提示原因。用 `停止` 关闭本机等待和回调监听。Assistant 已受理的任务由其继续处理。提交超时或结果不明时按原请求号核实。
- 如果工作台在提交期间退出，重启后用原请求号核查。证据服务确认该请求已进入有效终态后，工作台才解除该素材的提交占位。

## 生产补偿

- 在方案中绑定当前版本的 `steel-b1-prod-compensation` 及交接包声明的 `pmys-skywalking-logs`、`steel-b1-e2e-test` 技能依赖，并绑定一个生产补偿连接器。
- `b1-production` 的 `addr` 填 Report 的完整非回环 HTTPS URL。支持 `/nlp/B1/steel/callback` 和交接包记录的 `/pmys.saas.report.service/nlp/B1/steel/callback` 路径。`evidenceUrl` 填独立的非回环 HTTPS 证据服务。两个地址使用各自的 Authorization 凭据，`header` 用于证据服务，`reportHeader` 用于 Report。
- 启用发送前，在指定的生产 Workbench 配置两个地址及操作员名单，并验收只读查证、预览和送达。这台实例的 SQLite 保留发送占位，迁移或恢复数据库时保留该送达历史。
- 在机器人私聊发送 `补偿预览 <原消息号>`。预览成功交给通道后，确认语可使用五分钟。由同一操作者在同一机器人私聊的下一条独立纯文本消息中原样回复。其他下一条消息会作废预览，也可发送 `撤回` 主动作废。
- 发送前重新核验查重、在途任务、更新范围、证据版本和报文指纹。SQLite 持久化占位后提交一次。连接中断或结果不明时用 `补偿核查 <原消息号>` 查看 Report 受理、定价写入和推送证据。
- 证据服务提供该单已经核实的原报文、获准隔离复测结果和人工金标。涉及原件外发的复测需在业务侧逐单授权并采集证据。工作台生产补偿阶段只读取证据并在确认后发送构建的 Report 报文。

## 证据服务接口

服务接受 POST JSON。应限制证据来源及读权限，并在输出中保留与请求绑定的身份。时间使用 UTC Unix 毫秒，带 `checkedAtMs` 的结果须在两分钟内生成。下表字段按 camelCase 传输。

| operation | 请求字段 | 响应字段 |
| --- | --- | --- |
| `testPreflight` | `requestId`、完整 `assistantEndpoint`、`resourceHost` | 原样返回上述字段及 `checkedAtMs`。服务以实际部署核验 `isolatedSplitter`、`isolatedNlp`、`productionEgressBlocked`、`sharedQueueDisabled`、`assistantForceRefresh`，全部为布尔 `true` 才可提交。 |
| `testStatus` | `requestId` | `requestId`、`checkedAtMs`、`parentStatus`、`terminal`。可提供布尔 `ocrFresh` 和 `nlpFresh`，以及 `callbackSha256`、`expectedRows`、`matchedRows`。回调 SHA256 对排序键名的紧凑 UTF-8 JSON 计算。 |
| `lookup` | `messageId`，确认复查另带 `requestId` | `checkedAtMs`、`evidenceRevision`、`deploymentRevision`、`sourceSha256`、`target`、`taskId`、`supplier`、`updateScope`、`sourceRowCount`、`excludedRowCount`。以下布尔值全为真才可预览与发送：`originalReportSkipped`、`noPriorWrite`、`noInFlight`、`noNewerQuote`、`complete`。另带下文的 `original`、`retest` 和 `gold`。 |
| `verify` | `messageId`、已知时传 `requestId` | `messageId`、`requestId`。可提供布尔 `reportAccepted`、`txMsgDelivered`、`matched` 和 `fieldsMatched`，以及整数 `written`、`failed`、`uniqueProducts` 和 `pushed`。缺项显示待核实。 |

生产 `original` 保留原始 `nlpMsgDTO` 和 `recognitionMeta`，`skuList` 为空数组。`retest` 包含原 `msgId`、原 `requestId`、成功的 `recognitionMeta` 和完整 `skuList`。`gold` 为人工核实的各有效行，含 `productLine`、`material`、`specification`、`price`、`factory`、`warehouse` 和 `remark`。复查可刷新 `checkedAtMs`，其他证据及实际报文须与预览完全相同。

远程联调的 `testPreflight` 请求附带 `remoteCallback: true`。证据服务核验隔离条件后为该请求登记专用回调，并返回 `callbackUrl`。它使用与 `evidenceUrl` 相同的 HTTPS 源，路径为 `/b1-test/callback/<随机令牌>/<requestId>`。令牌至少 32 字符，使用字母、数字、下划线和连字符，以字母或数字开头。证据服务从回调中校验令牌、请求号及报文身份，处理重复回调，并按请求号通过 `testStatus` 返回证据。仅在收到归属本单且无冲突的回调时返回 `callbackSha256` 和核对行数。Workbench 未取得符合要求的回调地址时会提示未提交。

附件流程还会向 `testPreflight` 提交完整 `uploadEndpoint`。服务原样返回该地址，并通过 `isolatedUpload: true` 声明确认测试素材上传目标。工作台使用 `/admin-api/infra/file/upload` 提交 multipart 表单，通过 `path` 字段设置测试存储目录，并通过 `file` 字段提交单个文件。Platform 应返回数字 `code: 0` 及包含素材 URL 的字符串 `data`。

工作台保存发送状态和联调摘要。部署另行提供日志、OCR、NLP 和人工原件核对数据及原始证据归档服务。上线前使用模拟服务后依次验收企微和个人微信，再启用指定主机的正式发送。
