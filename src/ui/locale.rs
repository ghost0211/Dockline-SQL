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
        "Ctrl+Enter · Connect and run selection or statement at cursor" => {
            "Ctrl+Enter · 自动连接并执行选中内容或光标所在语句"
        }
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
        "Ctrl+Shift+Enter · Connect and run entire tab" => {
            "Ctrl+Shift+Enter · 自动连接并执行整页脚本"
        }
        "Connect and run Visual EXPLAIN (FORMAT=JSON & ANALYZE)" => {
            "自动连接并执行可视化 EXPLAIN (FORMAT=JSON & ANALYZE)"
        }
        "A query is already running on this connection." => "当前连接正在执行其他查询，请稍候。",
        "Select a MySQL connection first." => "请先选择一个 MySQL 连接。",
        "Search schemas & objects…" => "搜索库、表、例程与对象…",
        "Searching objects…" => "正在搜索全库对象…",
        "No matching objects" => "未找到匹配的对象",
        "Filter loaded objects" => "筛选已加载的对象",
        "Filter query history…" => "筛选查询历史…",
        "Filter rows…" => "筛选结果行…",
        "Find" => "查找",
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
        "Server monitor" => "服务器监控",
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
        "Tools" => "工具",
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
        "Highlight matching identifiers" => "同步高亮相同标识符与变量",
        "Highlight other occurrences of the selected parameter, variable, or identifier" => {
            "选中或定位到参数、变量或标识符时，同步高亮例程或 SQL 中的其他相同项"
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
        "Reset column order" => "重置列顺序",
        "Active sessions" => "活动会话",
        "All categories" => "全部分类",
        "Charset" => "字符集与排序规则",
        "Memory & cache" => "内存与缓存",
        "Logs & binlog" => "日志与主从复制",
        "Timeouts" => "超时设置",
        "SQL & security" => "SQL 模式与安全",
        "Manual" => "手动刷新",
        "Export table to CSV / Excel / JSON" => "将当前列表导出为 CSV / Excel / JSON",
        "Auto-refresh" => "定时刷新",
        "Updated just now" => "刚刚更新",
        "Reconnect to this server in the sidebar to inspect live diagnostics." => {
            "请在左侧栏重新连接此服务器，以查看实时监控信息。"
        }
        "Loading active sessions…" => "正在加载活动会话…",
        "Could not load active sessions" => "无法加载活动会话",
        "Filter by user, host, db, state, SQL…" => "按用户、主机、库名、状态或 SQL 筛选…",
        "Hide Sleep" => "隐藏休眠会话",
        "Kill query" => "终止查询",
        "Kill session" => "断开连接",
        "Cannot terminate current connection" => "无法终止当前客户端自身连接",
        "Disabled on read-only connections" => "只读连接已禁止修改操作",
        "Stop the running query on this thread (KILL QUERY)" => {
            "中止该线程正在执行的语句，保留连接（KILL QUERY）"
        }
        "Terminate this MySQL client connection (KILL)" => "强制断开该 MySQL 客户端连接（KILL）",
        "Confirm" => "确认",
        "ID" => "线程 ID",
        "User" => "用户",
        "Command" => "命令",
        "Time (s)" => "耗时 (秒)",
        "State" => "状态",
        "SQL / Info" => "正在执行的 SQL",
        "Kill query (KILL QUERY)" => "终止查询 (KILL QUERY)",
        "Kill session (KILL)" => "断开会话连接 (KILL)",
        "Inspect full SQL" => "查看完整 SQL",
        "Copy SQL" => "复制 SQL",
        "Copy process ID" => "复制线程 ID",
        "Loading server variables…" => "正在加载服务器变量…",
        "Could not load server variables" => "无法加载服务器变量",
        "Search variable name or value…" => "搜索变量名或当前值…",
        "Edit value…" => "修改变量值…",
        "Modify this MySQL variable dynamically (SET GLOBAL/SESSION)" => {
            "动态修改此 MySQL 系统变量（执行 SET GLOBAL / SESSION）"
        }
        "Variable name" => "变量名",
        "Value" => "当前值",
        "Inspect full value" => "查看完整值",
        "Copy variable name" => "复制变量名",
        "Copy SET statement" => "复制 SET 语句",
        "Loading server status…" => "正在加载服务器状态…",
        "Could not load server status" => "无法加载服务器状态",
        "Uptime" => "运行时长",
        "Queries" => "累计查询",
        "Slow queries" => "慢查询数",
        "Check slow log" => "建议排查慢日志",
        "Healthy" => "状态正常",
        "Network I/O" => "网络流量",
        "InnoDB buffer hit" => "InnoDB 缓冲池命中率",
        "Filter status metric name or value…" => "搜索状态指标名称或数值…",
        "Non-zero only" => "仅显示非零项",
        "Changed only" => "仅显示变化项",
        "Status metric" => "状态指标",
        "Delta / rate" => "变化量 / 速率",
        "No matching rows" => "没有匹配的数据",
        "Try clearing the search filter or changing the active toggle." => {
            "请清空搜索关键字或调整上方筛选开关。"
        }
        "Executing…" => "正在执行…",
        "Type SQL or 'help' (Enter to run, Shift+Enter newline)" => {
            "输入 SQL 或 help（Enter 执行，Shift+Enter 换行）"
        }
        "SQL formatting" => "SQL 格式化",
        "UPPERCASE" => "全部大写",
        "lowercase" => "全部小写",
        "Preserve original" => "保持原样",
        "Trailing (col,)" => "行尾逗号 (col,)",
        "Leading (, col)" => "行首逗号 (, col)",
        "Each item on new line" => "每项独占一行并缩进",
        "First item after keyword" => "首项紧跟关键词",
        "Keep inline" => "保持单行紧凑",
        "Keywords & list layout" => "关键词与列表排版",
        "Keyword casing" => "关键词大小写",
        "How SQL keywords and data types are cased on Ctrl+Shift+F" => {
            "执行 Ctrl+Shift+F 格式化时 SQL 关键词与数据类型的大小写风格"
        }
        "Spaces per indentation level used by SQL Formatter" => {
            "SQL 格式化器每层缩进使用的空格数量"
        }
        "SELECT / SET column layout" => "SELECT / SET 列排版方式",
        "Choose whether column lists wrap onto indented lines or stay inline" => {
            "决定查询字段与 UPDATE SET 列表是逐行换行缩进还是保持单行"
        }
        "Comma placement" => "换行逗号位置",
        "Place commas at the end or start of wrapped list lines" => {
            "控制多行列项换行时逗号放在上一行末尾还是下一行开头"
        }
        "Clauses & expressions" => "子句与表达式细节",
        "Line break before AND / OR" => "AND / OR 条件自动换行",
        "Put AND / OR conditions on indented lines (preserves BETWEEN ... AND)" => {
            "在 WHERE / HAVING / ON 中将 AND / OR 换行缩进（自动保留 BETWEEN ... AND）"
        }
        "Indent JOIN ON on a new line" => "JOIN ON 单独换行缩进",
        "Place JOIN ON conditions on an indented line beneath JOIN" => {
            "将 JOIN 的关联条件 ON 换行并缩进一级显示"
        }
        "Wrap GROUP BY and ORDER BY columns" => "GROUP BY / ORDER BY 字段换行",
        "Place each GROUP BY / ORDER BY item on its own indented line" => {
            "将 GROUP BY 与 ORDER BY 的每个排序/分组字段单独换行缩进"
        }
        "Format CASE WHEN expressions" => "格式化 CASE WHEN 表达式",
        "Indent WHEN, ELSE, and END branches across multiple lines" => {
            "将 CASE WHEN / ELSE / END 各分支分层换行缩进"
        }
        "Indent CTEs and subqueries" => "CTE 与子查询换行缩进",
        "Wrap and indent parenthesized SELECT subqueries and WITH clauses" => {
            "对括号包裹的 SELECT 子查询与 WITH 公共表表达式进行多行缩进"
        }
        "Spaces around operators" => "运算符两侧加空格",
        "Insert spaces around =, >=, !=, +, -, *, and /" => {
            "在 =、>=、!=、+、-、*、/ 等二元运算符两侧自动插入空格"
        }
        "Blank lines between statements" => "多条语句间的空行数",
        "Empty lines inserted after semicolons between queries" => {
            "多条 SQL 语句分号之间保留的空行数量"
        }
        "Live preview" => "实时预览效果",
        "Copy metric name" => "复制指标名称",
        "Output literal NULL instead of empty cells in CSV / Excel" => {
            "在 CSV / Excel 导出中将 NULL 输出为文本 NULL 而非空白单元格"
        }
        "SQL ERROR" => "SQL 执行错误",
        "Database already exists" => "数据库已存在",
        "Use CREATE DATABASE IF NOT EXISTS or choose another database name." => {
            "请使用 CREATE DATABASE IF NOT EXISTS，或更换其他数据库名称。"
        }
        "Database does not exist" => "数据库不存在",
        "Verify the schema name or use DROP DATABASE IF EXISTS." => {
            "请核对数据库名称，或使用 DROP DATABASE IF EXISTS。"
        }
        "Access denied" => "访问被拒绝",
        "Check the username, password, client host, and privileges for this server." => {
            "请检查用户名、密码、客户端允许主机以及当前账号权限。"
        }
        "No database selected" => "未选择当前数据库",
        "Double-click or right-click a database in the sidebar to set it active, or run USE `schema`;" => {
            "请在左侧栏右键目标库设为当前数据库，或在 SQL 前添加 USE `库名`;。"
        }
        "Column cannot be NULL" => "字段不允许为 NULL",
        "Provide a non-NULL value for this column or allow NULL in the table definition." => {
            "请为该字段提供非空值，或在表结构中允许该列为空。"
        }
        "Unknown database" => "未知数据库",
        "Refresh the sidebar and verify the schema name spelling." => {
            "请刷新左侧栏并核对数据库名称拼写。"
        }
        "Table already exists" => "数据表已存在",
        "Use CREATE TABLE IF NOT EXISTS or import into the existing table instead." => {
            "请使用 CREATE TABLE IF NOT EXISTS，或改用「导入已有表」模式。"
        }
        "Table or view does not exist" => "表或视图不存在",
        "Check the active database and verify table spelling and case sensitivity." => {
            "请确认当前活动数据库是否正确，并检查表名拼写与大小写。"
        }
        "Ambiguous column name" => "列名存在歧义",
        "Qualify the column with its table name or alias (for example `u.id`)." => {
            "多表查询存在同名列，请使用表名或别名限定字段（例如 `u.id`）。"
        }
        "Unknown column" => "未知字段名",
        "Check the column spelling and make sure the right table or alias is referenced." => {
            "请检查字段拼写，并确认所属表名或别名是否正确。"
        }
        "GROUP BY expression error (ONLY_FULL_GROUP_BY)" => {
            "GROUP BY 表达式不合规 (ONLY_FULL_GROUP_BY)"
        }
        "Include non-aggregated SELECT columns in GROUP BY or wrap them in an aggregate function such as ANY_VALUE()." => {
            "请将 SELECT 中的非聚合列加入 GROUP BY，或使用 ANY_VALUE() 等聚合函数包裹。"
        }
        "Duplicate column name" => "存在重复列名",
        "Choose a unique column name or alias in this table or query." => {
            "请为当前表或查询中的重复列指定唯一名称或别名。"
        }
        "Duplicate key value" => "主键或唯一键冲突",
        "A row with this primary or unique key already exists. Update the key or use INSERT IGNORE / ON DUPLICATE KEY UPDATE." => {
            "目标表中已存在相同主键或唯一索引值，可修改键值或改用 INSERT IGNORE / ON DUPLICATE KEY UPDATE。"
        }
        "SQL syntax error" => "SQL 语法错误",
        "Inspect the SQL near the quoted fragment and line number for missing commas, quotes, parentheses, or reserved words." => {
            "请重点检查提示片段与行号附近是否缺少逗号、引号、括号，或未用反引号包裹保留字。"
        }
        "No tables used" => "未指定数据表",
        "Specify a table in FROM when using SELECT *, or select explicit expressions instead (for example SELECT 1 FROM DUAL)." => {
            "使用 SELECT * 时必须在 FROM 中指定实际数据表，或改写为明确表达式（例如 SELECT 1 FROM DUAL）。"
        }
        "Invalid use of group function" => "聚合函数使用位置错误",
        "Aggregate functions such as COUNT() or SUM() cannot be placed in WHERE; use HAVING instead." => {
            "COUNT()、SUM() 等聚合函数不能出现在 WHERE 条件中，请改用 HAVING。"
        }
        "Column count does not match value count" => "字段数量与值数量不匹配",
        "Make sure the number of values in VALUES (...) matches the listed target columns." => {
            "请检查 VALUES (...) 中的值个数是否与目标字段列表一致。"
        }
        "Insufficient privileges" => "权限不足",
        "Your MySQL account lacks permission for this operation. Ask an administrator to GRANT the required privilege." => {
            "当前 MySQL 账号缺少此操作权限，请联系管理员或在「用户与角色管理」中授予相应权限。"
        }
        "Lock wait timeout exceeded" => "锁等待超时",
        "Another session is holding a row or table lock. Check Active sessions (PROCESSLIST) or retry the statement." => {
            "其他会话正持有行锁或表锁，可打开「活动会话」排查阻塞进程或稍后重试。"
        }
        "Deadlock detected" => "检测到死锁",
        "MySQL rolled back this transaction due to conflicting lock order. Re-run the transaction." => {
            "因事务加锁顺序冲突已被 MySQL 自动回滚，请重新执行事务。"
        }
        "Numeric value out of range" => "数值超出范围",
        "The value exceeds the column's numeric type range. Widen the column type or check the input value." => {
            "写入数值超过字段类型允许范围，请核对数据或调大字段类型。"
        }
        "Data too long or truncated" => "数据超长或被截断",
        "The input value exceeds the column length or allowed ENUM/SET values." => {
            "输入内容超出字段最大长度限制，或不在 ENUM/SET 允许值范围内。"
        }
        "Server option or read-only restriction" => "服务端只读或安全选项限制",
        "The server is running in read-only mode or restricts this operation (such as secure_file_priv)." => {
            "MySQL 实例可能处于只读模式，或受 secure_file_priv 等服务端安全参数限制。"
        }
        "Incorrect date, time, or numeric value" => "日期、时间或数值格式错误",
        "Verify date/time format (YYYY-MM-DD HH:MM:SS) and numeric literals." => {
            "请检查日期时间格式（YYYY-MM-DD HH:MM:SS）及数字字面量是否合法。"
        }
        "Function or procedure does not exist" => "存储过程或函数不存在",
        "Check the routine name, schema prefix, and that there is no stray space before `(`." => {
            "请检查存储过程/函数名称与所属库名，并确认函数名与左括号之间没有多余空格。"
        }
        "Field has no default value" => "必填字段缺少默认值",
        "Supply a value for every NOT NULL column without a DEFAULT value." => {
            "请为所有无默认值的 NOT NULL 字段提供值。"
        }
        "Incorrect string or encoding value" => "字符串字符集不兼容",
        "The column charset may not support these characters (e.g., emoji requires utf8mb4)." => {
            "目标列字符集可能不支持当前字符（如 Emoji 表情需要 utf8mb4）。"
        }
        "Foreign key constraint violation" => "违反外键约束",
        "Referenced parent or child rows violate a foreign key rule. Update related rows first." => {
            "关联父表或子表记录不满足外键约束，请先处理关联数据。"
        }
        "Cannot connect to MySQL server" => "无法连接到 MySQL 服务器",
        "Verify the host, port, firewall, SSH tunnel, and that MySQL is running." => {
            "请检查主机地址、端口、防火墙、SSH 隧道配置及 MySQL 服务运行状态。"
        }
        "Connection to MySQL server lost" => "与 MySQL 服务器连接中断",
        "The server closed the connection or query exceeded wait_timeout / max_allowed_packet. Reconnect and retry." => {
            "连接可能已超时断开或数据包超过 max_allowed_packet，请重新连接后重试。"
        }
        "Invalid JSON document" => "JSON 格式无效",
        "Validate that the JSON string uses double-quoted keys and valid JSON syntax." => {
            "请确认 JSON 文本键名使用双引号且符合标准 JSON 语法。"
        }
        "Fonts" => "字体设置",
        "SQL editor font" => "SQL 编辑器字体",
        "Default: Sarasa Term SC (auto-fallback if not installed)" => {
            "默认启用 Sarasa Term SC（未安装时自动回退系统等宽字体）"
        }
        "CLI console font" => "命令行窗口字体",
        "Monospace font for the interactive MySQL console" => {
            "MySQL 交互式命令行窗口使用的等宽字体"
        }
        "Query results font" => "查询结果字体",
        "Font used for query result grid cells and SQL errors" => {
            "结果表格单元格与 SQL 错误详情使用的字体"
        }
        "Interface font" => "界面字体",
        "UI font for menus, sidebar, dialogs, and labels" => {
            "菜单、侧边栏、弹窗及界面标签使用的字体"
        }
        "Sync editor font to console & results" => "编辑器字体一键同步到命令行与查询结果",
        "Choose custom font file (.ttf / .otf / .ttc)" => {
            "浏览并选择自定义字体文件 (.ttf / .otf / .ttc)"
        }
        "Font files" => "字体文件",
        "System default" => "跟随系统默认",
        "if installed" => "若已安装",
        "Users & roles" => "用户与角色管理",
        "New role" => "新建角色",
        "New user" => "新建用户",
        "Reconnect to this server to manage users and roles." => {
            "请重新连接服务器后再管理用户与角色。"
        }
        "Loading users and roles…" => "正在加载用户与角色列表…",
        "Could not load MySQL accounts" => "无法加载 MySQL 账号列表",
        "Search user or host…" => "搜索用户名、角色名或主机…",
        "Role" => "角色",
        "Locked" => "已锁定",
        "Active" => "正常",
        "Create new MySQL user" => "新建 MySQL 用户",
        "Create new MySQL role" => "新建 MySQL 角色",
        "Auth plugin" => "认证插件",
        "Server default" => "服务器默认",
        "Create locked" => "创建时锁定账号",
        "Create user" => "创建用户",
        "Role name" => "角色名",
        "Create role" => "创建角色",
        "Select a user or role" => "请选择一个用户或角色",
        "Choose an account on the left to inspect grants, manage roles, or modify privileges." => {
            "在左侧列表中选择一个账号，查看 SHOW GRANTS 权限、分配角色或授予/撤销权限。"
        }
        "Password expired" => "密码已过期",
        "Change password…" => "修改密码…",
        "Unlock account" => "解锁账号",
        "Lock account" => "锁定账号",
        "Drop role" => "删除角色",
        "Drop user" => "删除用户",
        "New password" => "新密码",
        "Role assignments" => "角色分配",
        "Members with this role" => "拥有此角色的成员",
        "No users currently assigned to this role." => "当前尚无用户被授予此角色。",
        "Click to revoke role from user" => "点击从该用户撤销此角色",
        "No roles assigned to this user." => "当前尚未为此用户分配任何角色。",
        "Click to revoke this role" => "点击撤销该角色",
        "Select role…" => "选择要分配的角色…",
        "Assign role" => "分配角色",
        "Set default roles = ALL" => "设为默认激活全部角色",
        "Current grants (SHOW GRANTS)" => "当前权限明细 (SHOW GRANTS)",
        "Loading grants…" => "正在加载权限…",
        "Copy grants" => "复制全部权限语句",
        "Grant or revoke privileges" => "权限授予与撤销",
        "Target scope" => "作用范围",
        "Global (*.*)" => "全局 (*.*)",
        "Database (`db`.*)" => "指定数据库 (`db`.*)",
        "Table (`db`.`tbl`)" => "指定数据表 (`db`.`tbl`)",
        "Grant privileges" => "授予权限",
        "Revoke privileges" => "撤销权限",
        "Import data…" => "导入数据…",
        "Import data into table…" => "导入数据到此表…",
        "Import data" => "导入数据",
        "1. Source file (Excel / CSV)" => "1. 选择数据文件（Excel / CSV）",
        "Choose file…" => "选择文件…",
        "Excel & CSV files" => "Excel 与 CSV 文件",
        "Supports .xlsx, .xls, .csv, and .tsv files." => {
            "支持 .xlsx、.xls、.csv 与 .tsv 格式文件。"
        }
        "Worksheet" => "工作表",
        "Delimiter" => "分隔符",
        "Auto detect" => "自动识别",
        "Comma (,)" => "逗号 (,)",
        "Tab (\\t)" => "制表符 (Tab)",
        "Semicolon (;)" => "分号 (;)",
        "First row is header" => "首行作为列名",
        "Empty cells as NULL" => "空单元格视为 NULL",
        "\"NULL\" as NULL" => "文本 \"NULL\" 视为 NULL",
        "2. Target table" => "2. 目标数据表",
        "Import into existing table" => "导入到已有表",
        "Create new table" => "导入并新建表",
        "Target table" => "目标表",
        "Mode" => "写入策略",
        "INSERT (append rows)" => "INSERT（追加写入）",
        "INSERT IGNORE (skip duplicates)" => "INSERT IGNORE（跳过主键冲突行）",
        "REPLACE INTO (overwrite matching keys)" => "REPLACE INTO（覆盖同主键记录）",
        "TRUNCATE + INSERT (replace all rows)" => "清空原表后写入（TRUNCATE + INSERT）",
        "Warning: TRUNCATE will erase all existing rows in the target table before importing." => {
            "注意：导入前将执行 TRUNCATE 清空目标表中的全部现有数据。"
        }
        "Continue on row errors (skip failed rows and report summary)" => {
            "遇到单行错误时继续导入（跳过失败行并汇总报错）"
        }
        "New table name" => "新表名称",
        "Add AUTO_INCREMENT primary key (id)" => "自动添加自增主键列 (id)",
        "Continue on row errors" => "遇错继续导入",
        "3. Column mapping" => "3. 字段映射",
        "Source column" => "源文件列",
        "Sample value" => "首行示例值",
        "Target column" => "目标表字段",
        "(Ignore)" => "（忽略此列）",
        "Select a target table to map columns." => "请先选择目标数据表以配置字段映射。",
        "Loading target table columns…" => "正在读取目标表字段…",
        "3. New table columns (auto-inferred)" => "3. 新表字段定义（已自动推断类型）",
        "Use" => "导入",
        "Column name" => "字段名",
        "MySQL type" => "MySQL 类型",
        "Data preview (first 5 rows)" => "数据预览（前 5 行）",
        "Start import" => "开始导入",
        "Import task stopped unexpectedly." => "导入任务意外中断。",
        "Select a target database and table." => "请选择目标数据库和数据表。",
        "Map at least one source column to a target column." => {
            "请至少将一个源列映射到目标表字段。"
        }
        "Click to select · Double-click to sort · Drag to reorder" => {
            "单击选中 · 双击排序 · 拖动调整列顺序"
        }
        "Nullable" => "允许 NULL",
        "Group" => "分组",
        "Optional (e.g. Development, Production)" => "选填（如：开发、测试、生产）",
        "Select…" => "选择…",
        "Ungrouped" => "未分组",
        "Note" => "备注",
        "Optional notes for this server (usage, owner, etc.)" => {
            "选填，记录该服务器用途、负责人等备注信息"
        }
        "Pin to top" => "置顶",
        "Unpin" => "取消置顶",
        "AI assistant" => "AI 助手",
        "AI assistant settings…" => "AI 助手设置…",
        "AI settings" => "AI 设置",
        "Open AI settings" => "打开 AI 设置",
        "Show AI assistant" => "显示 AI 助手栏",
        "Hide AI assistant" => "隐藏 AI 助手栏",
        "Show AI assistant (Ctrl+Shift+A)" => "显示 AI 助手栏 (Ctrl+Shift+A)",
        "Hide AI assistant (Ctrl+Shift+A)" => "隐藏 AI 助手栏 (Ctrl+Shift+A)",
        "Show AI assistant panel" => "显示右侧 AI 助手栏",
        "Display the collapsible AI SQL assistant on the right" => {
            "在主界面右侧显示可隐藏的 AI SQL 助手面板"
        }
        "Toggle AI assistant" => "显示 / 隐藏 AI 助手栏",
        "AI generate SQL" => "AI 生成 SQL",
        "AI generate SQL…" => "AI 生成 SQL…",
        "Ctrl+K · Generate SQL with AI in editor" => "Ctrl+K · 在编辑器内用自然语言直接生成 SQL",
        "Describe the SQL you want to generate (Enter to run, Esc to close)…" => {
            "用自然语言描述要生成的 SQL（Enter 生成，Esc 关闭）…"
        }
        "Generate" => "生成",
        "Generating…" => "正在生成…",
        "Stop" => "停止",
        "Insert at cursor" => "插入光标处",
        "Insert at cursor in bound SQL tab" => "插入到当前绑定标签的光标位置",
        "Replace selection" => "替换选区",
        "Replace selection in bound SQL tab" => "替换当前绑定标签中选中的 SQL",
        "Overwrite" => "覆盖标签",
        "Overwrite tab" => "覆盖当前标签",
        "Replace entire content of bound SQL tab" => "覆盖当前绑定 SQL 标签的全部内容",
        "New tab" => "新标签",
        "Run this SQL on the bound tab's connection" => "在当前绑定标签的连接上执行此 SQL",
        "Clear conversation" => "清空对话",
        "Direct API" => "直连 API",
        "Direct LLM API" => "直连大模型 API",
        "Local Agent CLI" => "本地 Agent CLI",
        "Local CLI Agent" => "本地 Agent CLI",
        "OpenAI compatible" => "OpenAI 兼容协议",
        "Anthropic Claude" => "Anthropic Claude",
        "Auto-follow" => "跟随活动标签",
        "Click to lock AI context to this tab or auto-follow the active tab" => {
            "点击锁定当前标签页，或切换回自动跟随当前活动标签"
        }
        "Draft" => "草稿镜像",
        "Copy backing file path" => "复制实体文件路径",
        "No connection bound" => "未绑定连接",
        "@ Tables" => "@ 参考表",
        "Expand tables in the active schema first" => "请先在左侧栏展开当前数据库的表列表",
        "Clear pinned tables" => "清空已选参考表",
        "Click to unpin table" => "点击移除此参考表",
        "Switch to a SQL query tab to bind file & schema context" => {
            "切换到 SQL 查询标签即可自动绑定实体文件与库表上下文"
        }
        "Explain selection" => "解释选中 SQL",
        "Explain SQL" => "解释当前 SQL",
        "Explain the selected SQL query clearly and point out any potential issues." => {
            "请清晰解释选中的 SQL 语句逻辑，并指出潜在的性能或正确性问题。"
        }
        "Explain the SQL query in the current tab clearly." => {
            "请清晰解释当前标签页中的 SQL 查询逻辑。"
        }
        "Optimize SQL" => "优化 SQL",
        "Optimize the SQL in the current tab for MySQL performance and indexing, and provide the improved SQL." => {
            "请从 MySQL 执行性能与索引利用角度优化当前标签页中的 SQL，并给出优化后的 SQL 语句。"
        }
        "Fix error" => "修复报错",
        "Analyze the latest MySQL error in the current tab and provide the fixed SQL." => {
            "请分析当前标签页最近一次 MySQL 报错原因，并给出修复后的完整 SQL。"
        }
        "Inline Ctrl+K" => "Ctrl+K 内联生成",
        "Open inline SQL generator inside the editor" => "在 SQL 编辑器顶部打开内联生成栏",
        "Ask AI to write, optimize, or explain SQL… (Enter to send, Shift+Enter for newline)" => {
            "输入需求让 AI 生成、优化或解释 SQL…（Enter 发送，Shift+Enter 换行）"
        }
        "Send" => "发送",
        "You" => "你",
        "Synced to tab" => "已同步至标签",
        "SQL AI Assistant" => "SQL AI 助手",
        "Generate, optimize, and debug MySQL queries using your active tab, backing .sql file, and loaded table schema." => {
            "自动携带当前活动标签、实体 .sql 文件路径与已加载的库表字段元数据，帮你生成、优化和排错 MySQL 语句。"
        }
        "No API key configured yet. Add an API key or switch to a local CLI agent (AGY / Codex / Pi)." => {
            "尚未配置 API Key。请前往 AI 设置填写 Key，或直接切换为本机已安装的 CLI Agent（AGY / Codex / Pi）。"
        }
        "No active query tab" => "无活动查询标签",
        "AI connection test stopped unexpectedly." => "AI 连接测试意外中断。",
        "AI request stopped unexpectedly." => "AI 请求意外中断。",
        "AI returned an empty response." => "AI 返回了空响应。",
        "AI updated the backing SQL file and reloaded the tab." => {
            "AI 已更新实体 SQL 文件并热重载到当前标签页。"
        }
        "Select a MySQL connection before running SQL." => "请先为该标签页选择一个 MySQL 连接。",
        "Connect to MySQL before running SQL." => "请先连接到 MySQL 再执行 SQL。",
        "AI engine & connection" => "AI 引擎与连接检测",
        "Backend engine" => "后端引擎",
        "Use direct LLM API or reuse a local CLI agent installed on this machine" => {
            "选择直连大模型 HTTP API，或复用本机已安装的命令行 Agent"
        }
        "Detected local agents:" => "本机已检测到的 Agent：",
        "Test AI connection" => "测试 AI 连接",
        "Quick provider presets" => "主流服务商快速预设",
        "API protocol" => "API 协议",
        "OpenAI Chat Completions or Anthropic Messages" => {
            "选择 OpenAI 兼容 Chat Completions 协议或 Anthropic Messages 协议"
        }
        "Base URL" => "接口地址 (Base URL)",
        "API endpoint root (e.g. https://api.deepseek.com/v1)" => {
            "大模型接口根地址（例如 https://api.deepseek.com/v1）"
        }
        "Model" => "模型名称",
        "Model identifier sent to the API" => "发送给 API 接口的 model 参数值",
        "API Key" => "API Key",
        "Stored encrypted in Windows Credential Manager (never plaintext)" => {
            "加密存储在 Windows 凭据管理器中，绝不明文写入配置文件"
        }
        "Show" => "显示",
        "Hide" => "隐藏",
        "Optional for local Ollama" => "本地 Ollama 可留空",
        "Temperature" => "采样温度 (Temperature)",
        "Lower values produce more deterministic SQL (0.0 – 2.0)" => {
            "数值越低生成的 SQL 越稳定准确（0.0 – 2.0）"
        }
        "CLI agent" => "本地命令行 Agent",
        "Reuse your existing local agent login, quota, and tools" => {
            "复用本机 Agent 已有登录态、额度与文件工具能力"
        }
        "Custom executable path" => "自定义可执行文件路径",
        "Leave blank for auto-detection" => "留空则自动扫描本机安装路径与 PATH",
        "Browse executable" => "浏览选择可执行文件",
        "Executables" => "可执行文件",
        "Auto-detect" => "自动检测",
        "Model override" => "指定模型（可选）",
        "Optional --model flag passed to the local CLI agent" => {
            "可选，作为 --model 参数传给本地 Agent"
        }
        "Use agent default" => "使用 Agent 默认模型",
        "Extra CLI arguments" => "附加命令行参数",
        "Optional whitespace-separated flags appended to the command" => {
            "可选，按空格分隔的额外参数，将附加到 Agent 命令末尾"
        }
        "Allow agent to edit active .sql file" => "允许 Agent 直接修改当前活动 .sql 文件",
        "When enabled, edits written to the tab's backing .sql file hot-reload into the editor (Ctrl+Z supported)" => {
            "启用后，Agent 对绑定实体文件的修改会自动热重载到标签页，并支持 Ctrl+Z 撤销"
        }
        "Context & active file bridge" => "上下文与实体文件桥接",
        "Include current tab SQL & selection" => "自动携带当前标签页 SQL 与选区",
        "Attach active editor SQL and selection automatically with each AI request" => {
            "每次发送 AI 请求时自动附带当前编辑器内容与选中片段"
        }
        "Include column comments in schema" => "附带字段备注 (COMMENT)",
        "Send MySQL column comments to improve business-term SQL generation" => {
            "将 MySQL 列备注一并发给 AI，大幅提升中文业务词汇转 SQL 的准确度"
        }
        "Max schema tables attached" => "最多附带表结构数量",
        "Upper limit of tables included in prompt metadata (1 – 50)" => {
            "单次请求最多注入多少张相关表的字段元数据（1 – 50）"
        }
        "Auto-save .sql file after applying AI SQL" => "应用 AI 生成的 SQL 后自动保存文件",
        "Automatically save changes to disk when applying AI SQL on a saved file tab" => {
            "当标签页已绑定本地 .sql 文件时，点击插入/覆盖后自动写入磁盘"
        }
        "Custom system prompt" => "自定义系统提示词 (System Prompt)",
        "Optional extra rules (e.g. naming conventions, MySQL 8 idioms, business prefixes)" => {
            "选填，可补充团队 SQL 规范、常用业务口径或字段约定"
        }
        "Active context manifest:" => "活动上下文清单：",
        "Copy path" => "复制路径",
        "Re-detect" => "重新检测",
        "Auto-detect models from the local CLI agent, or type a custom model ID" => {
            "自动从本地 CLI Agent 读取可用模型与规格，也可手动输入模型 ID"
        }
        "Auto-fetch models via GET /models, or type a custom model ID" => {
            "自动通过 GET /models 拉取可用模型与信息，也可手动输入模型 ID"
        }
        "Control reasoning / thinking depth (also switchable below the AI input box)" => {
            "控制模型推理思考深度（在 AI 对话输入框下方也可随时切换）"
        }
        "Default model" => "默认模型",
        "Fetch models" => "获取模型列表",
        "Fetching available models…" => "正在自动获取模型列表…",
        "Fetching models…" => "正在加载模型…",
        "File edit on" => "允许改文件",
        "Filter models…" => "搜索筛选模型…",
        "Model list not loaded yet" => "尚未加载模型列表",
        "No matching models" => "没有匹配的模型",
        "Refresh model list" => "刷新模型列表",
        "Select model…" => "选择模型…",
        "Thinking effort" => "思考档位",
        "Thinking effort: Auto (use model / agent default)" => {
            "思考档位：自动（使用模型或 Agent 默认档位）"
        }
        "Auto (default)" => "自动（默认）",
        "Auto" => "自动",
        "Off" => "关闭",
        "Minimal" => "极低",
        "Low" => "低",
        "Medium" => "中",
        "High" => "高",
        "XHigh" => "极高",
        "Max" => "最大",
        "Thinking" => "思考过程",
        "Thinking…" => "正在思考…",
        "Thinking process" => "思考过程",
        "Done" => "完成",
        "Failed" => "失败",
        "Tool output" => "工具输出",
        "Waiting for API response…" => "正在等待 API 响应…",
        "Starting Codex CLI…" => "正在启动 Codex CLI…",
        "Starting AGY CLI…" => "正在启动 AGY CLI…",
        "Starting Pi CLI…" => "正在启动 Pi CLI…",
        "Codex session started…" => "Codex 会话已启动…",
        "AGY session started…" => "AGY 会话已启动…",
        "Pi session started…" => "Pi 会话已启动…",
        "Connect to MySQL before dropping Excel/CSV files to import." => {
            "请先连接 MySQL 再拖入 Excel/CSV 文件进行导入。"
        }
        "Folders cannot be dropped directly. Drop .sql, .csv, or Excel files." => {
            "不支持直接拖入文件夹，请拖入 .sql、.csv 或 Excel 文件。"
        }
        "Drop files to open" => "松开鼠标以打开文件",
        "Supports .sql scripts and .csv / .tsv / .xlsx / .xls import" => {
            "支持打开 .sql 脚本文件，以及 .csv / .tsv / .xlsx / .xls 数据导入"
        }
        "Saved" => "已保存",
        "Unsaved" => "未保存",
        "Unsaved draft" => "临时草稿",
        "Unsaved changes · Ctrl+S to save" => "有未保存更改 · 按 Ctrl+S 保存",
        "Scratch query (not saved to disk) · Ctrl+S to save" => {
            "临时查询，尚未保存到本地文件 · 按 Ctrl+S 保存"
        }
        "Select complete SQL tokens to format." => "请选中完整的 SQL 词法片段再格式化。",
        "Close the quote or comment before formatting." => "格式化前请先闭合引号或注释。",
        "Select a SQL statement inside this script to format it." => {
            "请选中脚本中的单条 SQL 语句再格式化。"
        }
        "Unclosed quoted text or block comment" => "存在未闭合的引号或块注释",
        "Unexpected closing parenthesis" => "多余的右括号",
        "Missing closing parenthesis" => "缺少右括号",
        "Expected an expression after SELECT" => "SELECT 后缺少表达式",
        "Connection:" => "连接：",
        "User:" => "用户：",
        "TLS / SSH:" => "TLS / SSH：",
        "Direct" => "直连",
        "Server version:" => "服务器版本：",
        "Connection ID:" => "连接 ID：",
        "Session state:" => "会话状态：",
        "Active schema:" => "当前库：",
        "(none)" => "（无）",
        "Auto (UTF-8 / GBK)" => "自动识别（UTF-8 / GBK）",
        "Encoding" => "文件编码",
        "Warning: existing rows in the target table will be cleared before importing (wrapped in a transaction when enabled)." => {
            "警告：导入前将清空目标表已有数据（启用事务包裹时可在失败或取消时回滚）。"
        }
        "Wrap in transaction (roll back on failure or cancel)" => {
            "启用事务包裹（失败或取消时全部回滚）"
        }
        "Wrap in transaction" => "启用事务包裹",
        "Cancel import" => "取消导入",
        "Failed to load file in background." => "后台加载文件失败。",
        "Truncated values (> 64 KiB) cannot be edited inline." => {
            "超过 64 KiB 的截断值不支持内联编辑。"
        }
        "Binary / BLOB values cannot be edited inline." => "二进制 / BLOB 值不支持内联编辑。",
        "Select a cell to edit." => "请先选中一个单元格。",
        "Revert cell edit" => "撤销该单元格修改",
        "Edit GLOBAL value…" => "修改 GLOBAL 变量值…",
        "Modify this MySQL GLOBAL variable dynamically (SET GLOBAL)" => {
            "动态修改此 MySQL 全局变量（执行 SET GLOBAL）"
        }
        "SESSION variables are read-only here (use SET SESSION in a query tab)" => {
            "此处仅查看 SESSION 变量（如需修改请在查询标签页中执行 SET SESSION）"
        }
        "Close tab with staged table edits?" => "关闭包含未提交表修改的标签页？",
        "Pending inline table edits have not been applied and will be discarded." => {
            "暂存的单元格修改尚未提交，关闭后将会丢弃。"
        }
        "Open transactions will be rolled back, unsaved edits discarded, and all sessions closed." => {
            "未提交的事务将自动回滚，未保存的修改将被丢弃，所有会话都将关闭。"
        }
        "Uncommitted transaction" => "存在未提交事务",
        "Rollback & disconnect" => "回滚并断开",
        "PRODUCTION" => "生产环境",
        "Confirm production change" => "确认生产环境变更",
        "Confirm sending context to remote AI" => "确认发送上下文到远程 AI",
        "Continue & remember" => "同意并记住",
        "PRODUCTION connection: all statements run inside a transaction with row-count verification, and roll back on any mismatch." => {
            "生产环境连接：所有变更语句将在事务内执行并逐条校验受影响行数，若不匹配将自动回滚。"
        }
        "Verify the SQL statements before applying changes to MySQL (runs atomically in a transaction)." => {
            "提交前请核对生成的 SQL 语句（将在事务中原子执行并校验受影响行数）。"
        }
        "Exporting loaded view in background… Note: cells > 64 KiB are truncated (use Full query export for complete values)." => {
            "正在后台导出当前视图… 注意：超过 64 KiB 的单元格已截断（完整导出请选择全量查询导出）。"
        }
        "Exporting results in background…" => "正在后台导出结果…",
        "Connection is busy or offline. Finish the active query before applying table edits." => {
            "当前连接繁忙或已断开，请等待活动查询完成后再提交表修改。"
        }
        "Commit or roll back the open transaction on this connection before applying inline table edits." => {
            "该连接存在未提交事务，请先 Commit 或 Rollback 后再提交表内联修改。"
        }
        "Applying table changes…" => "正在事务中提交表修改…",
        "Tab was edited while AI was running; agent changes were not auto-applied to avoid overwriting your edits:" => {
            "AI 运行期间当前标签页已被手动修改，为避免覆盖您的内容未自动应用，以下为 Agent 生成的 SQL："
        }
        "Tab changed while AI was running; review the proposed SQL in the AI panel." => {
            "AI 运行期间当前标签页内容已变化，请在 AI 面板查看建议的 SQL。"
        }
        "AI updated and saved the SQL file." => "AI 已更新并保存该 SQL 文件。",
        "AI updated the tab buffer (save with Ctrl+S to write to disk)." => {
            "AI 已更新当前标签页内容（按 Ctrl+S 保存到磁盘）。"
        }
        "Target cell is no longer present in the loaded grid." => {
            "目标单元格已不在当前加载的数据网格中。"
        }
        "Cannot edit a truncated value (> 64 KiB) inline without risking data loss." => {
            "无法内联编辑已截断的值（> 64 KiB），以免造成数据丢失。"
        }
        "Binary / BLOB columns cannot be edited inline." => "二进制 / BLOB 列不支持内联编辑。",
        "This table has no primary key; inline updates require a primary key." => {
            "该表没有主键，无法安全执行内联更新。"
        }
        "Row primary key is truncated or unavailable; cannot stage edit safely." => {
            "当前行主键值被截断或不可用，无法安全暂存编辑。"
        }
        "This table has no primary key; deletes require a primary key." => {
            "该表没有主键，无法安全执行删除。"
        }
        "Row primary key is truncated or unavailable; cannot stage delete safely." => {
            "当前行主键值被截断或不可用，无法安全暂存删除。"
        }
        "Original row primary key is no longer valid." => "原始行主键值已失效。",
        "Loaded rows changed after staging edits; discard and re-apply to avoid updating the wrong row." => {
            "暂存修改后数据网格已发生变化，请放弃修改并刷新后重试，以避免误改其他行。"
        }
        "Primary key column is no longer present in the result set." => {
            "主键列已不在当前结果集中。"
        }
        "Cannot match a truncated primary key value safely." => "无法安全匹配被截断的主键值。",
        "Edited column is no longer present in the result set." => "被编辑的列已不在当前结果集中。",
        "Cut  ·  Ctrl+X" => "剪切  ·  Ctrl+X",
        "Copy  ·  Ctrl+C" => "复制  ·  Ctrl+C",
        "Paste  ·  Ctrl+V" => "粘贴  ·  Ctrl+V",
        "Delete" => "删除",
        "Select all  ·  Ctrl+A" => "全选  ·  Ctrl+A",
        "Undo  ·  Ctrl+Z" => "撤销  ·  Ctrl+Z",
        "Redo  ·  Ctrl+Y" => "重做  ·  Ctrl+Y",
        "Run selected SQL  ·  Ctrl+Enter" => "执行选中 SQL  ·  Ctrl+Enter",
        "Ask AI  ·  Ctrl+K" => "询问 AI  ·  Ctrl+K",
        "Visual EXPLAIN (JSON)" => "可视化执行计划 (EXPLAIN JSON)",
        "Save as snippet…" => "保存为代码片段…",
        "Online" => "在线",
        "Offline" => "离线",
        "In transaction" => "事务中",
        "Quick open (tables, snippets, tabs)…" => "全局快速跳转（表、片段、标签页）…",
        "Quick open (tables, snippets, tabs)" => "全局快速跳转（表、片段、标签页）",
        "Command palette…" => "命令面板…",
        "Command palette" => "命令面板",
        "Saved queries & snippets…" => "收藏查询与 SQL 片段…",
        "Saved queries & snippets" => "收藏查询与 SQL 片段",
        "Templates & parameterized SQL" => "SQL 模板与参数化查询",
        "Schema diff & migration…" => "结构对比与迁移 SQL…",
        "Schema Diff & Migration…" => "结构对比与迁移 SQL…",
        "Schema Diff & Migration" => "库表结构对比与迁移 SQL",
        "Schema Diff" => "结构对比",
        "Compare two schemas and generate ALTER SQL" => "对比两个库表结构并自动生成 ALTER 迁移脚本",
        "SQL backup & large script restore…" => "SQL 备份导出与大脚本执行…",
        "SQL Backup & Large Script Runner…" => "SQL 备份导出与大脚本执行…",
        "SQL Backup & Large Script Runner" => "SQL 备份导出与大脚本执行器",
        "Dump schema/tables or stream big .sql files" => {
            "导出整库/多表 SQL 备份或流式执行大体积 .sql 脚本"
        }
        "Interactive table relationship canvas" => "交互式表关系图画布（支持拖拽、缩放与导出）",
        "Import Excel / CSV…" => "导入 Excel / CSV…",
        "Import / export saved connections…" => "导入 / 导出已保存的连接…",
        "Import / Export Saved Connections" => "导入 / 导出已保存的连接",
        "Import connections from Dockline JSON, DBeaver (data-sources.json), MySQL Workbench (connections.xml), or Navicat (.ncx). Exported JSON never includes passwords or credential IDs." => {
            "支持从 Dockline JSON、DBeaver (data-sources.json)、MySQL Workbench (connections.xml) 或 Navicat (.ncx) 导入连接；导出的 JSON 绝不包含密码与凭据 ID。"
        }
        "Import connections…" => "导入连接文件…",
        "Connection files" => "连接配置文件",
        "Export redacted JSON…" => "导出脱敏 JSON…",
        "Add MySQL server" => "添加新的 MySQL 服务器连接",
        "Switch to open tab" => "切换到已打开的标签页",
        "Search tables, views, routines, snippets, tabs, or commands…" => {
            "搜索数据表、视图、存储过程、片段、标签页或命令…"
        }
        "Type a command to execute…" => "输入要执行的命令名称…",
        "Commands" => "命令",
        "No matching items" => "没有匹配项",
        "Tab" => "标签",
        "Connection" => "连接",
        "New" => "新建",
        "Load starter templates" => "载入常用模板",
        "Title" => "标题",
        "Folder" => "分类文件夹",
        "Tags" => "标签",
        "Description" => "说明",
        "Also expose as SQL editor autocomplete snippet" => "同时作为 SQL 编辑器自动补全代码片段",
        "Tip: use :param_name or ${table_name} placeholders for runtime parameter prompts." => {
            "提示：使用 :param_name 或 ${table_name} 占位符可在执行/插入前弹窗填参。"
        }
        "Title and SQL are required." => "标题和 SQL 内容不能为空。",
        "Filter by title, folder, tag, or SQL…" => "按标题、分类、标签或 SQL 搜索…",
        "No saved queries yet. Click 'New' or right-click selected SQL in the editor to save." => {
            "尚未保存任何查询。点击右上角「新建」，或在编辑器右键选中 SQL 保存为片段。"
        }
        "Enter values for the named SQL parameters." => "请填写 SQL 命名参数的运行值：",
        "Auto quote" => "自动引号",
        "Run query" => "执行查询",
        "Insert into editor" => "插入编辑器",
        "Plan" => "执行计划",
        "Visual EXPLAIN (FORMAT=JSON & ANALYZE) with AI optimization" => {
            "可视化执行计划（EXPLAIN JSON / ANALYZE），支持一键交给 AI 优化"
        }
        "EXPLAIN JSON" => "EXPLAIN JSON",
        "EXPLAIN ANALYZE" => "EXPLAIN ANALYZE",
        "Executes the SELECT query on MySQL to measure actual runtime and row counts" => {
            "实际在 MySQL 上执行该 SELECT 语句，测量真实耗时与扫描行数"
        }
        "Raw output" => "原始输出",
        "Optimize with AI" => "一键 AI 优化",
        "Analyzing execution plan…" => "正在分析执行计划…",
        "EXPLAIN request ended unexpectedly." => "EXPLAIN 请求意外中断。",
        "Click 'EXPLAIN JSON' or 'EXPLAIN ANALYZE' (or press Ctrl+E) to inspect the visual execution plan." => {
            "点击上方「EXPLAIN JSON」或「EXPLAIN ANALYZE」查看可视化执行计划树与性能热点。"
        }
        "Detected performance hotspots" => "检测到潜在性能热点",
        "Source" => "源库",
        "Target" => "目标库",
        "Compare schemas" => "开始对比",
        "Ignore DEFINER" => "忽略 DEFINER",
        "Ignore AUTO_INCREMENT" => "忽略 AUTO_INCREMENT",
        "Ignore comments" => "忽略表/列注释",
        "Include DROP statements" => "包含 DROP 删除语句",
        "Open migration SQL in tab" => "在新标签打开迁移 SQL",
        "Loading source and target schema snapshots…" => "正在读取源库与目标库结构快照…",
        "Pick two connected schemas above and click Compare schemas to generate ALTER / CREATE migration SQL." => {
            "在上方选择两个已连接的数据库并点击「开始对比」，自动生成 ALTER / CREATE 迁移脚本。"
        }
        "Schemas are identical" => "两侧数据库结构一致",
        "No structural differences were found under the active diff options." => {
            "在当前对比选项下未发现任何结构差异。"
        }
        "Filter differences…" => "筛选差异对象…",
        "Generated migration SQL" => "生成的迁移 SQL",
        "Source snapshot channel closed." => "源库快照通道意外关闭。",
        "Target snapshot channel closed." => "目标库快照通道意外关闭。",
        "Export database / tables" => "导出库 / 多表 SQL 备份",
        "Run large SQL script" => "流式执行大 SQL 脚本",
        "Run large SQL script…" => "流式执行大 SQL 脚本…",
        "Backup schema (.sql)…" => "备份此数据库 (.sql)…",
        "Select all" => "全选",
        "Expand Tables in the sidebar or click Refresh if table list is not yet loaded." => {
            "正在加载数据表列表，如未显示可在侧栏展开该库的数据表节点。"
        }
        "Structure (DDL)" => "表结构 (DDL)",
        "Data (INSERT)" => "表数据 (INSERT)",
        "DROP IF EXISTS" => "包含 DROP IF EXISTS",
        "Disable FK checks" => "关闭外键检查",
        "Procedures & Functions" => "存储过程与函数",
        "Backup cancelled." => "备份导出已取消。",
        "Read-only connection: SQL script restore is disabled." => {
            "只读连接：已禁止执行 SQL 恢复脚本。"
        }
        "WARNING: Target is a PRODUCTION connection. Verify the SQL script carefully before running." => {
            "警告：目标为生产环境连接，执行大脚本前请仔细核对 SQL 内容。"
        }
        "Choose .sql file…" => "选择 .sql 文件…",
        "Streams large .sql dump files directly to MySQL without loading into memory." => {
            "按流式分块直接向 MySQL 执行大体积 .sql 备份文件，无需整文件载入内存。"
        }
        "Wrap in transaction (for pure DML scripts)" => "事务包裹（适用于纯 DML 脚本）",
        "Continue on statement errors" => "遇单条报错继续执行",
        "Export SQL…" => "导出 SQL 备份…",
        "Execute script" => "开始执行脚本",
        "ER Diagram" => "ER 关系图",
        "Locate table…" => "搜索定位表…",
        "Inferred *_id relations" => "推断 *_id 逻辑外键",
        "Auto layout" => "自动排布",
        "Copy Mermaid" => "复制 Mermaid",
        "Copied Mermaid erDiagram to clipboard." => "已复制 Mermaid erDiagram 代码到剪贴板。",
        "Export SVG" => "导出 SVG",
        "Loading schema tables and foreign keys…" => "正在加载数据表字段与外键关系…",
        "ER metadata load stopped unexpectedly." => "ER 元数据加载意外中断。",
        "No tables in this schema" => "该数据库下暂无数据表",
        "Create tables first to visualize relationships." => "请先创建数据表再生成 ER 关系图。",
        "Connect to MySQL to open the ER diagram." => "请先连接 MySQL 再打开 ER 关系图。",
        "Shared" => "共享会话",
        "Dedicated…" => "独立会话连接中…",
        "This tab has its own independent MySQL connection & transaction state. Click to return to shared session." => {
            "当前标签页使用独立 MySQL 连接与独立事务状态，不阻塞其他标签页。点击切回共享会话。"
        }
        "Click to open an independent dedicated MySQL connection for this tab so queries/transactions do not block other tabs." => {
            "点击为当前标签页开启独立 MySQL 会话，长查询和事务不会阻塞同连接上的其他标签页。"
        }
        "Commit or roll back the open transaction on this dedicated session before closing it." => {
            "当前独立会话存在未提交事务，请先提交或回滚后再关闭独立会话。"
        }
        "Switched tab back to shared connection session." => "该标签页已切回共享连接会话。",
        "Connect to MySQL before opening a dedicated session." => "请先连接 MySQL 再开启独立会话。",
        "Opening dedicated MySQL session for this tab…" => "正在为该标签页建立独立 MySQL 会话…",
        "The dedicated session ended. Re-enable or run on the shared session." => {
            "该标签页的独立会话已断开，请重新开启或切回共享会话执行。"
        }
        "Running on dedicated session…" => "正在独立会话上执行查询…",
        "Chart" => "图表",
        "Bar chart" => "柱状图",
        "Line chart" => "折线图",
        "Pie chart" => "饼图",
        "X / Label" => "X 轴 / 标签列",
        "Y / Value" => "Y 轴 / 数值列",
        "Max items" => "最大点数",
        "No data to visualize." => "暂无可供可视化的数据。",
        "No tabular result to chart" => "当前无可供绘图的表格结果",
        "Run a SELECT query with numeric columns to visualize Bar, Line, or Pie charts." => {
            "执行包含数值列的 SELECT 查询即可切换为柱状图、折线图或饼图。"
        }
        "Diff" => "对比",
        "Compare this result grid against the pinned baseline" => {
            "将当前结果集与已固定的基准结果逐行对比"
        }
        "Pin this result grid as diff baseline" => "将当前结果集固定为对比基准",
        "Pin a result set as baseline first, then compare with another result." => {
            "请先点击图钉图标固定一份基准结果集，再与其他结果集进行对比。"
        }
        "Compare 2 selected rows" => "对比选中的 2 行",
        "Row comparison" => "双行字段差异对比",
        "Result set comparison" => "结果集差异对比",
        "Masked" => "已脱敏",
        "Unmasked" => "已显明文",
        "Sensitive column masking active on this connection. Click to toggle temporary reveal for this tab." => {
            "当前连接已启用敏感列自动脱敏保护。点击可临时切换当前标签页的明文显示。"
        }
        "Toggle sensitive column masking for this tab" => "切换当前标签页的敏感列脱敏显示",
        "Sensitive data masking" => "敏感数据脱敏保护",
        "Mask sensitive columns in result grids" => "在查询结果网格中自动脱敏敏感字段",
        "Automatically obscure matching column names (phone, email, password, token, id_card, etc.)" => {
            "自动遮蔽命中敏感关键词的列值（如手机号、邮箱、密码、Token、身份证号等）"
        }
        "Apply on Production and read-only connections only" => "仅对生产环境与只读连接生效",
        "Leave Development / default connections unmasked while protecting Production and Read-only tabs" => {
            "开发环境与默认连接保持原样，重点保护生产环境与只读连接的数据展示"
        }
        "Sensitive column keywords" => "敏感字段匹配关键词",
        "Comma-separated case-insensitive substrings" => "英文逗号分隔，不区分大小写的列名子串",
        "ProxyJump (-J)" => "多跳跳板机 (-J)",
        "Optional: user@bastion1,user@bastion2:2222" => "选填：user@jump1,user@jump2:2222",
        "SSH password / passphrase" => "SSH 密码 / 私钥口令",
        "Optional (uses OpenSSH SSH_ASKPASS)" => {
            "选填（通过 OpenSSH SSH_ASKPASS 安全传入，不落盘）"
        }
        "Allow user-approved read-only SQL probes" => "允许 AI 发起需人工确认的只读探测查询",
        "Let AI propose read-only EXPLAIN / SHOW / sample SELECT queries (max 20 rows) that run only after your explicit click" => {
            "允许 AI 在需要核实索引、表结构或样本数据时提出只读探测语句（最多 20 行），每次均需您点击确认后在只读事务中执行"
        }
        "READ-ONLY PROBE" => "只读探测请求",
        "Approve & run read-only probe" => "批准并执行只读探测",
        "Runs in a SET SESSION TRANSACTION READ ONLY connection (max 20 rows) and sends the result back to AI." => {
            "将在 SET SESSION TRANSACTION READ ONLY 独立连接中执行（最多返回 20 行），并将结果自动回传给 AI 继续分析。"
        }
        "Connect a tab to MySQL to run this probe." => {
            "请先为活动标签绑定在线 MySQL 连接再执行探测。"
        }
        "Running read-only database probe…" => "正在执行只读数据库探测…",
        "Read-only database probe ended unexpectedly." => "只读数据库探测意外中断。",
        "Select an online MySQL connection to run this probe." => "请先选择一个在线 MySQL 连接。",
        "Connect to MySQL before running a read-only probe." => "请先连接 MySQL 再执行只读探测。",
        "AI filter" => "AI 筛选",
        "Describe a filter in natural language to generate a SQL WHERE condition" => {
            "用自然语言描述筛选需求，由 AI 自动生成 MySQL WHERE 条件"
        }
        "e.g. orders from last 7 days with status paid and amount > 100" => {
            "例如：最近 7 天已支付且金额大于 100 的订单"
        }
        "Generate WHERE" => "生成 WHERE",
        "AI filter request stopped." => "AI 筛选生成意外中断。",
        "Connect to MySQL before running EXPLAIN." => "请先连接 MySQL 再分析执行计划。",
        "AI proposed a read-only database probe. Review and click Approve in the AI panel." => {
            "AI 提出了一条只读探测查询，请在右侧 AI 面板审核并点击批准执行。"
        }
        // Phase 1: Timeout, keepalive, history metadata, split editor, pinned results, record form
        "Timeout & keepalive" => "超时与保活",
        "Default (s)" => "默认(秒)",
        "Per-connection max_execution_time in seconds. Leave blank for global default, 0 for no limit." => {
            "按连接设置服务端 max_execution_time（秒）。留空继承全局默认，0 表示不限。"
        }
        "Ping" => "心跳",
        "Keepalive ping interval" => "保活心跳间隔",
        "Keepalive ping interval in seconds (0 disables)" => "空闲保活心跳间隔秒数（0 表示禁用）",
        "Send periodic ping on idle connections (0 disables)" => {
            "对空闲连接定期发送 ping 保活（0 表示禁用）"
        }
        "Auto-reconnect" => "自动重连",
        "Auto-reconnect idle connections" => "空闲断线自动重连",
        "Automatically reconnect and notify if the server drops an idle session" => {
            "空闲会话被服务端断开时自动重连并通知"
        }
        "Enter a query timeout between 0 (no limit) and 3600 seconds." => {
            "请输入 0（不限）到 3600 之间的查询超时秒数。"
        }
        "Query timeout (max_execution_time)" => "查询超时（max_execution_time）",
        "Query execution timeout (max_execution_time)" => "查询执行超时（max_execution_time）",
        "The statement exceeded the session max_execution_time limit. Increase the query timeout in the toolbar or optimize the query." => {
            "语句超过了会话的 max_execution_time 限制。请在工具栏调大超时时间或优化 SQL。"
        }
        "Per-tab server query timeout (SET SESSION max_execution_time)" => {
            "当前标签页服务端查询超时（SET SESSION max_execution_time）"
        }
        "Default (No limit)" => "默认（不限）",
        "No limit (0)" => "不限（0）",
        "No timeout" => "无超时",
        "No timeout*" => "无超时*",
        "Split" => "分屏",
        "Split ◫" => "左右分屏",
        "Split ⬓" => "上下分屏",
        "Single editor" => "单编辑器",
        "Split side by side" => "左右分屏",
        "Split top and bottom" => "上下分屏",
        "Primary SQL" => "主区 SQL",
        "Active pane" => "当前",
        "Split SQL" => "分屏 SQL",
        "Close split editor" => "关闭分屏编辑器",
        "Swap" => "互换",
        "Swap primary and split SQL" => "互换主编辑器与分屏 SQL",
        "Copy main" => "复制主区",
        "Copy SQL from primary editor into split pane" => "将主编辑器 SQL 复制到分屏面板",
        "Drag to resize split editors" => "拖动调整分屏编辑器比例",
        "Form" => "表单",
        "Grid" => "网格",
        "Single-record vertical form view" => "单行纵向表单视图",
        "First record" => "第一条记录",
        "Last record" => "最后一条记录",
        "Marked for DELETE" => "已标记删除",
        "Filter fields…" => "筛选字段…",
        "Copy record" => "复制整行",
        "Copy as JSON" => "复制为 JSON",
        "Copy as \\G vertical text" => "复制为 \\G 纵向文本",
        "Copy as SQL INSERT" => "复制为 SQL INSERT",
        "Undo delete" => "撤销删除",
        "Delete row" => "删除行",
        "Edited" => "已编辑",
        "Truncated (>64 KiB)" => "已截断（>64 KiB）",
        "Compact JSON" => "压缩 JSON",
        "Format JSON" => "格式化 JSON",
        "Revert" => "撤销",
        "No rows to display" => "暂无可显示的行",
        "Execute a query or adjust filters to inspect records in form view." => {
            "执行查询或调整筛选条件后，可在此以单行表单查看记录。"
        }
        "No matching fields" => "无匹配字段",
        "Try clearing the field filter." => "请尝试清空字段筛选条件。",
        "No tabular result for form view" => "当前没有可表单展示的结果集",
        "Run a SELECT query to inspect rows one record at a time." => {
            "运行 SELECT 查询即可按单行表单逐条查看字段。"
        }
        "Pin tab" => "固定标签",
        "Baseline" => "设为基准",
        "Keep this result in an independent tab so future queries will not overwrite it" => {
            "将当前结果集固定为独立结果标签，后续执行新查询不会被覆盖"
        }
        "Close pinned result tab" => "关闭固定结果标签",
        "Pinned result tab — subsequent queries will not overwrite it." => {
            "已固定为独立结果标签，后续执行查询不会覆盖该结果。"
        }
        "Filter SQL, connection, or schema…" => "按 SQL、连接或库名筛选…",
        "All connections" => "全部连接",
        "Succeeded" => "成功",
        "Errors" => "失败",
        "Error" => "错误",
        "EXPLAIN" => "执行计划",
        // Phase 2: Table maintenance & Monitor diagnostics
        "Locks & deadlocks" => "锁与死锁",
        "Slow / Top SQL" => "慢 SQL / Top SQL",
        "Tables & indexes" => "表空间与索引",
        "Replication & binlog" => "复制与 Binlog",
        "Maintenance" => "表维护",
        "Analyze table" => "分析表 (ANALYZE)",
        "Check table" => "检查表 (CHECK)",
        "Optimize table" => "优化表 (OPTIMIZE)",
        "Repair table" => "修复表 (REPAIR)",
        "Loading lock waits & InnoDB status…" => "正在加载锁等待与 InnoDB 状态…",
        "Could not load lock diagnostics" => "无法加载锁诊断信息",
        "Lock waits" => "锁等待",
        "Active blocked requests" => "当前被阻塞请求数",
        "Root blockers" => "根阻塞会话",
        "Sessions holding blocking locks" => "持有阻塞锁的源头会话",
        "Max wait time" => "最大等待时长",
        "Longest blocked wait" => "当前最长锁等待时间",
        "Latest deadlock" => "最近死锁",
        "Recorded" => "存在记录",
        "None" => "无",
        "From SHOW ENGINE INNODB STATUS" => "来自 SHOW ENGINE INNODB STATUS",
        "CONFIRM" => "确认",
        "Blocking chains" => "阻塞链视图",
        "KILL QUERY" => "中断语句",
        "KILL blocker" => "断开阻塞会话",
        "KILL blocking query" => "中断阻塞语句 (KILL QUERY)",
        "KILL blocking session" => "断开阻塞会话 (KILL)",
        "Active data locks" => "当前活跃锁",
        "Filter locks…" => "筛选锁信息…",
        "Copy deadlock log" => "复制死锁日志",
        "Analyze deadlock with AI" => "交由 AI 分析死锁",
        "No deadlock detected" => "未检测到死锁记录",
        "SHOW ENGINE INNODB STATUS does not currently contain a LATEST DETECTED DEADLOCK section." => {
            "当前 SHOW ENGINE INNODB STATUS 输出中未包含最近死锁记录。"
        }
        "Waiting PID" => "等待 PID",
        "Blocker PID" => "阻塞 PID",
        "Wait (s)" => "等待(秒)",
        "Table / Index" => "表 / 索引",
        "Lock mode" => "锁模式",
        "Waiting SQL" => "等待语句",
        "Blocking SQL" => "阻塞语句",
        "Loading Top / Slow SQL digests…" => "正在加载慢 SQL / Top SQL 统计…",
        "Could not load Slow / Top SQL" => "无法加载慢 SQL 统计",
        "Filter SQL digest or schema…" => "按 SQL 摘要或库名筛选…",
        "Sort by:" => "排序：",
        "Total time" => "总耗时",
        "Avg time" => "平均耗时",
        "Exec count" => "执行次数",
        "Rows examined" => "扫描行数",
        "Full scans" => "全表扫描",
        "Visual EXPLAIN" => "可视化执行计划",
        "Open in Query" => "在查询页打开",
        "EXPLAIN query" => "执行计划分析",
        "Execs" => "次数",
        "Total ms" => "总耗时 ms",
        "Avg ms" => "均耗时 ms",
        "Max ms" => "最大 ms",
        "Digest SQL" => "SQL 摘要",
        "Analyzing table storage & index health…" => "正在分析表空间与索引健康度…",
        "Could not load table & index health" => "无法加载表空间与索引健康信息",
        "Total storage" => "总占用空间",
        "Reclaimable space" => "可回收碎片空间",
        "Index findings" => "索引诊断项",
        "Unused & redundant indexes" => "未使用与冗余索引",
        "Unused indexes" => "未使用索引",
        "Redundant indexes" => "冗余索引",
        "Filter table or index…" => "筛选表名或索引…",
        "Open SQL in Query" => "在查询页打开 SQL",
        "Inspect" => "查看表",
        "Est. rows" => "估算行数",
        "Data MB" => "数据 MB",
        "Index MB" => "索引 MB",
        "Total MB" => "总大小 MB",
        "Free MB" => "碎片 MB",
        "Frag %" => "碎片率",
        "Loading replication & binary log status…" => "正在加载主从复制与 Binlog 状态…",
        "Could not load replication status" => "无法加载复制状态",
        "Replication role" => "复制角色",
        "Standalone / Primary" => "单机 / 主库",
        "Replica" => "从库",
        "No upstream source" => "无上游主库",
        "IO / SQL threads" => "IO / SQL 线程",
        "Replication worker state" => "复制线程运行状态",
        "Replication lag" => "复制延迟",
        "Seconds behind source" => "落后主库秒数",
        "Binary logs" => "Binlog 文件",
        "Primary binlog status" => "主库 Binlog 位点",
        "Filter fields or log files…" => "筛选字段或日志文件…",
        "No replica channels configured" => "未配置从库复制通道",
        "Switch to Binary logs or Primary binlog status tabs above to inspect binary logging on this server." => {
            "可切换上方“Binlog 文件”或“主库 Binlog 位点”查看当前实例的二进制日志状态。"
        }
        "No data" => "暂无数据",
        "Server monitor diagnostics" => "服务器监控与诊断",
        // Phase 3: Global search, data transfer, data compare
        "Global search" => "全库搜索",
        "Global object & data search…" => "全库对象与数据搜索…",
        "Global search in schema…" => "在当前库中全库搜索…",
        "Search schemas, definitions, and table text values" => "搜索对象定义与文本列数据值",
        "Objects & data" => "对象定义与数据",
        "Objects & definitions" => "仅对象与定义",
        "Table data values" => "仅表数据值",
        "All user schemas" => "全部用户库",
        "Case sensitive" => "区分大小写",
        "Search table/view/routine definitions or data values…" => {
            "输入关键字搜索表、列、视图、过程定义或数据值…"
        }
        "Search" => "搜索",
        "Searching…" => "搜索中…",
        "Searching database…" => "正在扫描数据库…",
        "Search across schemas, definitions, and table data" => "跨库搜索对象定义与表数据",
        "Enter a keyword above to locate matching tables, columns, views, routines, triggers, events, or text column values." => {
            "在上方输入关键字，快速定位匹配的表、列、视图、存储过程、触发器、事件或文本字段值。"
        }
        "Data" => "数据",
        "Data transfer" => "数据传输",
        "Cross-connection data transfer…" => "跨连接数据传输…",
        "Data transfer from schema…" => "从当前库传输数据…",
        "Copy table structure and rows between connections" => "跨连接复制表结构与行数据",
        "Structure & data" => "结构与数据",
        "Structure only" => "仅结构",
        "Data only" => "仅数据",
        "Append rows (INSERT)" => "追加写入 (INSERT)",
        "Overwrite (TRUNCATE then INSERT)" => "清空覆盖 (TRUNCATE + INSERT)",
        "Drop & recreate table" => "删表重建 (DROP + CREATE)",
        "Upsert (ON DUPLICATE KEY UPDATE)" => "主键合并 (ON DUPLICATE KEY UPDATE)",
        "TARGET IS PRODUCTION" => "目标为生产环境",
        "Target is read-only" => "目标连接为只读",
        "Schema…" => "选择库…",
        "Load tables" => "加载表清单",
        "Target schema" => "目标库名",
        "Batch" => "批大小",
        "FOREIGN_KEY_CHECKS=0" => "禁用外键检查",
        "Continue on error" => "遇错继续",
        "Start transfer" => "开始传输",
        "Starting transfer…" => "正在启动传输…",
        "Transfer failed" => "传输失败",
        "Load tables to start transfer" => "加载源库表后开始传输",
        "Pick source connection and schema, click Load tables, then select tables to copy into target." => {
            "选择源连接与源库并点击加载表清单，勾选需要传输的表并配置目标库。"
        }
        "Filter tables…" => "筛选表名…",
        "Data compare" => "数据对比",
        "Table data compare" => "表数据对比",
        "Table data compare…" => "表数据对比…",
        "Compare table data…" => "对比表数据…",
        "Row-by-row diff and sync SQL generation" => "按主键逐行比对并生成同步 SQL",
        "Only in source (INSERT)" => "仅源表存在 (INSERT)",
        "Modified (UPDATE)" => "有修改 (UPDATE)",
        "Only in target (DELETE)" => "仅目标表存在 (DELETE)",
        "Key columns" => "对比键列",
        "Auto (PRIMARY KEY) or col1, col2" => "自动使用主键，或填 col1, col2",
        "Max rows" => "最大行数",
        "Compare data" => "开始对比",
        "Loading rows from both tables…" => "正在并行加载两张表的数据…",
        "Compare row-level data across two tables" => "跨表行级数据对比",
        "Select source and target tables above and click Compare data to inspect inserts, updates, deletes, and generate sync SQL." => {
            "在上方选择源表与目标表并点击开始对比，查看新增、修改、删除差异并生成同步 SQL。"
        }
        "Row limit reached (partial comparison)" => "已达行数上限（仅对比部分数据）",
        "Transaction" => "事务包裹",
        "Open sync SQL" => "打开同步 SQL",
        "Hide SQL" => "隐藏 SQL",
        "Preview SQL" => "预览 SQL",
        "All diffs" => "全部差异",
        "Filter by key or value…" => "按主键或字段值筛选…",
        "Tables are identical" => "两表数据完全一致",
        "No row differences found within the loaded row limit." => {
            "在当前加载行数范围内未发现差异行。"
        }
        "Source value" => "源表值",
        "Target value" => "目标表值",
        "Missing in target" => "目标表缺失",
        "Extra row in target" => "目标表多余行",
        // Phase 4: Data dictionary, codegen, mock data
        "Data dictionary" => "数据字典",
        "Data dictionary export" => "数据字典导出",
        "Export data dictionary…" => "导出数据字典…",
        "Markdown (.md)" => "Markdown (.md)",
        "HTML (.html)" => "HTML (.html)",
        "Word (.docx)" => "Word (.docx)",
        "Select schema" => "选择数据库",
        "Load schema" => "加载库结构",
        "DDL" => "建表 DDL",
        "Views & routines" => "视图与例程",
        "Export file…" => "导出文件…",
        "Copy Markdown" => "复制 Markdown",
        "Copied Markdown to clipboard" => "已复制 Markdown 到剪贴板",
        "Export schema data dictionary" => "导出数据库数据字典",
        "Choose a connection and schema, click Load schema, then export to Markdown, HTML, or Word (.docx)." => {
            "选择连接与数据库并加载结构，勾选表后即可导出为 Markdown、HTML 或 Word (.docx) 文档。"
        }
        "Code generator" => "代码生成",
        "Code generator…" => "代码生成器…",
        "Generate code…" => "生成代码…",
        "Java Entity" => "Java 实体类",
        "MyBatis Mapper XML" => "MyBatis Mapper XML",
        "Rust Struct (serde)" => "Rust 结构体 (serde)",
        "TypeScript Interface" => "TypeScript 接口",
        "Go Struct" => "Go 结构体",
        "SQL CRUD Templates" => "SQL 增删改查模板",
        "Load table" => "加载表结构",
        "Package" => "包名",
        "Strip prefix" => "去表前缀",
        "Save file…" => "保存文件…",
        "Copied generated code" => "已复制生成的代码",
        "Generate entities, MyBatis mappers, and SQL templates" => {
            "从表结构生成实体类、Mapper 与 SQL 模板"
        }
        "Pick a table and click Load table to generate Java, MyBatis XML, Rust, TypeScript, Go, or SQL CRUD templates." => {
            "选择目标表并点击加载表结构，一键生成 Java、MyBatis XML、Rust、TypeScript、Go 或 SQL CRUD 模板。"
        }
        "Mock data" => "测试数据",
        "Mock data generator" => "测试数据生成",
        "Mock data generator…" => "测试数据生成器…",
        "Generate mock data…" => "生成测试数据…",
        "Generate realistic test rows respecting foreign keys" => {
            "按列类型与外键关系批量生成模拟测试数据"
        }
        "Load table & FKs" => "加载表与外键",
        "Rows" => "行数",
        "Seed" => "随机种子",
        "Insert into MySQL" => "直接写入 MySQL",
        "Inserting mock data…" => "正在写入测试数据…",
        "Export .sql…" => "导出 .sql…",
        "Generate realistic mock test data" => "批量生成模拟测试数据",
        "Pick a table and click Load table & FKs to auto-infer column generators (names, phones, dates, enums, and live foreign key values)." => {
            "选择表并点击加载表与外键，自动推断姓名、手机号、日期、枚举及外键父表真实值规则。"
        }
        "Sample SQL preview (first 15 rows)" => "样本 SQL 预览（前 15 行）",
        "Generator" => "生成规则",
        "Parameters" => "参数配置",
        "NULL %" => "空值比例",
        "Auto-increment (skip)" => "自增列（跳过）",
        "Sequence integer" => "顺序整数",
        "Random integer range" => "随机整数区间",
        "Random decimal range" => "随机小数区间",
        "Chinese full name" => "中文姓名",
        "English full name" => "英文姓名",
        "Mobile phone (CN)" => "中国大陆手机号",
        "Email address" => "电子邮箱",
        "UUID v4" => "UUID v4",
        "Date range" => "日期区间",
        "DateTime range" => "日期时间区间",
        "Boolean (0 / 1)" => "布尔值 (0 / 1)",
        "Choice list (CSV)" => "枚举/候选列表",
        "Random text" => "随机文本",
        "JSON object" => "JSON 对象",
        "Foreign key sample" => "外键父表抽样",
        "Constant value" => "固定常量",
        // Phase 5: Visual query builder & Scheduled tasks
        "Visual query builder…" => "可视化查询构建器…",
        "Drag tables, link JOINs, and build SQL visually" => {
            "拖拽表、连线 JOIN、勾选字段可视化生成 SQL"
        }
        "Connect to MySQL first." => "请先连接 MySQL。",
        "Loading schema tables & relations…" => "正在加载库表与外键关系…",
        "Could not load schema" => "无法加载数据库结构",
        "Schema metadata load stopped unexpectedly." => "数据库元数据加载意外中断。",
        "Add table to canvas" => "添加到画布",
        "Remove from canvas" => "从画布移除",
        "Generated SQL" => "生成的 SQL",
        "Columns & Aggregations" => "字段与聚合",
        "JOINs" => "表连接 (JOIN)",
        "WHERE & ORDER BY" => "筛选与排序",
        "Check columns on table cards above (empty selects *)." => {
            "在上方表卡片中勾选输出列（不勾选默认 SELECT *）。"
        }
        "Aggregate" => "聚合函数",
        "Click the Link icon next to a column on one table, then click a column on another table to create a JOIN." => {
            "点击某张表字段旁的连线图标，再点击另一张表的字段即可创建 JOIN 关联。"
        }
        "Click to join this column with another table" => "点击将此列与其他表字段建立 JOIN 连线",
        "Click '+' on tables in the left panel to add them to the Query Builder canvas" => {
            "点击左侧表旁的“+”将表加入查询构建器画布"
        }
        "Add condition" => "添加条件",
        "Add sort" => "添加排序",
        "Value or :param" => "值或 :param 参数",
        "Scheduled tasks" => "定时任务",
        "Scheduled tasks…" => "定时任务管理…",
        "Automate recurring SQL, exports, and backups" => "定时自动执行 SQL、导出结果或备份数据库",
        "Runs automatically while Dockline SQL is open and target connection is online" => {
            "在应用运行且目标连接在线时按计划自动执行"
        }
        "New task" => "新建任务",
        "No scheduled tasks yet" => "暂无定时任务",
        "Click New task to schedule recurring SQL scripts, automated query exports, or schema backups." => {
            "点击“新建任务”配置定时执行 SQL、自动结果导出或整库备份任务。"
        }
        "OK" => "成功",
        "Fail" => "失败",
        "Clear logs" => "清空记录",
        "No executions recorded yet. Click Run now or enable the schedule." => {
            "暂无执行记录，点击“立即运行”或启用定时调度即可开始。"
        }
        "Task configuration" => "任务配置",
        "Run now" => "立即运行",
        "Connect the target server in the sidebar to run this task" => {
            "请先在左侧栏连接目标服务器再执行此任务"
        }
        "Task name" => "任务名称",
        "Enabled" => "启用",
        "Automatically execute on schedule" => "按调度计划自动执行",
        "Action type" => "任务类型",
        "Run SQL script" => "执行 SQL 脚本",
        "Export query results" => "定时导出查询结果",
        "Backup schema (.sql)" => "定时备份数据库 (.sql)",
        "Schedule" => "调度周期",
        "Every N minutes" => "每隔 N 分钟",
        "Daily at HH:MM" => "每日定时 (HH:MM)",
        "Output folder" => "输出目录",
        "Browse…" => "浏览…",
        "File prefix" => "文件名前缀",
        "Structure" => "结构",
        "SQL statement / script" => "SQL 语句 / 脚本",
        "Open SQL file…" => "打开 SQL 文件…",
        "Toggle connections sidebar" => "切换连接侧栏",
        "Pie chart requires positive values." => "饼图需要正数值。",
        "Selected Y column has no numeric values to plot." => "所选 Y 轴列没有可绘制的数值。",
        "Apply or discard staged edits before filtering." => "筛选前请先应用或放弃暂存的表修改。",
        "Apply or discard staged table edits before refreshing." => {
            "刷新前请先应用或放弃暂存的表修改。"
        }
        "Scroll result tabs left" => "向左滚动结果标签",
        "Scroll result tabs right" => "向右滚动结果标签",
        "All result tabs" => "全部结果标签",
        "Pinned results" => "固定结果",
        "Scroll tabs left" => "向左滚动标签页",
        "Scroll tabs right" => "向右滚动标签页",
        "All open tabs" => "全部打开的标签页",
        "Read-only large script viewer: switch to edit mode first." => {
            "当前处于大脚本只读预览模式，请先切换到编辑模式。"
        }
        "Large script viewer" => "大脚本只读预览",
        "Virtualized read-only mode enabled for scripts >= 512 KiB to keep scrolling smooth." => {
            "脚本达到 512 KiB 时自动启用虚拟化只读预览，保证打开与滚动流畅。"
        }
        "Large file mode" => "大文件编辑模式",
        "Large-file edit protections active: syntax highlighting, soft wrap, and syntax checking are paused, and undo history is capped." => {
            "已启用大文件编辑保护：暂停语法高亮、自动换行和语法检查，并限制撤销历史步数。"
        }
        "Read-only viewer" => "切回只读预览",
        "Switch back to the virtualized read-only viewer for smoother scrolling" => {
            "切回虚拟化只读预览模式以获得更流畅的滚动体验"
        }
        "Stream this SQL script directly to MySQL using the Large Script Runner" => {
            "通过大脚本执行器将此 SQL 脚本流式发送到 MySQL"
        }
        "Switch to edit mode" => "切换到编辑模式",
        "Open in editable mode (syntax highlighting and soft wrap will stay paused)" => {
            "切换为可编辑模式（将保持关闭语法高亮与自动换行以减少卡顿）"
        }
        "Scripts larger than 4 MiB are read-only here; use the Large Script Runner to execute them." => {
            "超过 4 MiB 的脚本仅支持只读预览，请使用流式大脚本执行器运行。"
        }
        "Stream this SQL script directly to MySQL without loading full editor state" => {
            "无需加载完整编辑器状态，直接流式发送到 MySQL 执行"
        }
        "Copy line  ·  Ctrl+C" => "复制当前行  ·  Ctrl+C",
        "Find  ·  Ctrl+F" => "查找  ·  Ctrl+F",
        "SQL file exceeds 32 MiB; opened in the streaming Large Script Runner instead." => {
            "SQL 文件超过 32 MiB，已直接打开流式大脚本执行器。"
        }
        "Save this script to a .sql file first (Ctrl+S) to run it in streaming mode." => {
            "请先按 Ctrl+S 将此脚本保存为 .sql 文件，再使用流式执行。"
        }
        "Unsaved changes exist; streaming runner will execute the saved file on disk." => {
            "当前标签有未保存修改，流式执行器将运行磁盘上已保存的文件。"
        }
        "Select a line or switch to edit mode to run EXPLAIN on a large script." => {
            "请先点击选中单行或切换到编辑模式，再对大脚本执行 EXPLAIN。"
        }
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
