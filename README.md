# hyper-web-lsp

Windows x64 离线 Web 导航 Rust SDK。由宿主提供授权快照、会话与 Core Runtime。

## 构建与验证

需要支持 Rust 2024 的近期稳定工具链和本机 C/C++ 编译工具，Windows 使用 MSVC。开发机首次构建可先执行 `cargo fetch --locked` 缓存锁定依赖。以下命令在仓库根目录执行。

```sh
cargo build --release --locked --offline --lib
```

**兼容性变更**：已主动移除独立 CLI、单次命令、stdio 服务及其缓存目录适配器。依赖旧进程的使用方须迁移到下方嵌入式 SDK。仓库不再生成或发布独立可执行包。

## 最小例子

[Users.vue](examples/users/src/Users.vue) 第 0 行第 27 个 UTF-16 码元位于事件名 list 内。经过 [tsconfig](examples/users/tsconfig.json) 的别名解析，目标为 [user.ts](examples/users/src/api/user.ts) 第 0 行 [16,20)。

```sh
cargo test --offline --locked --test web vue_event
cargo test --offline --locked --test g0 --test g2 --test ruoyi
```

库调用使用 `Project::default()` 的虚拟根 file:///fixture/ 或 `Project::at` 的目录 URL。由调用者提供已授权、根内、使用正斜杠的相对路径。通过 put 输入快照、bind 绑定工作区及 revision、open/close 管理会话文本，最后调用 query。每个根独立创建 Project，不能用 bind 在根间迁移。嵌入场景使用下面的 Core Provider。

## 能力与限制

| 范围 | 当前实现 | 限制 |
|---|---|---|
| TS、JS、TSX、JSX | Tree-sitter 逐文件解析，具名和默认导入、相对路径、paths、重导出、循环保护 | 基础标识符绑定，缺少完整词法作用域、泛型、重载、CommonJS 和对象成员推断。复杂同名遮蔽可能误跳 |
| Workspace | npm/yarn workspaces 数组及 packages 字段，简单 pnpm 列表，根包入口、显式类型导入 | 仅简单末尾通配符、根配置及部分 exports。按需读取直接依赖的本地声明，未覆盖传递声明、包子路径、继承配置、复杂 YAML 或 PnP |
| Vue 与 React | script/setup、methods、模板指令与插值、PascalCase 标签、JSX 标识符、静态 path/component 候选 | 模板提取是启发式的，复杂嵌套、作用域插槽、宏、异步组件和动态路由可能漏查。前端路由不混入 HTTP |
| H1 预览 | definition、hover、documentSymbol、workspaceSymbol、显式 typeDefinition、implementation、references、routes | 显式 implements 和静态引用标为 partial。歧义降级为 inferred。定义按实际访问链判断完整性，工作区枚举仍考虑全局解析缺口。未实现完整类型检查、补全或重构 |
| HTTP | fetch、axios 常见方法、request 配置对象、简单拼接和字面量模板 | 保留共享夹具的原文查询串，查询过滤忽略查询串和片段。未知方法 ANY，动态路径降级。未跟踪客户端实例、跨文件常量或任意封装。匹配后端由 Desktop 负责 |
| 资源 | 宿主负责授权、文件清单和生命周期，Core 管理事实、持久化及租约 | 未能证明完整覆盖时保持 Partial 或完整回退 |

## 契约与验证

[RuoYi SDK 复核表和 HTTP 双向夹具](docs/g2/README.md)包含 23 个真实导航位置、2 个未挂载依赖负例及 17 对静态路由。

已固定 [Core editor.v1 read-through](docs/CORE_REVISION) 的 `855a7ba1745aaf7f5a92cde8c2e2c03a709a0fff`，default-features=false。H1 仍为草案。跨文件关系与升级前实测见 [候选回执](docs/relations-candidate.md)。共享 Runtime 和部署说明见 [持久化回执](docs/persisted-web.md)。

### 嵌入式接入

Windows x64 持久化宿主可在同一 Runtime 中通过 `session.view(web.spec(), uri)` 获取已授权的保存快照，每批 1 至 32 个，调用 `session.facts_batch(&views, &cancel)`。只在整批成功后计入索引进度。草稿不参与批量持久化。WebProvider 查询直接复用这些 Core 事实，无需额外索引。默认内存模式继续按需提取。参见 [批量重开测试](tests/shared_web.rs) 中的 `saved_batch_feeds_provider_after_release_and_reopen`。

分批处理时，使用共享 Runtime 的宿主在批次开始前记录会话 revision。查询结束并放下源码引用后，可调用 `rt.release_saved(&session, revision, &[uri], &cancel)`。成功后才能释放对应的外部源码租约。返回值是移除的 UTF-8 字节数。释放会推进所有会话的 revision，旧快照和游标应丢弃。忙碌、过期、取消或无权时整批拒绝。

再次查询前须重新确认授权并通过 `Change::Saved` 提供当前文本。默认内存模式重新解析。持久化模式可复用相同摘要的已保存事实，文本变化时重新提取。真实删除仍走删除事件。见 [Web Provider 两种配置的回归测试](tests/shared_web.rs) 中的 `released_batch_requires_fresh_authorization`。

