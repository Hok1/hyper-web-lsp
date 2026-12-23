# Web Agent · Hok1/hyper-web-lsp

负责 TypeScript、JavaScript、TSX、JSX、Vue、React 的静态分析，交付 hyper_web_lsp 库与 hyper-web-lsp 的 stdio、CLI。使用 Core 快照和受限索引，不依赖 Java 仓或 AAW。

## 分步交付

1. 解析 ES 模块、函数、类、变量、接口、类型别名、方法、导入导出和重新导出。以 tsconfig 路径别名、相对导入、默认导出、export * 和循环引用为首个可运行样例。跟踪配置和导出变化，防止旧路径残留。
2. 静态读取 npm、pnpm、yarn Workspace 元数据和本地声明。区分包边界、同名包、入口文件、类型声明与运行时导出。按需读取 .d.ts，禁止遍历全部 node_modules、执行项目 JS、安装依赖或启动 dev server。
3. React 组件、JSX/TSX 与 Vue 2/3 单文件组件。覆盖 Options API、Composition API、script setup、模板变量、事件、组件引用、常见 router 映射。子语言的字节位置必须转换至原始 .vue 文档 UTF-16 范围。测试中文、表情、CRLF 与多个区块。
4. 提取 fetch、Axios、常见 request 封装、字面量拼接和可确定模板路径。输出 H1 direction=call，含调用位置、原始方法、规范化路径和置信度。处理变量、未知前缀、重复路由时不要猜唯一目标。禁止访问接口或读取线上路由。
5. 定义、实现、类型、引用、结构、悬停和符号搜索按实际能力声明。不要求完整 TS 类型检查、自动补全或重构。

## 联调和反例

提交一个 Vue 事件 → @/api/user → GET /system/user/list 的最小项目，与 fixtures.json 中的 /users/42 调用一起交给 Desktop。Java 无需上线即可用假定义测试。负例覆盖不同工作区、POST、动态 baseURL、重复别名与模板行号漂移。验证未保存模板改动只影响当前会话。提交冷索引与重启、声明依赖按需加载和丢弃后的内存结果。

## 完成条件

按 [公共接口](../contract.md) 和 [验收清单](../acceptance.md) 自测，使用 [共用样例](../fixtures.json)。回填 [总册](../README.md) 的交付回执。无法实现的能力列明部分结果和降级条件，未通过的指标附复现步骤。
