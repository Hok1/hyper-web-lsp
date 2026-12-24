# Windows x64 Web 索引审查与最小迁移提案

审查基线为 Web 19b2e58b69bc552e34a1e0e2bd2cd8fc22fd2bde，Cargo.toml:8–14 与 Cargo.lock:111–113 锁定 Core ac5c76afda7f66d0abe32e25f8e9d35a874f4aac。本文只记录 Web 侧证据。未审计其他仓的内部实现，待核实能力不能据此判定 Core 一定缺少某个 API。未修改 H1、SDK、feature 或运行行为。

## 现状与证据

1. CLI 的 index/query 从 src/main.rs:34,77–175 进入 load。规范化根，排除符号链接、隐藏目录、node_modules 等，先排序并批读普通输入，8,000,000 字节为源输入预算。声明文件按 needed_declarations 再读。default=[] 每次启动重新 put。带 persistent 也先读源并计算摘要，复用节省解析，未省下扫描和全部读取。存在 .d.ts 时 index 也禁用仅清单快路径。
2. src/storage.rs:19–55,64–161 已使用 Core index::Index::open、limit_bytes(PROJECT_BYTES)、snapshot、get、replace(rev, changes, Cancellation)，以 Replacement 和 Fact::Extension 写入。Web 选择根 URI owner、项目外 v3 缓存目录、文件清单、摘要和序列化策略。路径和内容经 DefaultHasher 比较，非稳定跨版本身份或完整性凭据。清单命中且 index_only 时不校验文件载荷。query 命中须校验 web、v1 键与值摘要，反序列化 File，同时保留当前文本。未命中重新解析。配置重新读取，.d.ts 走后续加载。旧路径消失时以空 facts 替换，并批量更新清单。打不开时走内存，写失败 active=false。写入使用新建取消令牌。未见此路径调用 Hosted 接口。
3. src/lib.rs:13–26,220–228,256–336,479 起的 Project 持有路径到 Arc<File> 与 Arc<str>，配置另存。File 有作用域、符号、词位置、导入导出、类型、实现线索和 HTTP 调用。Vue script 与模板表达式有专门处理。src/http.rs:86、src/adapter.rs:135–304 用文件事实生成查询结果和 UTF-16 范围。路由按文件和调用顺序过滤、计数、分页，动态方法或路径保留 Partial。持久化只写 Web 扩展，未见独立公共符号表、HTTP 索引或已解析关系边落盘。File 与 Hosted 声明不等价。
4. src/provider.rs:9–33,80–137,152–203,207–328 的 WebProvider 经 LanguageProvider::attach 绑定一个工作区、宿主与租约上限，重复挂接计数。query 使用 Delivery，routes_page 保留身份、状态、原因及游标。analyze 每次重新 list、按 session read、检查 revision 和取消，构造新 Project。同一会话且文本相同时可复用上次 File，单槽 Cache 只保留一个 (session, Project, Lease)。切换会话会丢失旧解析缓存。按文本长度 ×8 + 1024 估算每文件成本，非真实进程峰值。release 对匹配会话或最后工作区释放缓存，推进 generation 并调用 Handle::release。
5. src/provider/hosted.rs:244–303,341–519,609–804 的 HostedProvider::structure/relations 经 window 取走上述缓存，只取租约，重新 parse 当前文档。关系优先 tsconfig 和正向导入链，再查反向，最多处理 128 个其他文件读取尝试，另有结果前重读校验。按 ×16 + 4096 计费。排除 node_modules 与根外输入。跨文件经 cross、resolve_export、unique_method 判断。游标绑定查询、代次、文本、可见文件集合与已读快照。每页重建。当前结构、关系与普通分析存在重复解析，不能仅以短名或 File.implements 取代。
6. src/main.rs:272–329 的 stdio 在 initialize 时 load。didOpen/change 进入 stdio 草稿，didSave 有文本时 put 内存基线，didClose 清覆盖。未见逐次保存写 SQLite。src/adapter.rs:19–35,84–98 克隆 Project 后清空覆盖并重放本会话草稿，Arc 可共享，映射和 String 草稿仍有复制成本。Hosted 直接读取宿主会话快照，不能假设 read 返回持久基线。
7. 授权撤销目前依赖下一轮 list/read、版本及释放守卫。未见 Web 接收单独的依赖撤销事件。CLI 清单删除只适用于已完成的磁盘枚举。受限视图、读取失败或未挂载依赖均不能作为全局删除依据。普通查询和 Hosted 的依赖范围不同，不得用较宽缓存替较窄请求补全结果。

## 建议的最小迁移顺序，尚未实施

