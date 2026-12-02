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
        "Actual size" => "实际大小",
        "Add a MySQL server to browse schemas and run SQL." => {
            "添加 MySQL 服务器以浏览数据库和运行 SQL。"
        }
        "Add MySQL connection…" => "添加 MySQL 连接…",
        "Alias" => "别名",
        "Amber" => "琥珀",
        "Appearance" => "外观",
        "Blue" => "蓝色",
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
        "Choose PEM…" => "选择 PEM…",
        "Close" => "关闭",
        "Close tab" => "关闭标签页",
        "Close window" => "关闭窗口",
        "Close unsaved query?" => "关闭未保存的查询？",
        "Column" => "列",
        "Columns" => "列",
        "Comma-separated values" => "CSV 文件",
        "Complete SQL" => "SQL 补全",
        "Complete SQL  ·  Ctrl+Space" => "SQL 补全  ·  Ctrl+Space",
        "Connect" => "连接",
        "Connect to MySQL" => "连接到 MySQL",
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
        "Copy definition" => "复制源码",
        "Copy qualified name" => "复制完整对象名",
        "Copy selection" => "复制选区",
        "Copy value" => "复制值",
        "Could not open SQL file. Save it in UTF-8 first." => {
            "无法打开 SQL 文件。请先将文件保存为 UTF-8 编码。"
        }
        "CSV export" => "CSV 导出",
        "Ctrl+Click" => "Ctrl+单击",
        "Ctrl+Enter · Run the selection, or the whole tab" => {
            "Ctrl+Enter · 执行选中的 SQL 或整个标签页"
        }
        "Ctrl+S · Save SQL file" => "Ctrl+S · 保存 SQL 文件",
        "Ctrl+Shift+F · Format selection or entire tab" => "Ctrl+Shift+F · 格式化选区或整个标签页",
        "Cut" => "剪切",
        "Dark" => "深色",
        "Data preview" => "数据预览",
        "Data preview rows" => "数据预览行数",
        "Database" => "数据库",
        "Default result pane height" => "结果区默认高度",
        "Default schema" => "默认数据库",
        "Definition" => "源码",
        "Definition unavailable" => "无法查看源码",
        "Disable soft wrap" => "关闭自动换行",
        "Disabled" => "禁用",
        "Discard edits" => "放弃修改",
        "Disconnect" => "断开连接",
        "Disconnected" => "已断开连接",
        "Drag to resize query results" => "拖动以调整结果区高度",
        "Drag to select · Double-click to inspect" => "拖动选择 · 双击查看详情",
        "e.g. Local MySQL" => "例如 本机 MySQL",
        "Edit" => "编辑",
        "Edit connection" => "编辑连接",
        "Edit connection…" => "编辑连接…",
        "Edit current connection…" => "编辑当前连接…",
        "Edit saved connection" => "编辑已保存的连接",
        "Enable soft wrap" => "开启自动换行",
        "Encrypted connection with an unverified server certificate." => {
            "连接已加密，服务器证书未经验证。"
        }
        "Encryption" => "加密",
        "Enter a port between 1 and 65535." => "请输入 1 至 65535 之间的端口号。",
        "Enter password" => "输入密码",
        "Enter the password to continue." => "请输入密码以继续。",
        "Event" => "事件",
        "EVENT" => "事件",
        "Events" => "事件",
        "Execute SQL" => "执行 SQL",
        "Exit" => "退出",
        "Exit Dockline SQL?" => "退出 Dockline SQL？",
        "Export CSV…" => "导出 CSV…",
        "File" => "文件",
        "Filter loaded objects" => "筛选已加载的对象",
        "Find in SQL" => "查找 SQL",
        "Find in SQL…" => "查找 SQL…",
        "Find next" => "查找下一处",
        "Follow system" => "跟随系统",
        "Font size" => "字号",
        "Format" => "格式化",
        "Format SQL" => "格式化 SQL",
        "Format SQL  ·  Ctrl+Shift+F" => "格式化 SQL  ·  Ctrl+Shift+F",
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
        "Inspect cell" => "查看单元格详情",
        "Interface zoom" => "界面缩放",
        "Keyboard shortcuts" => "键盘快捷键",
        "Keyword" => "关键字",
        "Language" => "界面语言",
        "Light" => "浅色",
        "Limited syntax check" => "已进行有限的语法检查",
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
        "New query on this connection" => "使用此连接新建查询",
        "No active session" => "没有活动的会话",
        "No matches" => "找不到匹配项",
        "No open query tabs" => "没有打开的查询标签页",
        "No queries in history" => "暂无查询历史",
        "No results yet" => "暂无结果",
        "No saved connections" => "没有已保存的连接",
        "No suggestions" => "暂无补全建议",
        "No visible objects" => "没有可见的对象",
        "No visible schemas" => "没有可见的数据库",
        "Object information unavailable" => "无法获取对象信息",
        "Open" => "打开",
        "Open a SQL file or create a new query." => "打开 SQL 文件或新建查询。",
        "Open SELECT in new query" => "在新查询中打开 SELECT",
        "Open SQL" => "打开 SQL",
        "Open SQL…" => "打开 SQL…",
        "Optional" => "选填",
        "Password" => "密码",
        "Paste" => "粘贴",
        "Port" => "端口",
        "Preferences…" => "首选项…",
        "Procedure" => "存储过程",
        "PROCEDURE" => "存储过程",
        "Purple" => "紫色",
        "Queries executed in this workspace appear here." => "这里显示当前工作区执行过的查询。",
        "Query history entries (0 disables history)" => "查询历史条数（0 为关闭）",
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
        "Restore defaults" => "恢复默认设置",
        "Restore window" => "还原窗口",
        "Result" => "结果集",
        "Result font size" => "结果字号",
        "Result row height" => "结果行高",
        "Results" => "结果",
        "Retry" => "重试",
        "Run" => "运行",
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
        "Search text" => "输入要查找的文字",
        "Select a MySQL connection to view this definition." => "请选择 MySQL 连接以查看源码。",
        "Select all loaded cells" => "全选已加载的单元格",
        "Select all SQL" => "全选 SQL",
        "Select column · Ctrl+click to toggle" => "选择列 · Ctrl+单击可多选",
        "Select connection" => "选择连接",
        "Select Refresh to load this view." => "点击刷新以加载此视图。",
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
        "SQL editor" => "SQL 编辑器",
        "SQL files" => "SQL 文件",
        "SQL files are limited to 4 MiB." => "SQL 文件的大小上限为 4 MiB。",
        "SQL query" => "SQL 查询",
        "Status" => "状态",
        "Stored in Windows Credential Manager or encrypted for this Windows account." => {
            "密码保存在 Windows 凭据管理器，或用当前 Windows 账号加密保存。"
        }
        "Stored Procedures" => "存储过程",
        "Syntax checked" => "已检查语法",
        "Table" => "表",
        "TABLE" => "表",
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
        "TLS · Required" => "TLS · 必须加密",
        "TLS · Verify CA" => "TLS · 验证 CA",
        "TLS · Verify identity" => "TLS · 验证服务器身份",
        "TLS for new connections" => "新连接的默认 TLS 模式",
        "Toggle full screen" => "切换全屏",
        "Trigger" => "触发器",
        "TRIGGER" => "触发器",
        "Triggers" => "触发器",
        "Type" => "类型",
        "Undo" => "撤销",
        "Unsaved edits will be discarded and open sessions will close." => {
            "退出会放弃未保存的修改并关闭连接会话。"
        }
        "Use built-in public CAs" => "使用内置公共 CA",
        "Use schema in a new query" => "在新建查询中使用此数据库",
        "Username" => "用户名",
        "Variable" => "变量",
        "View" => "视图",
        "VIEW" => "视图",
        "View object source" => "查看对象源码",
        "View source" => "查看源码",
        "Views" => "视图",
        "Waiting for MySQL…" => "正在等待 MySQL…",
        "Windows could not read the saved password. Enter it again to reconnect." => {
            "Windows 无法读取已保存的密码。请重新输入以连接。"
        }
        "Write a UTF-8 BOM for Excel" => "写入 UTF-8 BOM，便于 Excel 识别编码",
        "Write SQL NULL as NULL text" => "将 SQL NULL 导出为 NULL 文本",
        "Zoom in" => "放大",
        "Zoom out" => "缩小",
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