可选的 [HostedProvider 结构与关系](docs/hosted.md) 使用同一个 WebProvider，不改变 H1 或 HTTP 分页。

[真实宿主接口用例](tests/g0.rs) 和 [可运行的保存示例](examples/core_save.rs) 使用 Core 的 HostServices、LanguageProvider、Request、Delivery、Cancellation 和 Route。每个授权根创建一个 provider，传入 `create_provider(host, json!({"rootUri":"file:///fixture/"}))`，目录 URI 必须以斜杠结束。随后 attach 绑定工作区和字节租约，apply 交给宿主处理，使用 collect 查询，关闭时 release。实例只缓存一个会话，同一会话复查文件内容后复用语法结果。宿主仍须控制权限、变更来源及租约。Core 的 Page 只能承载导航 Item，独立的 routes 方法超过一页时报告 Partial，Desktop 应使用 [routes_page](docs/g2/README.md#desktop-hosted-http-分页) 读取全部 Core Route。hover 暂仅本地 JSON 可用。

```sh
cargo run --example core_save --release --locked --offline
cargo test --test g0 --locked --offline
```

### 可选持久索引

Windows x64 下由宿主选择工程外的私有目录并通过 Core Runtime::open_cached 管理持久化。persistent 特性启用 Core SQLite，默认特性为空。

```sh
cargo build --lib --release --features persistent --locked --offline
cargo test --workspace --features persistent --locked --offline
```

重启后先由宿主重新授权并校准输入，再按摘要复用保存态事实。草稿隔离在会话内。参见 [共享运行时测试](tests/shared_web.rs)。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
```

[SDK 交接](docs/README.md) · [验收要求](docs/acceptance.md) · [第三方依赖](THIRD_PARTY.md) · [MIT 许可](LICENSE)


### editor.v1 局部脚本能力

使用 Core Editor::new 并传入已 attach 的 WebProvider。宿主按会话维持绑定，编辑前调用 revalidate 和 apply_edits。Web 不写文件。通过 cargo test --locked --offline --test editor 复核。

当前范围包括脚本顶层声明前缀补全、简单直调函数的签名及参数位置、顶层多余分号提示与删除、变量声明等号两侧均无空白时的内置空格规则。选区外不修改，原文坐标按 UTF-16 计算。返回 Partial 标明有限覆盖。直接调用支持唯一命名导入、路径别名及重导出的签名与悬停。项目和受影响文件诊断分页返回脚本语法问题、TS/TSX 与 Vue 类型脚本内显式基础类型与字面量初始化值、同步非生成器函数直接返回的字面量之间的冲突，以及冗余分号。只有冗余分号提供局部修复。Vue 静态模板表达式与脚本支持显式接口和可证明返回类型的工厂成员补全。简单循环与插槽绑定只在对应标签内遮蔽脚本声明。单个 setup 脚本中，显式导入且经唯一授权工作区 vue 包的 .d.ts 验证的 reactive<State> 与 toRefs 支持本地接口字段的模板解包补全。自动导入只接受授权根的 auto-imports.d.ts 中 export {} 和单一 declare global 块，每行一个指向 Vue 的 typeof import 类型声明，仍需唯一可验证的 Vue 类型入口。声明只在当前快照内使用。无证据的自动导入、默认值解构和无法验证的 Vue 来源保留 Partial。工厂直接返回无约束的类型参数时，按调用模块的显式具名类型实参求解。联合类型、同名包歧义和不能证明的绑定保留 Partial。内置格式化读取最近的 JSON .prettierrc、.prettierrc.json 或 package.json 中的 prettier 配置。支持块缩进、简单引号、部分分号与尾逗号、箭头参数括号及换行规则。显式 bracketSpacing 控制单行非空对象、对象解构、具名导入和导出的大括号内侧空格，跳过直接含注释的列表。显式 printWidth 支持行末简单调用的多参数折行和单行命名导入折行（包括 type 与 as 别名），保留含注释和复杂表达式的参数列表。未实现完整类型检查、通用折行或外部插件。

### C2 授权清单

宿主在同一 Runtime 安装一次 WebAnalysis，批量索引仍用 facts_batch 与 release_saved。同步完成后调用 `web.provider_with_files(session, files)?`，再用 attach 得到查询句柄。该入口内部绑定 session.handle_with_files，导航、结构、编辑和 HTTP 读取同一分析版本的 file_facts。非驻留查询不写回常驻源码。每次读取仍需宿主验证授权和正文。revision、授权或清单变化后重新绑定。按规范 URI 排序且唯一。has_manifest 为真时即使首项前遍历失败也会丢弃整页，禁止退回驻留列表。旧宿主仍可用 create_provider 直接解析，requireManifest 仅作为兼容的额外约束。

Windows persistent 探针支持 `-Modes manifest-cached`，需将 WEB_PROBE_CACHE 指向工作区外的专用空目录。首轮逐文件未命中包含 SQLite 提交成本，后续进程重开同目录。无持久化的非驻留查询可能重复提取。

清单 HTTP 查询按文件处理，仅收集当前页。即使已满页仍检查后续动态调用与语法缺口。清单模式不会缓存第二份项目，翻页需再次遍历。正文超出 attach 预留时向宿主申请额外租约，不按文件长度倍数跳过模块。WebAnalysis::install 的 working_bytes 预留解析器临时空间，语法树生成后根据节点数另行预留投影空间。完整事实经 install_elastic 流式编码，由 Core 计入共享预算。批量写入仍需容纳批内全部记录，单条记录必须符合共享预算和数据库配额。查询遇到预算不足时仅尝试在已授权快照临时重算，临时结果不持久化，预算仍不足则返回 BudgetExceeded。显式租约不能代表解析器内部或进程实际峰值。普通导航仍需要项目语义工作集，反向关系仍需保存候选模块，租约不足时尚未实现分批重试。


### W1 / W2 验证边界

| 范围 | 已覆盖的公开入口 | 未覆盖或需另测 |
| --- | --- | --- |
| W1 文件和导航 | H1 授权清单、会话草稿、定义、路由分页、Hosted 声明和静态关系 | 动态分派、未授权依赖、任意构建插件不作精确解析。桌面全树峰值需集成测量 |
| W1 事实生命周期 | Core 共享事实、释放保存输入、持久化重开、增量和失败回滚 | 事实版本变化首次重算。显式租约不代表进程峰值 |
| W2 补全和签名 | 显式接口、简单泛型返回、已验证 Vue 绑定、模块函数中直接调用及链式调用接收对象的导入悬停和签名 | 复杂泛型约束、条件类型、任意模板表达式和隐式自动导入 |
| W2 诊断和修复 | 文件、受影响文件和项目分页。语法、基础类型字面量、可证明的导入调用、冗余分号修复 | 回调和块内调用、重载选择、跨函数数据流和完整 TS 检查。类型冲突不自动改写 |
| W2 格式化 | 静态 JSON 规则、脚本选区与全文件、部分换行和折行 | 完整模板排版、通用表达式折行、可执行配置与插件 |

诊断返回 Partial。模块顶层直接调用以及经过作用域检查的模块函数内直接调用（含 await、return 和链式调用的接收对象），仅在单脚本、值导入及重导出唯一、普通必填形参与实参等长、实参全部是可分类字面量时，检查基础类型参数冲突。跨文件调用的签名只在当前授权快照内求解，调用方事实不持久化依赖结论。

[若依用户列表跨入口验收](docs/g2/ruoyi-provider-flow.md)覆盖两个会话的定义、悬停、参数提示、路由与草稿关闭。

[Windows G2 全量路由验收](docs/g2/full-routes.md)提供独立进程的六模式逐项检查，区分四文件 CI 样本和 166 文件混合快照。

### Vite 静态别名

根目录缺少 tsconfig.json 时，Web 可从授权的 vite.config.js 提取静态 @ 映射。仅识别从 vite 导入的 defineConfig，配置须为直接对象或具有单一顶层返回的箭头函数。resolve.alias 中的 @ 必须经从 path 或 node:path 默认导入的 path.resolve(__dirname, './目录') 指向根内目录。只在已授权候选唯一时解析。动态键、展开、冲突、未挂载配置和歧义保留 Partial。不会运行插件、加载环境变量或执行配置。其他配置入口、运行时插件改写与完整 Vite 解析不在本规则覆盖内。

Windows CI 的 g2-windows-probe 短期产物包含同次运行验证过的 Debug 探针。使用前核对工作流提交、归档摘要和 Record Windows probe identity 步骤中的可执行文件 SHA-256，运行方式见[完整快照清单](docs/g2/full-routes.md)。

### Windows 工作区符号

启用 Web 的 `persistent` 特性，使用相同 Core 的 SQLite Runtime、`WebAnalysis::install` 和 `provider_with_files`。宿主须提供连续有效的 `trusted_epoch` 与逐文件 `authorized_digest`。先按新分析配置 `symbols-nav-v1` 校准保存文件。旧行、未覆盖的声明依赖、草稿和未知成员不能证明就绪时保留原查询。Web 不创建另一份数据库。

首次 workspaceSymbol 查询校验整份覆盖，后续换词在同一授权绑定内通过 Core 取声明段。结果按解码相对路径和文件内声明次序分页，非匹配文件的语法缺口仍会产生 Partial。单字符同样由 Core 匹配完整小写名称，空查询读取所有非空声明段和缺口。丢失绑定后从第一页重试。探针使用若依公开切片和合成文件，计时与租约均不能替代 Desktop UI 和进程树测量。

定义、引用和实现共用该覆盖证明及按预算保留的模块路径清单。引用通过单文件词与导入、导出原名查候选，沿改名继续查找。实现筛选显式 implements。最终均由原 H1 绑定器验证，模块缺失、歧义及语法缺口保留原有状态。模块解析用完整授权路径确定优先级，只有语义验证需要的依赖才加载。包含 .d.ts 的导航保留原声明分析路径。首次覆盖校验仍遍历清单，失效后重新校准。此处不改变 Hosted 关系查询。
