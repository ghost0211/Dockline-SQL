use crate::preferences::Language;
use std::cell::Cell;

thread_local! {
    static LANGUAGE: Cell<Language> = const { Cell::new(Language::English) };
}

pub(super) fn set(language: Language) {
    LANGUAGE.set(language);
}

pub(super) fn chinese() -> bool {
    LANGUAGE.get() == Language::SimplifiedChinese
}

pub(super) fn tr(text: &str) -> &str {
    if !chinese() {
        return text;
    }
    match text {
        "Accent color" => "主题色",
        "Active sessions (PROCESSLIST)" => "活动会话 (PROCESSLIST)",
        "Actual size" => "实际大小",
        "Add a MySQL server to browse schemas and run SQL." => {
            "添加 MySQL 服务器以浏览数据库和运行 SQL。"
        }
        "Add MySQL connection…" => "添加 MySQL 连接…",
        "Add new row" => "新增一行",
        "Add row" => "新增行",
        "Alias" => "别名",
        "Amber" => "琥珀",
        "Appearance" => "外观",
        "Apply" => "应用",
        "Apply changes" => "提交修改",
        "Auto-fit column" => "自适应列宽",
        "Apply server-side row limit to SELECT queries" => {
            "对无 LIMIT 的 SELECT 自动施加服务端行数上限"
        }
        "Bastion hostname or IP" => "跳板机主机名或 IP",
        "Blue" => "蓝色",
        "Built-in" => "内置函数",
        "Built-in public CAs" => "内置公共 CA",
        "CA certificate" => "CA 证书",
        "Cancel" => "取消",
        "Catalog connection ended" => "元数据连接已结束",
        "Cancel query" => "取消查询",
        "Cancel the running SQL statement" => "取消正在执行的 SQL 语句",
        "Cancelling…" => "正在取消…",
        "Certificate" => "证书",
        "Check SQL syntax while editing" => "编辑时检查 SQL 语法",
        "Checking SQL…" => "正在检查 SQL…",
        "Choose key…" => "选择私钥…",
        "Choose PEM…" => "选择 PEM…",
        "Clear filter" => "清空筛选",
        "Clear sort" => "清除排序",
        "Click to collapse" => "点击折叠",
        "Click to connect" => "点击连接",
        "Click to copy column name" => "点击复制列名",
        "Click to expand" => "点击展开",
        "Click to select · Double-click to sort" => "单击选列 · 双击排序",
        "Close" => "关闭",
        "Close all tabs" => "关闭全部标签页",
        "Close other tabs" => "关闭其他标签页",
        "Close tab" => "关闭标签页",
        "Close tabs to the right" => "关闭右侧标签页",
        "Close window" => "关闭窗口",
        "Close unsaved query?" => "关闭未保存的查询？",
        "Collapse" => "折叠",
        "Collapse all connections" => "折叠全部连接",
        "Collapse all schemas" => "折叠全部数据库",
        "Column" => "列",
        "Columns" => "列",
        "Commit" => "提交",
        "Commit transaction" => "提交事务",
        "Comma-separated values" => "CSV 文件",
        "Complete SQL" => "SQL 补全",
        "Complete SQL  ·  Ctrl+Space" => "SQL 补全  ·  Ctrl+Space",
        "Connect" => "连接",
        "Confirm SQL execution" => "确认执行 SQL",
        "Connect to MySQL" => "连接到 MySQL",
        "Connect via SSH tunnel (OpenSSH)" => "通过 SSH 隧道连接 (OpenSSH)",
        "Connect to MySQL and run a query to see results here." => {
            "连接 MySQL 并执行查询后在此查看结果。"
        }
        "Connect to MySQL to view this definition." => "请连接 MySQL 以查看源码。",
        "Connected" => "已连接",
        "Connecting…" => "正在连接…",
        "Connection actions" => "连接操作",
        "Connection and password saved" => "连接和密码已保存",
        "Connection removed" => "连接已删除",
        "Connection saved" => "连接已保存",
        "Connections" => "连接",
        "CONNECTIONS" => "连接",
        "Copy" => "复制",
        "Copy as…" => "复制为…",
        "Copy column name" => "复制列名",
        "Copy definition" => "复制源码",
        "Copy error" => "复制错误信息",
        "Copy qualified name" => "复制完整对象名",
        "Copy raw" => "复制原文",
        "Copy selection" => "复制选区",
        "Copy value" => "复制值",
        "Copy with headers" => "复制（含列名）",
        "Could not open SQL file. Save it in UTF-8 first." => {
            "无法打开 SQL 文件。请先将文件保存为 UTF-8 编码。"
        }
        "CSV export" => "CSV 导出",
        "Ctrl+Click" => "Ctrl+单击",
        "Ctrl+E · Explain current statement" => "Ctrl+E · 查看当前语句执行计划",
        "Ctrl+Enter · Run selection or statement at cursor" => {
            "Ctrl+Enter · 执行选区或光标所在语句"
        }
        "Ctrl+Enter · Run the selection, or the whole tab" => {
            "Ctrl+Enter · 执行选中的 SQL 或整个标签页"
        }
        "Ctrl+S · Save SQL file" => "Ctrl+S · 保存 SQL 文件",
        "Ctrl+Shift+Enter · Run entire tab" => "Ctrl+Shift+Enter · 执行整个标签页脚本",
        "Ctrl+Shift+F · Format selection or entire tab" => "Ctrl+Shift+F · 格式化选区或整个标签页",
        "Cut" => "剪切",
        "Dark" => "深色",
        "Data preview" => "数据预览",
        "Data preview rows" => "数据预览行数",
        "Database" => "数据库",
        "Default" => "默认",
        "Default result pane height" => "结果区默认高度",
        "Default schema" => "默认数据库",
        "Definition" => "源码",
        "Definition unavailable" => "无法查看源码",
        "DELETE without WHERE clause" => "不带 WHERE 条件的 DELETE 语句",
        "Development" => "开发",
        "Disable soft wrap" => "关闭自动换行",
        "Disabled" => "禁用",
        "Discard" => "放弃",
        "Discard edits" => "放弃修改",
        "Disconnect" => "断开连接",
        "Disconnected" => "已断开连接",
        "Drag to resize query results" => "拖动以调整结果区高度",
        "Drag to select · Double-click to inspect" => "拖动选择 · 双击查看详情",
        "DROP statement" => "DROP 删除语句",
        "Duplicate connection" => "复制连接配置",
        "Duplicate tab" => "复制标签页",
        "e.g. id > 100" => "例如 id > 100",
        "e.g. id DESC" => "例如 id DESC",
        "e.g. Local MySQL" => "例如 本机 MySQL",
        "Edit" => "编辑",
        "Edit cell…" => "编辑单元格…",
        "Edit connection" => "编辑连接",
        "Edit connection…" => "编辑连接…",
        "Edit current connection…" => "编辑当前连接…",
        "Edit saved connection" => "编辑已保存的连接",
        "Enable soft wrap" => "开启自动换行",
        "Encrypted connection with an unverified server certificate." => {
            "连接已加密，服务器证书未经验证。"
        }
        "Encryption" => "加密",
        "Environment" => "环境",
        "Enter a port between 1 and 65535." => "请输入 1 至 65535 之间的端口号。",
        "Enter an SSH port between 1 and 65535." => "请输入 1 至 65535 之间的 SSH 端口号。",
        "Enter password" => "输入密码",
        "Enter the password to continue." => "请输入密码以继续。",
        "Event" => "事件",
        "EVENT" => "事件",
        "Events" => "事件",
        "Execute SQL" => "执行 SQL",
        "Execute anyway" => "仍然执行",
        "Exit" => "退出",
        "Exit Dockline SQL?" => "退出 Dockline SQL？",
        "EXPLAIN statement" => "查看执行计划 (EXPLAIN)",
        "EXPLAIN statement  ·  Ctrl+E" => "查看执行计划  ·  Ctrl+E",
        "Expand" => "展开",
        "Export CSV…" => "导出 CSV…",
        "Export results" => "导出结果",
        "Export results…" => "导出结果…",
        "Exporting full query in background…" => "正在后台流式导出全量查询…",
        "Export…" => "导出…",
        "File" => "文件",
        "Filter loaded objects" => "筛选已加载的对象",
        "Filter query history…" => "筛选查询历史…",
        "Filter rows…" => "筛选结果行…",
        "Find & replace (Ctrl+F / Ctrl+H)" => "查找与替换 (Ctrl+F / Ctrl+H)",
        "Find / Replace" => "查找 / 替换",
        "Find…" => "查找…",
        "Find in SQL" => "查找 SQL",
        "Find in SQL (Ctrl+F)" => "查找 SQL (Ctrl+F)",
        "Find in SQL…" => "查找 SQL…",
        "Find next" => "查找下一处",
        "Follow system" => "跟随系统",
        "Font size" => "字号",
        "Foreign keys" => "外键",
        "Format" => "格式化",
        "Format SQL" => "格式化 SQL",
        "Format SQL  ·  Ctrl+Shift+F" => "格式化 SQL  ·  Ctrl+Shift+F",
        "Full query (stream directly from MySQL)" => "全量查询（直接从 MySQL 流式导出）",
        "Function" => "函数",
        "FUNCTION" => "函数",
        "Functions" => "函数",
        "Help" => "帮助",
        "Hide connections sidebar" => "隐藏连接侧栏",
        "Hide line numbers" => "隐藏行号",
        "Highlight SQL syntax" => "SQL 语法高亮",
        "History" => "历史",
        "Host" => "主机",
        "Host and username are required." => "主机和用户名为必填项。",
        "Hostname or IP" => "主机名或 IP 地址",
        "Include column names when copying cells" => "复制单元格时包含列名",
        "Indent / outdent" => "缩进 / 反缩进",
        "Indexes" => "索引",
        "Info" => "表信息",
        "Insert" => "载入",
        "Inspect cell" => "查看单元格详情",
        "Interface zoom" => "界面缩放",
        "Keyboard shortcuts" => "键盘快捷键",
        "Keyword" => "关键字",
        "Language" => "界面语言",
        "Leave fields unchecked to use column DEFAULT / AUTO_INCREMENT." => {
            "未勾选的列将使用默认值或自增。"
        }
        "Light" => "浅色",
        "Limited syntax check" => "已进行有限的语法检查",
        "Load into current tab" => "载入到当前标签页",
        "Loaded rows in current view" => "当前视图已加载的行",
        "Loading columns…" => "正在加载列…",
        "Loading names…" => "正在加载对象名…",
        "Loading object information…" => "正在加载对象信息…",
        "Loading schemas…" => "正在加载数据库…",
        "Loading…" => "正在加载…",
        "Local MySQL syntax check. Server-specific scripts and large inputs have limited coverage." => {
            "本地 MySQL 语法检查。服务器专用脚本和长文本的检查范围有限。"
        }
        "Match case" => "区分大小写",
        "Maximize window" => "最大化窗口",
        "Minimize window" => "最小化窗口",
        "Maximum rows retained per result" => "每个结果集保留的最大行数",
        "MySQL did not return a definition for this account." => "MySQL 未向当前账号返回对象源码。",
        "MySQL user" => "MySQL 用户",
        "Name" => "名称",
        "New connection" => "新建连接",
        "New connection…" => "新建连接…",
        "New MySQL connection" => "新建 MySQL 连接",
        "New query" => "新建查询",
        "New query (Ctrl+T)" => "新建查询 (Ctrl+T)",
        "New query on this connection" => "使用此连接新建查询",
        "Next" => "下一个",
        "No active session" => "没有活动的会话",
        "No columns" => "没有列",
        "No limit" => "无上限",
        "No matches" => "找不到匹配项",
        "No matching history" => "没有匹配的历史记录",
        "No open query tabs" => "没有打开的查询标签页",
        "No queries in history" => "暂无查询历史",
        "No results yet" => "暂无结果",
        "No saved connections" => "没有已保存的连接",
        "No schema" => "未选库",
        "No suggestions" => "暂无补全建议",
        "No visible objects" => "没有可见的对象",
        "No visible schemas" => "没有可见的数据库",
        "Object information unavailable" => "无法获取对象信息",
        "Open" => "打开",
        "Open in a new tab" => "在新标签页打开",
        "Open a SQL file or create a new query." => "打开 SQL 文件或新建查询。",
        "Open SELECT in new query" => "在新查询中打开 SELECT",
        "Open SQL" => "打开 SQL",
        "Open SQL…" => "打开 SQL…",
        "Optional" => "选填",
        "Password" => "密码",
        "Paste" => "粘贴",
        "Port" => "端口",
        "Preferences…" => "首选项…",
        "Prev" => "上一个",
        "Preview data" => "预览数据",
        "Private key" => "私钥文件",
        "Procedure" => "存储过程",
        "PROCEDURE" => "存储过程",
        "Production" => "生产",
        "Purple" => "紫色",
        "Queries executed in this workspace appear here." => "这里显示当前工作区执行过的查询。",
        "Query history entries (0 disables history)" => "查询历史条数（0 为关闭）",
        "Read-only" => "只读模式",
        "Read-only connection: write statement blocked." => "只读连接：已拦截写入语句。",
        "Block write statements (INSERT, UPDATE, DELETE, DDL) on this connection" => {
            "在此连接上拦截写入语句（INSERT、UPDATE、DELETE、DDL）"
        }
        "Reconnect to load this view." => "重新连接以加载此视图。",
        "Redo" => "重做",
        "Refresh" => "刷新",
        "Refresh category" => "刷新分类",
        "Refresh schema tree" => "刷新数据库树",
        "Refresh schemas" => "刷新数据库",
        "Remember password" => "记住密码",
        "Remember passwords by default for new connections" => "新建连接时默认记住密码",
        "Remove connection" => "删除连接",
        "Remove connection…" => "删除连接…",
        "Remove saved connection?" => "删除已保存的连接？",
        "Replace" => "替换",
        "Replace all" => "全部替换",
        "Replace in SQL…" => "查找与替换…",
        "Replace with…" => "替换为…",
        "Restore defaults" => "恢复默认设置",
        "Restore window" => "还原窗口",
        "Result" => "结果集",
        "Result font size" => "结果字号",
        "Result row height" => "结果行高",
        "Results" => "结果",
        "Retry" => "重试",
        "Review generated SQL" => "核对即将执行的 SQL",
        "Rollback" => "回滚",
        "Rollback transaction" => "回滚事务",
        "Run" => "运行",
        "Run all" => "运行全部",
        "Run current statement" => "运行当前语句",
        "Run current statement  ·  Ctrl+Enter" => "运行当前语句  ·  Ctrl+Enter",
        "Run entire script" => "运行全部脚本",
        "Run a query to see rows and execution details here." => {
            "执行查询后在此查看数据与执行详情。"
        }
        "Run SQL" => "运行 SQL",
        "Running query…" => "正在执行查询…",
        "Save" => "保存",
        "Save & connect" => "保存并连接",
        "Save changes" => "保存更改",
        "Save SQL" => "保存 SQL",
        "Save SQL as…" => "另存为 SQL…",
        "Save the SQL before closing to keep your edits." => "如需保留编辑内容，请先保存 SQL。",
        "Saved changes take effect on the next connection." => "保存后的配置将在下次连接时生效。",
        "Saved connections" => "已保存的连接",
        "Schema" => "数据库",
        "Scope" => "导出范围",
        "Search text" => "输入要查找的文字",
        "Select a MySQL connection to view this definition." => "请选择 MySQL 连接以查看源码。",
        "Select all loaded cells" => "全选已加载的单元格",
        "Select all SQL" => "全选 SQL",
        "Select column · Ctrl+click to toggle" => "选择列 · Ctrl+单击可多选",
        "Select connection" => "选择连接",
        "Select Refresh to load this view." => "点击刷新以加载此视图。",
        "Server status" => "服务器状态 (STATUS)",
        "Server variables" => "服务器变量 (VARIABLES)",
        "Set as active schema" => "设为当前数据库",
        "Set as SQL NULL" => "设为 SQL NULL",
        "Settings" => "设置",
        "Settings saved" => "设置已保存",
        "Shade alternating rows" => "交替行底色",
        "Show connections sidebar" => "显示连接侧栏",
        "Show line numbers" => "显示行号",
        "Show status bar" => "显示状态栏",
        "Show suggestions while typing" => "输入时显示补全建议",
        "Show system schemas in the sidebar" => "在侧栏显示系统库",
        "Show vertical grid lines" => "显示竖向网格线",
        "Snippet" => "代码片段",
        "Soft wrap long lines" => "长行自动换行",
        "Sort ascending" => "升序排列",
        "Sort descending" => "降序排列",
        "SQL editor" => "SQL 编辑器",
        "SQL files" => "SQL 文件",
        "SQL files are limited to 4 MiB." => "SQL 文件的大小上限为 4 MiB。",
        "SQL query" => "SQL 查询",
        "SSH host" => "SSH 主机",
        "SSH host and username are required." => "SSH 主机和用户名为必填项。",
        "SSH port" => "SSH 端口",
        "SSH tunnel" => "SSH 隧道",
        "SSH user" => "SSH 用户",
        "SSH username" => "SSH 用户名",
        "ssh-agent / default key" => "使用 ssh-agent / 默认密钥",
        "Stage change" => "暂存修改",
        "Stage row" => "暂存新增行",
        "Staging" => "预发",
        "Status" => "状态",
        "Switch tab" => "切换标签页",
        "Stored in Windows Credential Manager or encrypted for this Windows account." => {
            "密码保存在 Windows 凭据管理器，或用当前 Windows 账号加密保存。"
        }
        "Stored Procedures" => "存储过程",
        "Syntax checked" => "已检查语法",
        "Table" => "表",
        "TABLE" => "表",
        "Table changes applied" => "表数据修改已提交",
        "Tables" => "表",
        "Teal" => "青绿",
        "Test connection" => "测试连接",
        "Testing…" => "正在测试…",
        "The catalog session is unavailable." => "数据库目录会话不可用。",
        "The connection test ended unexpectedly." => "连接测试意外结束。",
        "The metadata connection ended." => "元数据连接已结束。",
        "The query session ended. Reconnect to run SQL." => {
            "查询会话已结束。请重新连接后再运行 SQL。"
        }
        "The server definition exceeded the display limit." => "服务器返回的源码超过显示上限。",
        "Theme" => "主题",
        "this connection" => "此连接",
        "This server does not expose session attributes to this account" => {
            "服务器未向此账号开放会话属性"
        }
        "This table has no primary key in the result set; updates and deletes require a primary key." => {
            "结果集中未检测到主键，更新和删除行需要表包含主键。"
        }
        "TLS · Required" => "TLS · 必须加密",
        "TLS · Verify CA" => "TLS · 验证 CA",
        "TLS · Verify identity" => "TLS · 验证服务器身份",
        "TLS for new connections" => "新连接的默认 TLS 模式",
        "Toggle comment  ·  Ctrl+/" => "切换注释  ·  Ctrl+/",
        "Toggle delete row" => "标记/取消删除此行",
        "Toggle full screen" => "切换全屏",
        "Toggle line comment" => "切换行注释",
        "Toggle pretty JSON / raw view" => "切换格式化 JSON / 原文视图",
        "Toggle replace" => "展开/收起替换",
        "Toggle server-side row limit for SELECT queries" => "切换 SELECT 服务端行数上限",
        "Trigger" => "触发器",
        "TRIGGER" => "触发器",
        "Triggers" => "触发器",
        "TRUNCATE TABLE statement" => "TRUNCATE 清表语句",
        "Try a different search keyword." => "请尝试其他关键词。",
        "Type" => "类型",
        "Uncommitted transaction open on this session" => "当前会话存在未提交的事务",
        "Undo" => "撤销",
        "Unsaved edits will be discarded and open sessions will close." => {
            "退出会放弃未保存的修改并关闭连接会话。"
        }
        "UPDATE without WHERE clause" => "不带 WHERE 条件的 UPDATE 语句",
        "Use built-in public CAs" => "使用内置公共 CA",
        "Use schema in a new query" => "在新建查询中使用此数据库",
        "Use ssh-agent / default key" => "使用 ssh-agent / 默认密钥",
        "Username" => "用户名",
        "Variable" => "变量",
        "Verify the SQL statements before applying changes to MySQL." => {
            "提交前请核对即将发往 MySQL 的变更语句。"
        }
        "View" => "视图",
        "VIEW" => "视图",
        "View columns" => "查看列结构",
        "View object source" => "查看对象源码",
        "View source" => "查看源码",
        "Views" => "视图",
        "Waiting for MySQL…" => "正在等待 MySQL…",
        "WARNING" => "警告",
        "Windows could not read the saved password. Enter it again to reconnect." => {
            "Windows 无法读取已保存的密码。请重新输入以连接。"
        }
        "Write a UTF-8 BOM for Excel" => "写入 UTF-8 BOM，便于 Excel 识别编码",
        "Write SQL NULL as NULL text" => "将 SQL NULL 导出为 NULL 文本",
        "Write statement on Production connection" => "正在生产环境连接上执行写入语句",
        "Zoom in" => "放大",
        "Zoom out" => "缩小",
        "-- No changes made yet" => "-- 尚未进行任何修改",
        "0 rows" => "0 行",
        "About Dockline SQL" => "关于 Dockline SQL",
        "Add column" => "新增列",
        "Add index" => "新增索引",
        "All" => "全部",
        "Apply subtle zebra striping to result rows" => "为查询结果隔行显示浅色底纹",
        "Ask before discarding unsaved SQL edits" => "关闭未保存的 SQL 标签页或退出时进行提醒",
        "Autocomplete keywords, tables, columns, and aliases" => {
            "输入时自动提示关键字、表名、列名和别名"
        }
        "Automatic updates" => "自动更新",
        "Blank cell" => "留空显示",
        "Cancel download" => "取消下载",
        "Character set" => "字符集",
        "Check again" => "重新检查",
        "Check for updates on startup" => "启动时自动检查更新",
        "Check for updates…" => "检查更新…",
        "Checking GitHub Releases for the latest version…" => {
            "正在连接 GitHub Releases 检查最新版本…"
        }
        "Choose light, dark, or follow Windows" => "选择浅色、深色或跟随 Windows 系统主题",
        "Click to download and install the update" => "点击查看更新日志并下载安装",
        "Collation" => "排序规则",
        "Colorize keywords, strings, comments, and identifiers" => {
            "区分高亮 SQL 关键字、字符串、注释和标识符"
        }
        "Column header & display" => "列头信息与单元格显示",
        "Column name and data type are required." => "列名和数据类型为必填项。",
        "Comment" => "注释",
        "Confirm all writes on Production connections" => "生产环境连接执行写入前弹出确认",
        "Confirm before closing unsaved tabs" => "关闭未保存标签页前确认",
        "Confirm dangerous SQL statements" => "执行高风险 SQL 前弹出确认",
        "Connection defaults" => "连接默认项",
        "Convert clause keywords to UPPERCASE with Ctrl+Shift+F" => {
            "使用 Ctrl+Shift+F 格式化时将子句关键字转为大写"
        }
        "Copy column comment" => "复制字段注释",
        "Copy version info" => "复制版本信息",
        "Count total" => "统计总行数",
        "Counting…" => "正在统计…",
        "Current version" => "当前版本",
        "Default encryption verification mode" => "新建连接时默认选用的 TLS 证书验证级别",
        "Default export format" => "默认导出格式",
        "Default page size for query results pagination" => "查询结果底部默认的每页显示行数",
        "Display MySQL column types in result headers and sidebar" => {
            "在查询结果列头与左侧表列树中展示字段类型"
        }
        "Display table column comments in result headers and sidebar" => {
            "在查询结果列头与左侧表列树中展示字段注释"
        }
        "Display the left database navigation tree" => "在主界面左侧显示连接与数据库对象树",
        "Dockline SQL will save your workspace, apply the update silently, and relaunch automatically." => {
            "应用将先保存当前工作区，静默安装新版本并在完成后自动重启。"
        }
        "Download & update" => "下载并更新",
        "Download ended unexpectedly." => "下载过程意外中断。",
        "Draw vertical dividers between columns" => "在结果表格各列之间绘制竖向分隔线",
        "Drop" => "删除",
        "Edit columns inline, then preview or apply ALTER TABLE." => {
            "可直接在下方编辑、增删列，并预览或应用生成的 ALTER TABLE 语句。"
        }
        "Edit database…" => "编辑数据库…",
        "Edit event" => "编辑事件",
        "Edit function" => "编辑函数",
        "Edit procedure" => "编辑存储过程",
        "Edit table…" => "编辑表结构…",
        "Edit trigger" => "编辑触发器",
        "Edit view" => "编辑视图",
        "Engine" => "存储引擎",
        "Execution safety" => "执行安全保护",
        "Export" => "数据导出",
        "Export preferences" => "导出首选项",
        "Fast, native Windows desktop MySQL client built with Rust and egui. Designed for connection management, SQL authoring, object editing, paginated browsing, and streaming export." => {
            "面向 Windows 的轻量原生 MySQL 桌面客户端，基于 Rust 与 egui 构建，聚焦高速连接管理、SQL 编写、对象编辑、分页浏览与流式导出。"
        }
        "First page" => "首页",
        "Go" => "跳转",
        "Grid sizing" => "结果区尺寸与字体",
        "Helps Microsoft Excel detect Chinese characters in CSV" => {
            "写入 UTF-8 BOM 头，避免 Excel 打开中文 CSV 乱码"
        }
        "Highlight active tabs, buttons, and focus" => "用于高亮当前标签页、主按钮和选中焦点",
        "Highlight local MySQL syntax errors as you type" => {
            "输入停止后在后台按 MySQL 方言检查常见语法错误"
        }
        "How SQL NULL cells appear in result grids" => "自定义结果表格中 SQL NULL 单元格的展示样式",
        "Include information_schema, mysql, performance_schema, sys" => {
            "在侧栏列出 information_schema、mysql、performance_schema 和 sys"
        }
        "Indent width" => "缩进空格数",
        "Index columns cannot be empty." => "索引字段不能为空。",
        "Index name" => "索引名",
        "Index name is required." => "索引名称不能为空。",
        "Initial split ratio of the results pane" => "新建查询标签页时结果区占窗口高度的比例",
        "Install & restart now" => "立即安装并重启",
        "Last page" => "末页",
        "Later" => "稍后提醒",
        "Maximum recent SQL statements kept in history" => "工作区本地最多保留的历史查询条数",
        "Maximum seconds to wait for MySQL query response" => {
            "等待 MySQL 单次查询返回结果的最大超时秒数"
        }
        "Monospace font size in SQL editor" => "SQL 代码编辑区使用的等宽字号",
        "Monospace font size inside result tables" => "结果网格内单元格文本使用的等宽字号",
        "Muted NULL text" => "浅色 NULL 文本",
        "NULL badge" => "NULL 徽标",
        "NULL value display" => "NULL 值展示方式",
        "New event…" => "新建事件…",
        "New function…" => "新建函数…",
        "New procedure…" => "新建存储过程…",
        "New table…" => "新建表…",
        "New trigger…" => "新建触发器…",
        "New view…" => "新建视图…",
        "Next page" => "下一页",
        "No changes to apply." => "没有需要提交的修改。",
        "No newer release was found on GitHub." => "GitHub 上暂未发现更新的正式版本。",
        "Number of spaces inserted by Tab and SQL Formatter" => {
            "按 Tab 缩进及 SQL 格式化时每级使用的空格数"
        }
        "Open GitHub Releases" => "打开 GitHub Releases",
        "Open in SQL editor" => "在 SQL 编辑器中打开",
        "Output literal NULL instead of empty cells in CSV" => {
            "导出 CSV 时将数据库 NULL 写为字母 NULL 而非空字符串"
        }
        "Paginate plain SELECT queries automatically to avoid OOM" => {
            "对未显式写 LIMIT 的 SELECT 自动服务端分页，防止拉爆内存"
        }
        "Pagination & limits" => "分页与行数上限",
        "Per page" => "每页",
        "Pre-selected format when opening Export results" => "打开导出弹窗时默认选中的文件格式",
        "Prepend a header row on Ctrl+C in result grids" => {
            "在结果网格按 Ctrl+C 复制时首行自动附带列名"
        }
        "Previous page" => "上一页",
        "Prompt before DROP, TRUNCATE, or UPDATE/DELETE without WHERE" => {
            "执行 DROP、TRUNCATE 或不带 WHERE 的 UPDATE/DELETE 前确认"
        }
        "Query timeout" => "查询超时时间",
        "Quietly check GitHub Releases when Dockline SQL starts" => {
            "启动时在后台静默检查新版本，有更新时在状态栏轻提示"
        }
        "Remove" => "移除",
        "Reopen unsaved drafts and query tabs from last session" => {
            "重新打开上次退出时的查询标签页与未保存草稿"
        }
        "Repository" => "开源仓库",
        "Require confirmation before any write on Production tagged servers" => {
            "对标记为「生产」环境的连接执行任意写入语句前都需确认"
        }
        "Restore" => "撤销删除",
        "Restore previous tabs on startup" => "启动时恢复上次工作区",
        "Rows fetched per page in table Data preview" => "表对象「数据预览」视图默认每页读取的行数",
        "Rows per page" => "查询每页行数",
        "SQL intelligence" => "智能编写与格式化",
        "SQL preview" => "SQL 预览",
        "Safety cap for unpaged scripts and SHOW outputs" => {
            "多语句脚本或非分页查询单结果集最多保留的行数"
        }
        "Scale the entire UI from 75% to 175%" => "全局缩放界面比例（75% 至 175%）",
        "See the GitHub Release page for full changelog details." => {
            "完整变更日志请前往 GitHub Release 页面查看。"
        }
        "Separate multi-column index fields with commas." => {
            "复合索引的多个列名请使用英文逗号分隔。"
        }
        "Show active session, cursor position, and selection stats" => {
            "在底部显示当前会话、光标行列号与选区数值统计"
        }
        "Show column comments" => "展示字段注释",
        "Show column data types" => "展示字段类型",
        "Show line numbers and syntax markers in the left gutter" => {
            "在编辑器左侧边槽显示行号与语法错误标记"
        }
        "Software update" => "检查更新",
        "Store credentials securely in Windows Credential Manager" => {
            "使用 Windows 凭据管理器加密保存数据库连接密码"
        }
        "Switch interface display language" => "切换界面显示语言（中文 / 英文）",
        "Table comment" => "表注释",
        "Table name" => "表名",
        "Table name cannot be empty." => "表名不能为空。",
        "Table options" => "表属性",
        "Technology" => "构建技术",
        "Typography & indentation" => "字体与缩进",
        "Unique" => "唯一索引",
        "Update check stopped unexpectedly." => "检查更新意外终止。",
        "Updates" => "更新",
        "Uppercase SQL keywords on format" => "格式化时关键字转大写",
        "Version" => "版本号",
        "Vertical height of each data row" => "结果网格每一行数据的像素高度",
        "View on GitHub" => "前往 GitHub 查看",
        "Workspace & layout" => "工作区与界面布局",
        "Wrap long SQL lines inside the editor viewport" => "超出编辑器宽度的长 SQL 行自动折行显示",
        "Always quote (`name`)" => "始终带反引号 (`name`)",
        "Only when needed" => "仅需要时添加",
        "Never quote" => "不添加反引号",
        "Autocomplete" => "自动补全细节",
        "Uppercase keywords on autocomplete" => "自动补全关键词默认大写",
        "Insert SQL keywords, built-ins, and snippets in UPPERCASE" => {
            "自动补全 SQL 关键词、内置函数、数据类型与代码片段时默认转为大写"
        }
        "Quote database objects with backticks" => "自动补全对象默认反引号策略",
        "Control whether autocompleted schemas, tables, columns, and routines wrap in `...`" => {
            "控制补全库名、表名、字段、存储过程与函数时是否默认包裹反引号 ``"
        }
        "Auto-insert parentheses for routines" => "补全函数与存储过程时自动补全括号",
        "Append () and place cursor inside when completing functions or procedures" => {
            "补全函数、内置函数或存储过程时自动追加 () 并将光标移入括号内"
        }
        "Minimum characters before popup" => "触发自动补全最少输入字符数",
        "How many characters trigger suggestions automatically" => {
            "连续输入多少个字符后自动弹出 SQL 补全建议菜单"
        }
        "Editing & syntax" => "编辑辅助与语法",
        "Auto-close brackets and quotes" => "自动闭合括号与引号",
        "Automatically insert matching ), ', \", and ` while typing" => {
            "输入 (、'、\" 或 ` 时自动补齐对应的右半边符号"
        }
        "Highlight active line" => "高亮当前光标所在行",
        "Tint the background of the line containing the cursor" => {
            "在 SQL 编辑器中用浅色底纹标识当前光标所在行"
        }
        "Highlight matching parentheses" => "高亮匹配括号",
        "Outline matching () pairs next to the cursor" => {
            "光标位于括号旁时自动框选成对匹配的圆括号"
        }
        "Trim trailing whitespace on save" => "保存 SQL 时清理行尾空格",
        "Strip trailing spaces and tabs from each line when saving SQL files" => {
            "保存 .sql 文件时自动移除每行末尾多余的空格与制表符"
        }
        "Max auto-fit column width" => "结果列自动宽度上限",
        "Upper limit when automatically sizing result columns" => {
            "查询结果首次自适应计算列宽时允许的最大单列像素宽度"
        }
        "Convert to UPPERCASE" => "转为大写",
        "Convert to lowercase" => "转为小写",
        "Convert to UPPERCASE  ·  Ctrl+Shift+U" => "转为大写  ·  Ctrl+Shift+U",
        "Convert to lowercase  ·  Ctrl+Shift+L" => "转为小写  ·  Ctrl+Shift+L",
        "Ctrl+Shift+U · Convert selection or word to UPPERCASE" => {
            "Ctrl+Shift+U · 将选中文本或光标处单词转为大写"
        }
        "Ctrl+Shift+L · Convert selection or word to lowercase" => {
            "Ctrl+Shift+L · 将选中文本或光标处单词转为小写"
        }
        "Command-line console" => "命令行窗口",
        "MySQL Command-Line Console" => "MySQL 命令行窗口",
        "Enter SQL statements (end with ; or \\G) and press Enter. Type 'help' for CLI commands.\n\n" => {
            "输入 SQL 语句（以 ; 或 \\G 结尾）并按回车执行，输入 help 查看内置命令。\n\n"
        }
        "Copy output" => "复制输出",
        "Clear" => "清屏",
        "Running…" => "正在执行…",
        "Type SQL or 'help' and press Enter…" => "输入 SQL 或 help 后按回车执行…",
        "Connection is offline" => "连接已断开",
        _ => text,
    }
}

macro_rules! msg {
    ($english:literal, $chinese:literal $(, $arg:expr)* $(,)?) => {
        if $crate::ui::locale::chinese() {
            format!($chinese $(, $arg)*)
        } else {
            format!($english $(, $arg)*)
        }
    };
}

pub(super) use msg;
