use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanSeverity {
    Good,
    #[default]
    Info,
    Warn,
    Bad,
}

#[derive(Clone, Debug, Default)]
pub struct ExplainNode {
    pub title: String,
    pub subtitle: String,
    pub access_type: Option<String>,
    pub key: Option<String>,
    pub possible_keys: Vec<String>,
    pub used_key_parts: Vec<String>,
    pub rows_examined: Option<u64>,
    pub filtered: Option<f64>,
    pub cost: Option<f64>,
    pub attached_condition: Option<String>,
    pub extra_flags: Vec<String>,
    pub actual_time_ms: Option<f64>,
    pub actual_rows: Option<u64>,
    pub loops: Option<u64>,
    pub severity: PlanSeverity,
    pub children: Vec<ExplainNode>,
}

#[derive(Clone, Debug)]
pub struct ExplainPlan {
    pub root: ExplainNode,
    pub total_cost: Option<f64>,
    pub warnings: Vec<String>,
    pub raw_text: String,
    pub is_analyze: bool,
}

impl ExplainPlan {
    pub fn parse_json(raw: &str) -> Result<Self, String> {
        let val: Value =
            serde_json::from_str(raw).map_err(|e| format!("Invalid EXPLAIN JSON: {e}"))?;
        let mut warnings = Vec::new();
        let root = if let Some(qb) = val.get("query_block") {
            parse_query_block(qb, &mut warnings)
        } else {
            return Err("EXPLAIN JSON did not contain a query_block.".into());
        };
        let total_cost = root.cost;
        Ok(Self {
            root,
            total_cost,
            warnings,
            raw_text: serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw.to_owned()),
            is_analyze: false,
        })
    }

    pub fn parse_analyze_tree(raw: &str) -> Result<Self, String> {
        let mut lines: Vec<(usize, &str)> = Vec::new();
        for line in raw.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let indent = line.bytes().take_while(|&b| b == b' ').count();
            let text = line.trim().trim_start_matches("->").trim();
            if !text.is_empty() {
                lines.push((indent, text));
            }
        }
        if lines.is_empty() {
            return Err("EXPLAIN ANALYZE output was empty.".into());
        }
        let mut warnings = Vec::new();
        let mut idx = 0usize;
        let root = build_analyze_node(&lines, &mut idx, &mut warnings);
        let total_cost = root.cost;
        Ok(Self {
            root,
            total_cost,
            warnings,
            raw_text: raw.to_owned(),
            is_analyze: true,
        })
    }

    pub fn summary_for_ai(&self, original_sql: &str) -> String {
        let mut out = String::new();
        out.push_str("Please analyze this MySQL query execution plan and recommend concrete index additions or SQL rewrites to improve performance.\n\n");
        out.push_str("SQL:\n```sql\n");
        out.push_str(original_sql.trim());
        out.push_str("\n```\n\n");
        if let Some(cost) = self.total_cost {
            out.push_str(&format!("Estimated total cost: {cost:.2}\n"));
        }
        if !self.warnings.is_empty() {
            out.push_str("Detected hotspots:\n");
            for w in &self.warnings {
                out.push_str(&format!("- {w}\n"));
            }
            out.push('\n');
        }
        out.push_str(if self.is_analyze {
            "EXPLAIN ANALYZE:\n```text\n"
        } else {
            "EXPLAIN FORMAT=JSON:\n```json\n"
        });
        let raw_trimmed: String = self.raw_text.chars().take(6000).collect();
        out.push_str(&raw_trimmed);
        out.push_str("\n```\n");
        out
    }
}

fn parse_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(|val| {
        val.as_f64()
            .or_else(|| val.as_str().and_then(|s| s.parse::<f64>().ok()))
    })
}

