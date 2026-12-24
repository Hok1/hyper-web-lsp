# Web G0 / G2 正确性交接

本轮验收代码和样本均来自 Web `55f93429db62cb94382fbd35b1f1978a72d3d0bc`。Core 0.1.0 固定 `c3364269ae39f4f2d31e91491e23af947de7364d`，default-features=false。Web 0.1.0 默认 features 为空，persistent 开启 hyper-lsp-core/sqlite 和 serde。Cargo.lock 未变化，Windows 文件 SHA256 为 `67329EF016BA0B8C939D8018D3F16110C3B74BFAF36D4886A6790D6B63591893`。公共契约与共享夹具未变。解析记录新增块作用域，Web index_version 调为 2，独立缓存目录换为 v3，旧目录不复用。

## 查询完整性

[Core 断言辅助文件](../../tests/support/query_coverage.rs) 来自 Core 本地提交 `740f21c8e65d81310aac758b73d1615c6624bce6`，Git blob `0c98356207677355c2cc1552a83c8eafc30f9481`，仅编入测试。执行 [Web 正负例](../../tests/query_coverage.rs) 不需要相邻仓库。

- 固定同一调用点，独立模块未挂载依赖时，仍直达 api.ts 的 run，0 行 [16,19)。无关模块同时存在语法错误时，局部跳转仍直达，同一快照工作区枚举保留有原因的 partial。
- 缺失移到具名再导出链时返回 partial 且无目标。另一个未挂载的星号再导出可能竞争时，已知目标降为 inferred，不直达。
- 解析完整性目前按访问到的文件和模块边判断，未证明同一文件内任意语法错误都与当前符号无关。块作用域覆盖基本 let/const，未实现完整 TS 语义。

## RuoYi 导航复核表

