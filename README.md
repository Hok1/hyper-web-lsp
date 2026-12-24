# hyper-web-lsp

Rust 编写的离线 Web 导航原型，提供 `hyper_web_lsp` 库与 `hyper-web-lsp` 命令。当前版本 0.1.0，未发布。输入仅限可信宿主提供的快照，或用户明确指定的本地工程根。分析不启动项目脚本、包管理器或网络请求。

## 构建与运行

需要支持 Rust 2024 的近期稳定工具链和本机 C/C++ 编译工具，Windows 使用 MSVC。开发机首次构建可先执行 `cargo fetch --locked` 缓存锁定依赖。以下命令在仓库根目录执行。

```sh
cargo build --release --locked --offline --lib
cargo build --release --locked --offline --bin hyper-web-lsp
cargo run --release --locked --offline -- --version
cargo run --release --locked --offline -- index --root examples/users --json
cargo run --release --locked --offline -- query --root examples/users --request examples/request.json --json
cargo run --release --locked --offline -- --stdio
```

最后一条启动使用 Content-Length 帧的 JSON-RPC 服务，等待客户端输入。stdio 只声明定义和全文同步，支持打开、全文修改、携带文本的保存、关闭、shutdown 与 exit。初始化时用本地目录的 file URI 作为 rootUri。只返回完整且 exact 的定义。CLI 每次重新建索引，index 输出文件数和耗时，不产生磁盘缓存。日志与协议输出分离。

## 最小例子

[Users.vue](examples/users/src/Users.vue) 第 0 行第 27 个 UTF-16 码元位于事件名 `list` 内。经过 [tsconfig](examples/users/tsconfig.json) 的别名解析，目标是 [user.ts](examples/users/src/api/user.ts) 第 0 行 [16,20)。[请求](examples/request.json) 返回 GET /system/user/list，方向 call，原文位于第 1 行 [16,33)。下列测试分别演示库和进程调用，包括生成当前平台的绝对文档 URI。

```sh
cargo test --offline --locked --test web vue_event
cargo test --offline --locked --test process cli_h1_document
cargo test --offline --locked --test process stdio_vue
```

库调用使用 `Project::default()` 的虚拟根 file:///fixture/ 或 `Project::at` 的目录 URL。由调用者提供已授权、根内、使用正斜杠的相对路径。通过 put 输入快照、bind 绑定工作区及 revision、open/close 管理会话文本，最后调用 query。每个根独立创建 Project，不能用 bind 在根间迁移。CLI 单次调用只回显请求身份，不能证明外部 revision 有效。接入 Core 前，宿主仍需核对权限和提交时版本。

## 能力与限制

| 范围 | 当前实现 | 限制 |
|---|---|---|
| TS、JS、TSX、JSX | Tree-sitter 逐文件解析，具名和默认导入、相对路径、paths、重导出、循环保护 | 基础标识符绑定，缺少完整词法作用域、泛型、重载、CommonJS 和对象成员推断。复杂同名遮蔽可能误跳 |
| Workspace | npm/yarn workspaces 数组及 packages 字段，简单 pnpm 列表，根包入口、显式类型导入 | 仅简单末尾通配符、根配置及部分 exports。CLI 只读直接需要的本地声明，未覆盖传递声明、包子路径、继承配置、复杂 YAML 或 PnP |
| Vue 与 React | script/setup、methods、模板指令与插值、PascalCase 标签、JSX 标识符、静态 path/component 候选 | 模板提取是启发式的，复杂嵌套、作用域插槽、宏、异步组件和动态路由可能漏查。前端路由不混入 HTTP |
| H1 预览 | definition、hover、documentSymbol、workspaceSymbol、显式 typeDefinition、implementation、references、routes | 显式 implements 和静态引用标为 partial。歧义降级为 inferred。解析错误可能使整个查询 partial。未实现完整类型检查、补全或重构 |
| HTTP | fetch、axios 常见方法、request 配置对象、简单拼接和字面量模板 | 保留共享夹具的原文查询串，查询过滤忽略查询串和片段。未知方法 ANY，动态路径降级。未跟踪客户端实例、跨文件常量或任意封装。匹配后端由 Desktop 负责 |
| 资源 | 跳过隐藏项、dist、build、target、node_modules 和符号链接，检查规范路径。CLI 单文件上限 1 MB，读取总量 8 MB | 字节上限不能替代内存租约。根扫描同步，无后台监听、持久缓存、增量校准或并发取消。暂勿用于不可信可并发改写的根目录 |

## 契约与验证

本仓使用 [H1 文档快照](docs/CORE_REVISION)，适配代码集中在 [adapter.rs](src/adapter.rs)。等待 Core G0 的签名、版本与精确 SHA 后再绑定 create_provider 和正式传输层。当前 JSON 接口仅供本仓开发，禁止当作稳定跨仓 ABI。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
```

在 Windows x64 上先构建 release，再运行 `pwsh -NoProfile -File scripts/measure.ps1`。脚本在 target 下生成一次性样本，报告写入 target/measurements.json。详见[交接回执](docs/README.md)、[验收要求](docs/acceptance.md)、[第三方依赖](THIRD_PARTY.md)及 [MIT 许可](LICENSE)。