fn parse_u64(v: Option<&Value>) -> Option<u64> {
    v.and_then(|val| {
        val.as_u64()
            .or_else(|| val.as_str().and_then(|s| s.parse::<u64>().ok()))
    })
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_query_block(qb: &Value, warnings: &mut Vec<String>) -> ExplainNode {
    let select_id = parse_u64(qb.get("select_id")).unwrap_or(1);
    let cost = qb
        .get("cost_info")
        .and_then(|c| parse_f64(c.get("query_cost")));
    let mut node = ExplainNode {
        title: format!("Query Block #{select_id}"),
        cost,
        severity: PlanSeverity::Info,
        ..Default::default()
    };

    if let Some(order) = qb.get("ordering_operation") {
        node.children.push(parse_operation(
            "ORDER BY (Sort)",
            order,
            warnings,
            "Using filesort",
        ));
    } else if let Some(group) = qb.get("grouping_operation") {
        node.children.push(parse_operation(
            "GROUP BY",
            group,
            warnings,
            "Using temporary",
        ));
    } else if let Some(dup) = qb.get("duplicates_removal") {
        node.children.push(parse_operation(
            "DISTINCT / Dedup",
            dup,
            warnings,
            "Using temporary",
        ));
    } else if let Some(union) = qb.get("union_result") {
        node.children.push(parse_union(union, warnings));
    } else if let Some(nl) = qb.get("nested_loop").and_then(|v| v.as_array()) {
        for item in nl {
            if let Some(tbl) = item.get("table") {
                node.children.push(parse_table(tbl, warnings));
            }
        }
    } else if let Some(tbl) = qb.get("table") {
        node.children.push(parse_table(tbl, warnings));
    }

    if let Some(subs) = qb.get("attached_subqueries").and_then(|v| v.as_array()) {
        for sub in subs {
            if let Some(inner_qb) = sub.get("query_block") {
                let mut child = parse_query_block(inner_qb, warnings);
                child.subtitle = "Attached subquery".into();
                node.children.push(child);
            }
        }
    }
    if let Some(msg) = qb.get("message").and_then(|v| v.as_str()) {
        node.subtitle = msg.to_owned();
    }
    node
}

fn parse_operation(
    label: &str,
    op: &Value,
    warnings: &mut Vec<String>,
    default_flag: &str,
) -> ExplainNode {
    let using_filesort = op
        .get("using_filesort")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let using_temp = op
        .get("using_temporary_table")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut flags = Vec::new();
    if using_temp {
        flags.push("Using temporary".to_owned());
        warnings.push(format!("{label}: creates temporary table"));
    }
    if using_filesort {
        flags.push("Using filesort".to_owned());
        warnings.push(format!("{label}: requires filesort"));
    }
    if flags.is_empty() && op.get("cost_info").is_some() {
        flags.push(default_flag.to_owned());
    }
    let severity = if using_temp || using_filesort {
        PlanSeverity::Warn
    } else {
        PlanSeverity::Info
    };
    let cost = op
        .get("cost_info")
        .and_then(|c| parse_f64(c.get("sort_cost")));
    let mut node = ExplainNode {
        title: label.to_owned(),
        cost,
        extra_flags: flags,
        severity,
        ..Default::default()
    };
    if let Some(group) = op.get("grouping_operation") {
        node.children.push(parse_operation(
            "GROUP BY",
            group,
            warnings,
            "Using temporary",
        ));
    } else if let Some(dup) = op.get("duplicates_removal") {
        node.children.push(parse_operation(
            "DISTINCT / Dedup",
            dup,
            warnings,
            "Using temporary",
        ));
    } else if let Some(nl) = op.get("nested_loop").and_then(|v| v.as_array()) {
        for item in nl {
            if let Some(tbl) = item.get("table") {
                node.children.push(parse_table(tbl, warnings));
            }
        }
    } else if let Some(tbl) = op.get("table") {
        node.children.push(parse_table(tbl, warnings));
    } else if let Some(union) = op.get("union_result") {
        node.children.push(parse_union(union, warnings));
    }
    node
}

fn parse_union(union: &Value, warnings: &mut Vec<String>) -> ExplainNode {
    let mut node = ExplainNode {
        title: "UNION Result".into(),
        subtitle: union
            .get("table_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        severity: PlanSeverity::Info,
        ..Default::default()
    };
    if union
        .get("using_temporary_table")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        node.extra_flags.push("Using temporary".into());
    }
    if let Some(specs) = union.get("query_specifications").and_then(|v| v.as_array()) {
        for spec in specs {
            if let Some(qb) = spec.get("query_block") {
                node.children.push(parse_query_block(qb, warnings));
            }
        }
    }
    node
}

fn parse_table(tbl: &Value, warnings: &mut Vec<String>) -> ExplainNode {
    let name = tbl
        .get("table_name")
        .and_then(|v| v.as_str())
        .unwrap_or("<table?>")
        .to_owned();
    let access = tbl
        .get("access_type")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let key = tbl.get("key").and_then(|v| v.as_str()).map(str::to_owned);
    let possible_keys = str_list(tbl.get("possible_keys"));
    let used_key_parts = str_list(tbl.get("used_key_parts"));
    let rows_examined = parse_u64(tbl.get("rows_examined_per_scan"));
    let filtered = parse_f64(tbl.get("filtered"));
    let cost = tbl
        .get("cost_info")
        .and_then(|c| parse_f64(c.get("prefix_cost")).or_else(|| parse_f64(c.get("read_cost"))));
    let attached_condition = tbl
        .get("attached_condition")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let using_index = tbl
        .get("using_index")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let using_join_buffer = tbl
        .get("using_join_buffer")
        .and_then(|v| v.as_str())
        .map(str::to_owned);

    let mut extra_flags = Vec::new();
    if using_index {
        extra_flags.push("Using index (covering)".into());
    }
    if let Some(buf) = using_join_buffer {
        extra_flags.push(format!("Join buffer ({buf})"));
    }

    let severity = match access.as_deref() {
        Some("ALL") => {
            let rows_note = rows_examined.map_or_else(String::new, |r| format!(" (~{r} rows)"));
            warnings.push(format!("Full table scan (ALL) on `{name}`{rows_note}"));
            PlanSeverity::Bad
        }
        Some("index") => {
            if !using_index {
                warnings.push(format!("Full index scan on `{name}`"));
                PlanSeverity::Warn
            } else {
                PlanSeverity::Info
            }
        }
        Some("const" | "system" | "eq_ref" | "ref" | "range" | "ref_or_null") => PlanSeverity::Good,
        _ => PlanSeverity::Info,
    };
    if let Some(f) = filtered
        && f < 20.0
        && rows_examined.unwrap_or(0) >= 1000
    {
        warnings.push(format!(
            "Low filter selectivity ({f:.1}%) on `{name}` scanning ~{} rows",
            rows_examined.unwrap_or(0)
        ));
    }

    let mut node = ExplainNode {
        title: name,
        subtitle: key
            .as_ref()
            .map_or_else(|| "No index used".into(), |k| format!("Index: {k}")),
        access_type: access,
        key,
        possible_keys,
        used_key_parts,
        rows_examined,
        filtered,
        cost,
        attached_condition,
        extra_flags,
        severity,
        ..Default::default()
    };

    if let Some(mat) = tbl.get("materialized_from_subquery")
        && let Some(qb) = mat.get("query_block")
    {
        let mut sub = parse_query_block(qb, warnings);
        sub.subtitle = "Materialized derived table".into();
        node.children.push(sub);
    }
    if let Some(subs) = tbl.get("attached_subqueries").and_then(|v| v.as_array()) {
        for sub in subs {
            if let Some(qb) = sub.get("query_block") {
                node.children.push(parse_query_block(qb, warnings));
            }
        }
    }
    node
}

fn extract_metric(text: &str, key: &str) -> Option<f64> {
    let pos = text.find(key)?;
    let rest = &text[pos + key.len()..];
    let num_str: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == 'e' || *c == 'E' || *c == '-')
        .collect();
    num_str.parse::<f64>().ok()
}