- 先保持 CLI 参数、统计及 default=[]、persistent 可选、原缓存回退。Web 可先将纯 File 编解码、配置解析和按授权集合解析绑定分离，继续通过现有 Extension、Replacement 读写私有分区。现有磁盘引擎已属 Core，无需再建第二个 SQLite。不能直接把当前整 URI 替换写到跨语言共享库，须先验证其他贡献不丢失。
- Core 确认后统一管理工作区快照、缓存位置、清单校准、变更批次、资源租约与回收。Desktop 最后只提供授权、会话、文件变更和调用生命周期。CLI 作为独立宿主提供等效输入。语言库负责提取、编码版本、解析与置信度。由 Core 持有文件级共享结果，按需取回，允许驱逐和重新解析。仅持久化已确认保存的工作区派生事实，禁止缓存原文、草稿及含草稿的关系到磁盘。旧 v3 仅可校验后重建，不自动删除。
- 文件级事实与跨文件绑定分离。先只复用未变的语法事实，再由 Web 在授权视图内解析。配置、包入口、路径别名、声明文件、重导出链和新增竞争目标都必须影响绑定。依赖追踪不完整时保守重算该工作区的绑定，保留可复用的文件事实。按需缓存 Hosted 声明及反向候选，逐条验证唯一目标、签名、版本与范围后才给 exact。保留有界读取和 Partial。避免同时常驻旧 Project、全量解码 File、全量 Hosted View 和持久化写入缓冲。

## 请求 Core 核实的最小能力与验收对

| 能力 | 正例 | 必须拒绝或降级的反例 |
|---|---|---|
| 工作区基线与会话覆盖分离，挂载授权代次 | A 的保存进入基线，B 自己的草稿仍覆盖 | A 未保存、撤销依赖、切根或关闭会话后不得从共享缓存找回旧内容 |
| 语言分区、版本化文件替换及一致快照 | 改名时旧 URI 移除与新贡献同批生效，其他语言保持 | 旧 revision、取消、枚举不完整、写失败不得发布半批或清空他人数据 |
| 文件内容版本、配置与正反向依赖失效 | 别名改指、barrel 改名或新增同名导出能使旧边失效 | 缺失或循环重导出不能精确跳转，无关缺依赖不能污染局部确定查询 |
| 按需取回、受租约约束的缓存与分页 | 同快照连续翻页及结构查询共享未变事实 | 超预算、撤权、代次或文档版本变化拒绝旧页，动态调用保留有效 Partial |
| 可选持久化及错误恢复 | 重启校验成功可跳过解析，默认模式纯内存 | 缓存损坏、格式变更、不可写时回退，清单命中不能证明载荷可用 |

以上是行为需求，待 Core 对照现有接口，优先复用已有能力。需用户确认分区替换语义、撤销与保存边界、旧缓存处理、配额与回收策略，再固定新 Core SHA。无需先改变 H1。

## 实测与回归计划

已有 Windows CI [检查](https://github.com/Hok1/hyper-web-lsp/actions/runs/51573469849) 和 [候选](https://github.com/Hok1/hyper-web-lsp/actions/runs/51573469995)，同一 Web SHA。单位为字节。

| 模式 | 测试 | 压缩包 | stripped CLI | 控制宿主 | 含 Web 宿主 | 链接增量 |
|---|---:|---:|---:|---:|---:|---:|
| default | 57 | 691240 | 4606464 | 212480 | 4555264 | 4342784 |
| persistent | 58 | 1226820 | 5798400 | 1366528 | 5681664 | 4315136 |

两版都验证 CLI、HTTP 和 Vue stdio。持久化版额外验证重启复用。控制宿主的依赖不同，增量不可单独比较。以上不代表内存、Desktop 包体、迁移后速度或新架构准确率。本轮仅审计，没有新构建、迁移、发布或新增测量。

下一轮按公开入口先写单个失败例，再最小实施。沿用 tests/persistent.rs 的两次 index、改一删一和 query，补改名、损坏载荷及不可写回退。tests/g0.rs、query_coverage.rs、hosted_imports.rs、hosted.rs 覆盖公开导航和关系，新增 TS/JS/Vue 中别名改指、重导出撤销、同名新增、A/B 交替草稿、关闭回退与重启不泄漏。tests/routes_page.rs 保留 200+51、第 201/251、动态 Partial、取消和重放拒绝，新增翻页间撤权和删除。通过 tests/process.rs 复核 stdio 保存关闭。前后对照精确目标 URI、UTF-16 范围、候选、错跳、漏查及 Partial 原因。采集读文件数、解析次数、命中与驱逐、冷启动及重启耗时、单文件保存至可查、查询 P95、峰值私有工作集与释放后残留。单文件保存与 CLI 全盘校准分别记录。
