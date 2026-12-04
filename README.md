# Dockline SQL

Dockline SQL 是用 Rust 和 egui 构建的 Windows 桌面 MySQL 客户端。日常工作流包括保存连接、浏览数据库、编写 SQL 和导出结果。

## 安装与构建

从 [GitHub Releases](https://github.com/ghost0211/Dockline-SQL/releases) 下载最新 Windows 安装包 `Dockline-SQL-Setup-<version>.exe` 安装到本机，支持开始菜单、桌面快捷方式、`.sql` 文件关联、平滑覆盖升级、系统卸载入口以及应用内检查更新（**Help → Check for updates…**）。

发布新版本由 GitHub Actions CI（`.github/workflows/release.yml`）自动编译、打包安装程序并生成 `SHA256SUMS.txt` 发布到 GitHub Releases。推送 `v<version>` 标签即可触发自动发版；本地仅需运行检查与测试：

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

## 使用

1. 选择 **New connection**，填写主机、端口和账号。**Encryption** 默认使用 **TLS · Verify identity**，验证证书的签发方和连接地址。使用私有 CA 时，可在表单选择公司提供的 CA 证书。支持设置环境标签（开发/预发/生产）、只读保护（同时在服务端执行 `SET SESSION TRANSACTION READ ONLY`）、按连接覆盖查询超时（`max_execution_time`）与空闲定时 `ping` 保活及自动重连通知，以及通过系统 OpenSSH 建立 **SSH tunnel**（支持多跳 `ProxyJump (-J)` 与基于 `SSH_ASKPASS` 无临时文件的密码/私钥口令认证）。点击侧栏导入按钮或 **Database → Import / export saved connections…** 可从 Dockline JSON、DBeaver (`data-sources.json`)、MySQL Workbench (`connections.xml`) 与 Navicat (`.ncx`) 导入连接，或导出脱敏 JSON。
2. 用 **Test connection** 检查连接，随后选择 **Save & connect**。新建连接默认勾选 **Remember password**。应用将密码存入 Windows 凭据管理器。如果凭据管理器不可用，则使用当前 Windows 用户的 DPAPI 加密后保存到 `%LOCALAPPDATA%\DocklineSQL\credentials`。`%LOCALAPPDATA%\DocklineSQL\connections.json` 保存连接信息和凭据引用，`workspace.json` 在后台异步定时自动保存打开的标签页、未保存草稿、窗口位置/尺寸和查询历史（含密码口令的语句会自动脱敏）。
3. 展开左侧 schema，会看到 **Tables**、**Views**、**Stored Procedures**、**Functions**、**Triggers** 和 **Events** 以及已加载对象数量。表和视图节点支持直接在侧栏展开列清单，单击对象可查看列、数据预览（支持 `WHERE` / AI 自然语言生成 `WHERE` 筛选、`ORDER BY` 分页、网格/单行表单双视图、单表事务化内联增删改以及外键 `Ctrl+单击` / 右键跳转父表）、索引、外键、触发器、表信息和建表源码，也可通过可视化表结构编辑器修改列与索引；表右键支持 `ANALYZE` / `CHECK` / `OPTIMIZE` / `REPAIR TABLE` 表维护操作并展示结果。右键数据库可直接打开交互式 **ER 关系图**（支持拖拽排布、缩放定位、自动推断 `*_id` 逻辑关系及导出 Mermaid / SVG）与**可视化查询构建器**（拖拽表、连线 JOIN、勾选字段与聚合/WHERE/ORDER BY 生成 SQL）。
4. 在 SQL 编辑器中按 **Ctrl+Enter** 执行选中内容或光标所在单条语句（支持 `DELIMITER` 块、`BEGIN ... END` 存储程序及 `:param` / `${param}` 运行前弹窗填参），按 **Ctrl+Shift+Enter** 执行整页脚本，按 **Ctrl+E** 或工具栏 **Plan** 打开**可视化执行计划**（支持 `EXPLAIN FORMAT=JSON` 与 `EXPLAIN ANALYZE` 热点诊断，并支持一键交由 AI 优化）。支持**编辑器分屏**（同一标签页左右或上下对照两段 SQL，支持复制/互换/分别运行）。工具栏提供当前连接与活跃 Schema 快速切换、**单标签页独立 MySQL 会话**开关（长查询与独立事务不阻塞其他标签）、按标签页设置 `max_execution_time` 超时、服务端行数上限开关，以及与服务器真实状态同步的 `Commit` / `Rollback` 事务控制。
5. 按 **Ctrl+P** 打开全局快速跳转（跨连接模糊检索已加载表/视图/存储过程、收藏片段、标签页与历史 SQL），按 **Ctrl+Shift+P** 打开命令面板。通过 **View → Saved queries & snippets…** 管理收藏查询、参数化模板与编辑器自动补全代码片段；通过 **Tools → Global object & data search…** 按关键字跨库搜索所有对象定义文本与表文本列数据值并一键跳转。
6. 在 **Results** 单击左上角的 `#` 全选，单击行号选中整行，点击列名选中整列（**Ctrl+单击** 多选，双击列名或右键可排序，拖动表头右缘可调整列宽，支持结果内筛选和方向键导航）。支持一键切换**单行表单视图**（纵向浏览字段、JSON 格式化及复制为 JSON / `\G` / `INSERT`）、将结果集**固定为独立结果标签**（后续执行新查询不会覆盖）、固定基准进行**结果集差异对比**、一键切换**轻量数据图表**（柱状图/折线图/饼图），并支持在生产或只读连接上启用**敏感列自动脱敏**及单标签页临时明文切换。双击单元格或按 **Enter** 可打开支持 JSON 格式化的详情视图。
7. 拖动编辑器和结果区之间的分隔条调整高度。**Export…** 支持按 CSV、Excel（`.xlsx` / `.xls`）、JSON、SQL `INSERT` 或 Markdown 异步导出当前已加载行，或直接从 MySQL 流式导出全量查询结果（保留完整大字段、二进制字面量与高精度数值）。**History** 记录每条查询的连接、Schema、耗时、返回/影响行数与时间，支持按关键字、连接与成功/失败状态筛选回溯。
8. **结构对比、数据对比、数据传输与备份恢复**：通过 **Tools → Schema Diff & Migration…** 可跨连接对比任意两个库的表、视图、存储过程、函数、触发器与事件定义，自动生成可勾选导出的 `CREATE` / `ALTER` 迁移 SQL；通过 **Tools → Table data compare…** 可按主键或指定列对比两张表的行级差异（新增/修改/删除）并生成事务化同步 SQL；通过 **Tools → Cross-connection data transfer…** 可跨连接选表直接复制结构与数据（支持追加/清空覆盖/删表重建/Upsert 与分批提交、实时进度与取消）；通过 **Tools → SQL Backup & Large Script Runner…** 或侧栏右键数据库，可流式导出整库/多表 `.sql` 备份，或低内存流式执行大体积 `.sql` 恢复脚本。
9. **数据导入与开发辅助**：通过侧栏右键表/库菜单或直接拖放 `.csv`、`.tsv`、`.xlsx`、`.xls` 文件进入窗口，支持自动/UTF-8/GBK 编码识别、Excel 序列日期还原、全量列类型与精度推断、映射到已有表或新建表，以及事务包裹与取消回滚。开发辅助工具涵盖**数据字典导出**（Markdown / HTML / Word `.docx`）、**代码生成器**（Java Entity / MyBatis Mapper XML / Rust Struct / TypeScript Interface / Go Struct / SQL CRUD 模板）、**测试数据生成器**（按列类型、枚举与外键父表真实值批量生成模拟数据并支持直接写入或导出 SQL）以及**定时任务**（按间隔或每日定时自动执行 SQL、导出结果或备份数据库并记录执行日志）。
10. **服务器运维**：通过连接菜单可打开实时监控面板，覆盖活动会话 `PROCESSLIST` 与即时 `KILL` / `KILL QUERY`、全局/会话系统变量与状态指标增量、**锁等待与死锁分析**（阻塞链可视化、一键 `KILL` 阻塞者及 `SHOW ENGINE INNODB STATUS` 死锁日志与 AI 诊断）、**慢 SQL / Top SQL**（基于 `events_statements_summary_by_digest` 排序并一键联动 `EXPLAIN` 与 AI 优化）、**表空间与索引健康**（表大小/碎片率、`sys` 未使用与冗余索引检测及一键维护）、**复制与 Binlog 状态**（`SHOW REPLICA / SLAVE STATUS` 延迟告警与 `SHOW BINARY LOGS` 文件清单），以及 **Users & roles** 账号权限管理和内嵌命令行窗口。
11. **AI 助手**（**Ctrl+Shift+A** 侧边对话面板 / **Ctrl+K** 内联生成）：支持 OpenAI 兼容 / Anthropic 直连 API，也支持对接本机 CLI Agent（Codex / AGY / Pi）。可在 AI 设置中按需启用**人工确认只读数据库探测**（每次探测均在 `SET SESSION TRANSACTION READ ONLY` 连接上最多返回 20 行，确认后自动回传 AI）；向远程非本机 API 发送请求前会先弹窗确认上下文范围（仅发送表结构元数据及开关允许时的当前 SQL 与报错，不发送查询结果行数据与数据库密码）；非本机 `http://` 明文接口会拒绝发送 API Key；本机 CLI Agent 默认只读，开启编辑后也仅在隔离临时沙箱内修改 `active.sql` 并在检测到人工编辑冲突时拒绝覆盖。

**Ctrl+P** 快速跳转，**Ctrl+Shift+P** 命令面板，**Ctrl+T** 新建查询，**Ctrl+Tab** / **Ctrl+Shift+Tab** 切换标签，**Ctrl+O** 打开最多 4 MiB 的 UTF-8 `.sql` 文件（保存时保留原文件 CRLF 与 BOM），**Ctrl+S** 保存，**Ctrl+Shift+S** 另存为，**Ctrl+W** 关闭标签页，**Ctrl+F** / **Ctrl+H** 打开内嵌查找与替换条，**Ctrl+Shift+F** 格式化 SQL，**Ctrl+/** 切换行注释。

## 菜单与设置

Windows 的顶部菜单与窗口控件位于同一行。点击左端图标可切换连接侧栏。拖动菜单右侧的空白区域可移动窗口，双击该区域可最大化或还原窗口。

顶部 **File** 管理 SQL 文件和 CSV 导出，**Edit** 提供编辑、查找和格式化，**View** 控制侧栏、折行、行号、缩放和全屏，**Run** 执行或取消查询，**Database** 管理连接、服务器监控与账号权限，**Tools** 汇集全库搜索、导入备份、结构/数据对比、跨库传输、ER 图、查询构建器、数据字典、代码/测试数据生成与定时任务，**Settings** 提供偏好、语言和主题入口，**Help** 列出快捷键。按 **Ctrl+F** 可搜索当前查询或源码标签页。

通过连接旁的 **… → Edit connection…** 或 **Database → Edit saved connection** 可以编辑已保存的连接。连接正在使用时也可保存新配置，新配置在下次连接时生效。

通过 **Settings → Language → 简体中文** 切换界面语言。**Settings → Theme** 支持浅色、深色和跟随系统。**Settings → Preferences…** 或 **Ctrl+,** 打开设置窗口，可选择青绿、蓝色、紫色或琥珀主题色，并调整：

- 外观。缩放、侧栏与状态栏。
- SQL 编辑器。字号、行号、自动换行、语法高亮、自动补全及语法检查。
- 结果。结果和预览行数、默认结果区高度、字号、行高、网格线、隔行底色、复制列名及历史条数。
- 连接。新建连接的默认 TLS 模式、默认记住密码、侧栏是否显示系统库。
- CSV 导出。UTF-8 BOM 和 SQL `NULL` 的输出方式。

设置保存到 `%LOCALAPPDATA%\DocklineSQL\settings.json`。行数设置在下次查询或重新加载预览时生效。

## SQL 编辑器

- **自动补全**。输入两个字符或在对象名后输入 `.` 会弹出候选项。**Ctrl+Space** 或编辑器右键菜单可手动唤起。用上下方向键选择，**Tab** 或 **Enter** 接受，**Esc** 关闭。支持关键字、类型、函数、变量和常用 SQL 模板。连接后按需加载库、表、视图、存储过程、函数和列名。输入 `库名.` 可选择表，在 `SELECT o. FROM 库名.orders AS o` 的点号后可选择别名对应的列。补全也可识别当前语句的 CTE 名称和列名。
- **格式化**。点击工具栏 **Format** 或按 **Ctrl+Shift+F**，格式化选区或整页。**Ctrl+Z** 可撤销。格式化保留字符串、注释和反引号标识符，遇到 `DELIMITER` 或存储程序脚本时可以选中其中的普通 SQL 单独格式化。
- **高亮和语法提示**。编辑器区分关键字、函数、类型、变量、数值、字符串、注释和引用标识符。停止输入后在后台按 MySQL 方言检查普通语句，行号旁显示错误标记，点击底部提示可定位问题。检查在本机完成，查询执行仍以服务器返回结果为准。
- **查看对象源码**。按住 **Ctrl** 单击 SQL 中的对象名称或表别名，可在该连接上打开对象的创建 SQL。识别带 schema 的名称、`USE` 切换的默认库及 `CALL` 中的存储过程。当前库未知且有同名对象时，可以从列表选择。

存储程序、客户端分隔符和可执行注释脚本仅做引号、注释与括号结构检查。为保持输入响应，自动补全、着色和实时检查适用于 256 KiB 以内的标签页，超长单条语句也会限制解析深度。

使用 MySQL 自动生成的证书时，证书可能没有服务器名称或 IP。持有可信 CA 时，可以选 **TLS · Verify CA**，此模式校验证书链。**TLS · Required** 要求连接加密，服务器证书未经验证。**Disabled** 适用于明确使用明文的连接。已保存的连接沿用原加密设置，可从左侧连接旁的 **… → Edit connection** 调整。

查询与库表浏览在后台处理。数据预览默认读取 200 行。每次执行最多保留 32 个结果集，每个结果集默认保留最多 2,000 行，并按总内存和单个值大小限制保留的数据。界面会标记省略的行及截断值。取消查询需要账号能够读取 `performance_schema.session_account_connect_attrs` 中本账号的连接属性。

当前版本涵盖连接治理与多客户端导入导出、查询超时与空闲保活自动重连、SQL 智能编辑/分屏对照与收藏参数模板、全局命令面板与全库对象/数据搜索、可视化 EXPLAIN 与 AI 辅助（含人工确认只读探测）、库表结构对比/表数据对比/跨连接数据传输、整库/多表 SQL 备份与流式大脚本恢复、交互式 ER 关系图与可视化查询构建器、数据字典导出（Markdown/HTML/Word）、多语言代码生成、测试数据生成与定时任务调度、单标签独立会话、结果固定独立标签/单行表单视图/结果差异对比与轻量图表、外键跳转、敏感数据脱敏、实时监控（会话/变量/状态/锁与死锁/慢 SQL/表空间与索引健康/主从复制与 Binlog）、表维护操作与用户权限管理。

## 验证

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

可用一个独立的本机 MySQL 8 测试实例复现集成测试。测试使用该实例的 `root` 空密码并要求实例监听回环地址。先创建以下测试数据。

```sql
CREATE DATABASE dockline_lab;
CREATE TABLE dockline_lab.inventory (id INT PRIMARY KEY, quantity INT);
INSERT INTO dockline_lab.inventory VALUES (1, 3), (2, 4);
CREATE VIEW dockline_lab.available_inventory AS
  SELECT * FROM dockline_lab.inventory WHERE quantity > 0;
CREATE PROCEDURE dockline_lab.inventory_summary()
  SELECT COUNT(*) FROM dockline_lab.inventory;
CREATE FUNCTION dockline_lab.inventory_threshold() RETURNS INT DETERMINISTIC NO SQL
  RETURN 3;
CREATE TRIGGER dockline_lab.inventory_quantity BEFORE UPDATE ON dockline_lab.inventory
  FOR EACH ROW SET NEW.quantity = GREATEST(NEW.quantity, 0);
CREATE EVENT dockline_lab.inventory_check ON SCHEDULE EVERY 1 DAY DISABLE DO SELECT 1;
```

```powershell
$env:DOCKLINE_TEST_PORT = '43316' # 替换为测试实例的端口
cargo test --locked mysql_session_and_catalog -- --ignored
```

测试 TLS 时，可将 `DOCKLINE_TEST_CA` 设为测试 CA 的 PEM 路径，并使用包含 `127.0.0.1` IP SAN 的服务器证书。

要复现 MySQL 自动证书对不同验证模式的影响，在使用自动生成证书的本机测试库中创建专用账号。将 `DOCKLINE_TEST_CA` 设为该测试实例的 `ca.pem`，再运行 `cargo test --locked mysql_automatic_certificate_modes -- --ignored`。

```sql
CREATE USER 'dockline_tls_fixture'@'127.0.0.1' IDENTIFIED BY 'dockline-local-fixture';
GRANT SELECT ON dockline_lab.* TO 'dockline_tls_fixture'@'127.0.0.1';
```