fn build_analyze_node(
    lines: &[(usize, &str)],
    idx: &mut usize,
    warnings: &mut Vec<String>,
) -> ExplainNode {
    let (indent, line) = lines[*idx];
    *idx += 1;

    let title = line.split("  (").next().unwrap_or(line).trim().to_owned();
    let cost = extract_metric(line, "cost=");
    let actual_rows = extract_metric(line, "actual time=")
        .and_then(|_| {
            let after_actual = line.split("actual time=").nth(1)?;
            extract_metric(after_actual, "rows=").map(|v| v.round().max(0.0) as u64)
        })
        .or_else(|| extract_metric(line, "rows=").map(|v| v.round().max(0.0) as u64));
    let actual_time_ms = line.split("actual time=").nth(1).and_then(|rest| {
        let range = rest.split_whitespace().next()?;
        let last = range.rsplit("..").next().unwrap_or(range);
        last.parse::<f64>().ok()
    });
    let loops = extract_metric(line, "loops=").map(|v| v.round().max(0.0) as u64);

    let lower = title.to_ascii_lowercase();
    let (access_type, severity) = if lower.contains("table scan") {
        warnings.push(format!("Full table scan: {title}"));
        (Some("ALL".into()), PlanSeverity::Bad)
    } else if lower.contains("sort") || lower.contains("temporary") {
        warnings.push(format!("Sort / temp operation: {title}"));
        (None, PlanSeverity::Warn)
    } else if lower.contains("index lookup")
        || lower.contains("single-row index")
        || lower.contains("index range")
    {
        (Some("ref/range".into()), PlanSeverity::Good)
    } else {
        (None, PlanSeverity::Info)
    };

    let mut node = ExplainNode {
        title,
        access_type,
        cost,
        actual_time_ms,
        actual_rows,
        loops,
        severity,
        ..Default::default()
    };
    while *idx < lines.len() && lines[*idx].0 > indent {
        node.children.push(build_analyze_node(lines, idx, warnings));
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mysql_explain_json_and_flags_full_scans_and_filesort() {
        let json = r#"{
          "query_block": {
            "select_id": 1,
            "cost_info": { "query_cost": "1245.50" },
            "ordering_operation": {
              "using_filesort": true,
              "nested_loop": [
                {
                  "table": {
                    "table_name": "orders",
                    "access_type": "ALL",
                    "rows_examined_per_scan": 12000,
                    "filtered": "10.00",
                    "cost_info": { "prefix_cost": "1200.00" }
                  }
                },
                {
                  "table": {
                    "table_name": "users",
                    "access_type": "eq_ref",
                    "key": "PRIMARY",
                    "used_key_parts": ["id"],
                    "rows_examined_per_scan": 1,
                    "filtered": "100.00",
                    "using_index": true
                  }
                }
              ]
            }
          }
        }"#;
        let plan = ExplainPlan::parse_json(json).unwrap();
        assert_eq!(plan.total_cost, Some(1245.5));
        assert!(plan.warnings.iter().any(|w| w.contains("Full table scan")));
        assert!(plan.warnings.iter().any(|w| w.contains("filesort")));
        let sort_node = &plan.root.children[0];
        assert_eq!(sort_node.children[0].severity, PlanSeverity::Bad);
        assert_eq!(sort_node.children[1].severity, PlanSeverity::Good);
    }

    #[test]
    fn parses_mysql_explain_analyze_tree() {
        let tree = "-> Sort: orders.created_at DESC  (actual time=18.5..19.2 rows=100 loops=1)\n    -> Table scan on orders  (cost=120.4 rows=1200) (actual time=0.2..14.1 rows=1200 loops=1)\n";
        let plan = ExplainPlan::parse_analyze_tree(tree).unwrap();
        assert!(plan.is_analyze);
        assert_eq!(plan.root.actual_time_ms, Some(19.2));
        assert_eq!(plan.root.actual_rows, Some(100));
        assert_eq!(plan.root.children.len(), 1);
        assert_eq!(plan.root.children[0].severity, PlanSeverity::Bad);
    }
}