[指定后端提交的说明](https://github.com/yangzongzhuan/RuoYi-Vue/blob/e7e155063cfd8d6993625835b5bd3910260cc981/README.md) 已将 UI 拆到独立仓库。本次选择 [RuoYi-Vue3 2bdbc4b845194759001237fe0a0472509a057e52](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/README.md) 的用户和角色页面及对应 API，共四个原文件。两端提交独立固定，未宣称属于同一发行版。本地[样本](../../tests/fixtures/ruoyi)保存原始 CRLF 与 MIT 许可。[测试用 tsconfig](../../tests/fixtures/ruoyi/tsconfig.json) 将[官方 Vite 别名](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/vite.config.js#L19-L24)静态映射到 src。没有执行项目 JS、安装依赖或启动服务。

下表依据源代码逐项标注，未用分析器输出生成预期。行列均从 0 起、UTF-16、右端不含，链接跳至上游对应行。预期由开发 Agent 对照源码复核，尚无独立人员签字。原始[样本清单](../../tests/fixtures/navigation.txt)按模块、输入行、列、名称、目标行、起列、止列、目标文件类型排列。测试先核对输入及目标文字，再对比实际 URI 与完整区间。

|序号|模块与符号|输入行列|目标行与区间|
|---:|---|---|---|
|1|user · handleQuery|[21, 62](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L22)|[282, 9–20](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L283)|
|2|user · resetQuery|[22, 48](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L23)|[288, 9–19](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L289)|
|3|user · handleAdd|[28, 66](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L29)|[403, 9–18](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L404)|
|4|user · handleUpdate|[31, 85](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L32)|[415, 9–21](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L416)|
|5|user · listUser|[247, 4](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L248)|[4, 16–24](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/user.js#L5)|
|6|user · delUser|[300, 13](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L301)|[39, 16–23](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/user.js#L40)|
|7|user · changeUserStatus|[318, 13](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L319)|[60, 16–32](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/user.js#L61)|
|8|user · getUser|[405, 4](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L406)|[13, 16–23](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/user.js#L14)|
|9|user · updateUser|[435, 10](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L436)|[30, 16–26](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/user.js#L31)|
|10|user · addUser|[441, 10](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L442)|[21, 16–23](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/user.js#L22)|
|11|role · handleQuery|[47, 62](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L48)|[309, 9–20](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L310)|
|12|role · resetQuery|[48, 48](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L49)|[315, 9–19](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L316)|
|13|role · handleAdd|[57, 25](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L58)|[419, 9–18](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L420)|
|14|role · handleUpdate|[67, 25](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L68)|[427, 9–21](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L428)|
|15|role · listRole|[301, 4](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L302)|[3, 16–24](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/role.js#L4)|
|16|role · delRole|[325, 13](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L326)|[60, 16–23](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/role.js#L61)|
|17|role · changeRoleStatus|[350, 13](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L351)|[47, 16–32](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/role.js#L48)|
|18|role · getRole|[431, 4](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L432)|[12, 16–23](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/role.js#L13)|
|19|role · updateRole|[514, 10](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L515)|[29, 16–26](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/role.js#L30)|
|20|role · addRole|[521, 10](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L522)|[20, 16–23](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/role.js#L21)|
|21|user · deptTreeSelect|[256, 4](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/user/index.vue#L257)|[130, 16–30](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/user.js#L131)|
|22|role · deptTreeSelect|[459, 11](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L460)|[113, 16–30](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/api/system/role.js#L114)|
|23|role · deptTreeSelect|[552, 8](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L553)|[547, 8–22](https://github.com/yangzongzhuan/RuoYi-Vue3/blob/2bdbc4b845194759001237fe0a0472509a057e52/src/views/system/role/index.vue#L548)|

第 21–23 项专查跨模块同名与局部遮蔽。修复前第 22、23 项在三个 H1 入口均只有候选且含错误候选，stdio 漏查。修复后两个位置分别绑定角色 API 和函数内局部变量。

### 结果

[逐项记录](navigation.json)的 navigation 按上表顺序，negative 另列两条缺失依赖。默认与 persistent 两次运行得到相同记录。三个 H1 入口用 Core Page::direct，stdio 仅认可唯一确定的位置。候选列表包含预期为 candidate，不含预期为 wrongCandidate，唯一错误直达为 wrong，空列表为 miss。

|入口|有效样本|正确直达|候选命中|错误候选|错跳|漏查|
|---|---:|---:|---:|---:|---:|---:|
|Rust Project::query|23|23|0|0|0|0|
|Core collect + WebProvider|23|23|0|0|0|0|
|CLI query|23|23|0|0|0|0|
|stdio definition|23|23|0|0|0|0|

其中模板到脚本 8、跨模块 14、函数内局部 1。另测用户页 [195,47] 的 usePasswordRule、角色页 [379,4] 的 menuTreeselect，两者的目标未挂载。三种 H1 入口均为 partial、complete=false、非空原因和空 items，stdio 均为空。这两项不计入有效样本。四条路径共享分析器，不能把 23 个位置算成 92 个独立用例，不能据此宣称工程总体准确率达标。

## HTTP 双向夹具

[Web 调用](web-calls.json)与[Java 源码预期](java-expected.json)为两个 H1 Route 数组。同序的 17 对使用 W1、revision 7、file:///fixture/ 虚拟根。映射到真实项目时按来源分别替换根，保持两边 workspaceId 和 revision 一致。Java 定义依据 [SysUserController](https://github.com/yangzongzhuan/RuoYi-Vue/blob/e7e155063cfd8d6993625835b5bd3910260cc981/ruoyi-admin/src/main/java/com/ruoyi/web/controller/system/SysUserController.java) 和 [SysRoleController](https://github.com/yangzongzhuan/RuoYi-Vue/blob/e7e155063cfd8d6993625835b5bd3910260cc981/ruoyi-admin/src/main/java/com/ruoyi/web/controller/system/SysRoleController.java) 标注，后端 SHA 为 `e7e155063cfd8d6993625835b5bd3910260cc981`。有方法路径时区间指向方法路径原文，无路径的 POST、PUT 指向方法注解名含 @。Java 范围为本夹具的定位约定，需与 Java 实际导出对照。

[双向测试](../../tests/g2.rs)用真实 WebProvider::routes 输出与独立预期逐字段比较，调用找定义和定义找调用各 17/17。每对分别替换根身份、revision、方法和尾斜杠，68 个变体双向均不匹配。动态路径另验证降级。仅选择两端都有静态映射的子集，未测 Java Provider 实际导出、Desktop 聚合、HTTP 整体召回率或网关重写。

## 离线复跑

Windows x64 MSVC，Rust/Cargo 1.97.1。已缓存依赖时在 Web 仓根目录执行以下 PowerShell。两组集成测试分别 34/34 和 35/35，fmt、Clippy、release 构建通过。未跑远程 CI、其他平台或大型性能测试。CLI 校准含进程重启后的全库检查，宿主保存到查询是另一项指标。

```powershell
cargo fmt --all -- --check
foreach ($feature in '--no-default-features','--all-features') {
    cargo clippy --workspace --locked --offline --all-targets $feature -- -D warnings
    cargo test --workspace --locked --offline $feature
}
cargo build --release --lib --locked --offline --no-default-features
cargo build --release --locked --offline --features persistent
```

## Desktop hosted HTTP 分页

Web 0.1.0 默认 features 即可，Core 仍锁定 c3364269ae39f4f2d31e91491e23af947de7364d。下列方法定义在 WebProvider，返回类型为 Web 本地导出的 hyper_web_lsp::RoutePage。H1 和 Cargo.lock 未改。

```rust
pub fn routes_page(&self, h: &Handle, r: &Request, c: &Cancellation)
    -> std::result::Result<RoutePage, Status>
```

使用 Operation::Routes，document=None，cursor=None，limit=Some(200)。每次 Ok(page) 先消费 items: Vec<Route>，保留 status、complete、reason 以及 contract、request_id、workspace_id、session_id、revision。Partial 仍有有效事实。只用 next_cursor: Option<String> 判断是否继续。续页使用新 request_id，其余请求字段保持不变。游标仅在当前 Provider 有效，绑定授权根、工作区、会话、版本、内容与查询。Stale 时丢弃旧结果并从首页重查，Cancelled 时停止。旧 routes 签名不变，有后页仍返回 Err(Status::Partial)。

[局部测试](../../tests/routes_page.rs)覆盖 251 条静态调用拆分 200 + 51、动态 ANY 保留且带原因、跨会话与查询、跨宿主、错误游标、同内容编辑升版、保存变更及取消。每页仍复查宿主快照，Core G0 未提供跨文件原子读保证。未验证 Desktop UI 或压力指标。

```sh
cargo fmt --all -- --check
cargo clippy -j1 --locked --offline --lib --test routes_page -- -D warnings
cargo test -j1 --locked --offline --test routes_page --test g2 --test g0
```

Windows 本地以上检查通过，三个集成目标分别 3、1、5 个测试通过。
