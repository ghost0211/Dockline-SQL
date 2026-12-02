# Dockline SQL

Dockline SQL 是用 Rust 和 egui 构建的 Windows 桌面 MySQL 客户端。日常工作流包括保存连接、浏览数据库、编写 SQL 和导出结果。

## 启动

双击 `dist\Dockline-SQL-0.4.1.exe` 启动 Windows 版。从源码构建需要 Rust MSVC 工具链和 Visual Studio C++ Build Tools。

```powershell
cargo build --release --locked --bin dockline-sql
.\target\release\dockline-sql.exe
```

## 使用

1. 选择 **New connection**，填写主机、端口和账号。**Encryption** 默认使用 **TLS · Verify identity**，验证证书的签发方和连接地址。使用私有 CA 时，可在表单选择公司提供的 CA 证书。
2. 用 **Test connection** 检查连接，随后选择 **Save & connect**。新建连接默认勾选 **Remember password**。应用将密码存入 Windows 凭据管理器。如果凭据管理器不可用，则使用当前 Windows 用户的 DPAPI 加密后保存到 `%LOCALAPPDATA%\DocklineSQL\credentials`。`%LOCALAPPDATA%\DocklineSQL\connections.json` 保存连接信息和凭据引用。
3. 展开左侧 schema，会看到 **Tables**、**Views**、**Stored Procedures**、**Functions**、**Triggers** 和 **Events**。展开分类时加载当前账号可见的对象。右击任一对象并选 **View source** 打开带行号和语法高亮的创建 SQL。右键分类可单独刷新。表和视图的右键菜单还可以生成 `SELECT` 草稿。
4. 在 SQL 编辑器中按 **Ctrl+Enter**。有选区时执行选中内容，其余情况执行整页。不同连接有各自的 SQL 会话，同一连接的查询标签页共享事务、临时表和 `USE` 切换的数据库。
5. 在 **Results** 单击左上角的 `#` 全选已载入的单元格。点击列名选中整列，按住 **Ctrl** 单击其他列名可增选或取消选中该列。按 **Ctrl+C** 将选中的列按结果集中的顺序复制。单击可选中单元格，拖动或 **Shift+单击** 选择区域。双击或右击单元格可查看详情。
6. 拖动编辑器和结果区之间的分隔条调整高度。每个查询标签页保留自己的分隔位置。**Export CSV** 导出当前结果集已载入的行，**History** 默认保留当前应用运行期间最近 60 条执行记录。

**Ctrl+T** 新建查询，**Ctrl+O** 打开最多 4 MiB 的 UTF-8 `.sql` 文件，**Ctrl+S** 保存，**Ctrl+Shift+S** 另存为，**Ctrl+W** 关闭标签页。

## 菜单与设置

Windows 的顶部菜单与窗口控件位于同一行。点击左端图标可切换连接侧栏。拖动菜单右侧的空白区域可移动窗口，双击该区域可最大化或还原窗口。

顶部 **File** 管理 SQL 文件和 CSV 导出，**Edit** 提供编辑、查找和格式化，**View** 控制侧栏、折行、行号、缩放和全屏，**Run** 执行或取消查询，**Database** 管理连接及刷新对象树，**Settings** 提供偏好、语言和主题入口，**Help** 列出快捷键。按 **Ctrl+F** 可搜索当前查询标签页。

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

当前版本聚焦连接、查询和库表检查。ER 建模、SSH 隧道、备份恢复和 Workbench 连接导入尚未实现。

## 验证

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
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
