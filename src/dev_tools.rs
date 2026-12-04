use crate::{
    db::{self, TableColumnDef, TableForeignKeyDef, TableStructure},
    excel::ZipWriter,
    schema_diff::SchemaSnapshot,
};
use mysql::{Conn, prelude::Queryable};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    fs::File,
    io::BufWriter,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// ============================================================================
// #12 Data Dictionary Export (Markdown / HTML / Word .docx)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DictionaryFormat {
    #[default]
    Markdown,
    Html,
    Docx,
}

impl DictionaryFormat {
    pub const ALL: [Self; 3] = [Self::Markdown, Self::Html, Self::Docx];

    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown (.md)",
            Self::Html => "HTML (.html)",
            Self::Docx => "Word (.docx)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Html => "html",
            Self::Docx => "docx",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DictionaryOptions {
    pub include_indexes: bool,
    pub include_foreign_keys: bool,
    pub include_ddl: bool,
    pub include_other_objects: bool,
}

impl Default for DictionaryOptions {
    fn default() -> Self {
        Self {
            include_indexes: true,
            include_foreign_keys: true,
            include_ddl: false,
            include_other_objects: true,
        }
    }
}

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', "")
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn pk_col_set(structure: &TableStructure) -> HashSet<String> {
    structure
        .indexes
        .iter()
        .find(|idx| idx.name.eq_ignore_ascii_case("PRIMARY"))
        .map(|idx| idx.columns.iter().map(|c| c.to_ascii_lowercase()).collect())
        .unwrap_or_default()
}

pub fn render_dictionary_markdown(
    snap: &SchemaSnapshot,
    selected_tables: &HashSet<String>,
    opts: &DictionaryOptions,
) -> String {
    let tables: Vec<_> = snap
        .tables
        .iter()
        .filter(|t| selected_tables.is_empty() || selected_tables.contains(&t.structure.name))
        .collect();

    let mut out = String::new();
    let _ = writeln!(out, "# Data Dictionary: `{}`\n", snap.schema);
    let _ = writeln!(out, "- Tables documented: {}", tables.len());
    if opts.include_other_objects {
        let _ = writeln!(
            out,
            "- Views / Routines / Triggers / Events: {}",
            snap.objects.len()
        );
    }
    out.push_str("\n## Table Overview\n\n");
    out.push_str("| # | Table | Engine | Collation | Columns | Comment |\n");
    out.push_str("| - | ----- | ------ | --------- | ------- | ------- |\n");
    for (i, t) in tables.iter().enumerate() {
        let s = &t.structure;
        let _ = writeln!(
            out,
            "| {} | `{}` | {} | {} | {} | {} |",
            i + 1,
            md_escape(&s.name),
            md_escape(&s.engine),
            md_escape(&s.collation),
            s.columns.len(),
            md_escape(&s.comment)
        );
    }
    out.push('\n');

    for (i, t) in tables.iter().enumerate() {
        let s = &t.structure;
        let pks = pk_col_set(s);
        let _ = writeln!(out, "## {}. `{}`\n", i + 1, s.name);
        if !s.comment.is_empty() {
            let _ = writeln!(out, "> {}\n", s.comment);
        }
        let _ = writeln!(
            out,
            "- Engine: `{}` · Collation: `{}`\n",
            s.engine, s.collation
        );
        out.push_str("### Columns\n\n");
        out.push_str("| # | Column | Type | Null | Key | Default | Extra | Comment |\n");
        out.push_str("| - | ------ | ---- | ---- | --- | ------- | ----- | ------- |\n");
        for (ci, col) in s.columns.iter().enumerate() {
            let key = if pks.contains(&col.name.to_ascii_lowercase()) {
                "PK"
            } else {
                ""
            };
            let def = col.default_value.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "| {} | `{}` | `{}` | {} | {} | {} | {} | {} |",
                ci + 1,
                md_escape(&col.name),
                md_escape(&col.column_type),
                if col.nullable { "YES" } else { "NO" },
                key,
                md_escape(def),
                md_escape(&col.extra),
                md_escape(&col.comment)
            );
        }
        out.push('\n');

        if opts.include_indexes && !s.indexes.is_empty() {
            out.push_str("### Indexes\n\n");
            out.push_str("| Index | Unique | Type | Columns |\n");
            out.push_str("| ----- | ------ | ---- | ------- |\n");
            for idx in &s.indexes {
                let _ = writeln!(
                    out,
                    "| `{}` | {} | {} | `{}` |",
                    md_escape(&idx.name),
                    if idx.unique { "YES" } else { "NO" },
                    md_escape(&idx.index_type),
                    md_escape(&idx.columns.join(", "))
                );
            }
            out.push('\n');
        }

        if opts.include_foreign_keys && !t.foreign_keys.is_empty() {
            out.push_str("### Foreign Keys\n\n");
            out.push_str("| Constraint | Columns | References | On Delete | On Update |\n");
            out.push_str("| ---------- | ------- | ---------- | --------- | --------- |\n");
            for fk in &t.foreign_keys {
                let _ = writeln!(
                    out,
                    "| `{}` | `{}` | `{}.{}` (`{}`) | {} | {} |",
                    md_escape(&fk.name),
                    md_escape(&fk.columns.join(", ")),
                    md_escape(&fk.referenced_schema),
                    md_escape(&fk.referenced_table),
                    md_escape(&fk.referenced_columns.join(", ")),
                    md_escape(&fk.on_delete),
                    md_escape(&fk.on_update)
                );
            }
            out.push('\n');
        }

        if opts.include_ddl && !t.create_sql.trim().is_empty() {
            out.push_str("### CREATE TABLE DDL\n\n```sql\n");
            out.push_str(t.create_sql.trim());
            out.push_str("\n```\n\n");
        }
    }

    if opts.include_other_objects && !snap.objects.is_empty() {
        out.push_str("## Views, Routines, Triggers & Events\n\n");
        out.push_str("| Type | Name |\n| ---- | ---- |\n");
        for obj in &snap.objects {
            let _ = writeln!(
                out,
                "| {} | `{}` |",
                obj.kind.keyword(),
                md_escape(&obj.name)
            );
        }
        out.push('\n');
    }

    out
}

pub fn render_dictionary_html(
    snap: &SchemaSnapshot,
    selected_tables: &HashSet<String>,
    opts: &DictionaryOptions,
) -> String {
    let tables: Vec<_> = snap
        .tables
        .iter()
        .filter(|t| selected_tables.is_empty() || selected_tables.contains(&t.structure.name))
        .collect();

    let mut out = String::new();
    let _ = writeln!(
        out,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Data Dictionary - {}</title>\n\
<style>\n\
body {{ font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', 'Microsoft YaHei', sans-serif; color: #1f2937; margin: 28px auto; max-width: 1120px; padding: 0 20px; line-height: 1.5; }}\n\
h1 {{ border-bottom: 2px solid #0f766e; padding-bottom: 8px; }}\n\
h2 {{ margin-top: 32px; color: #0f766e; border-bottom: 1px solid #e5e7eb; padding-bottom: 4px; }}\n\
h3 {{ margin-top: 16px; font-size: 14px; color: #374151; }}\n\
table {{ border-collapse: collapse; width: 100%; margin: 10px 0 18px; font-size: 13px; }}\n\
th, td {{ border: 1px solid #d1d5db; padding: 6px 9px; text-align: left; vertical-align: top; }}\n\
th {{ background: #f0fdfa; color: #134e4a; font-weight: 600; }}\n\
tr:nth-child(even) td {{ background: #f9fafb; }}\n\
code {{ font-family: Consolas, 'JetBrains Mono', monospace; background: #f3f4f6; padding: 1px 4px; border-radius: 3px; font-size: 12px; }}\n\
pre {{ background: #111827; color: #f3f4f6; padding: 12px; border-radius: 6px; overflow-x: auto; font-size: 12px; }}\n\
.meta {{ color: #6b7280; font-size: 13px; margin-bottom: 8px; }}\n\
.badge {{ display: inline-block; padding: 1px 6px; border-radius: 999px; font-size: 11px; font-weight: 600; background: #ccfbf1; color: #0f766e; }}\n\
a {{ color: #0f766e; text-decoration: none; }} a:hover {{ text-decoration: underline; }}\n\
</style>\n</head>\n<body>",
        html_escape(&snap.schema)
    );
    let _ = writeln!(
        out,
        "<h1>Data Dictionary: {}</h1>",
        html_escape(&snap.schema)
    );
    let _ = writeln!(
        out,
        "<p class=\"meta\">Tables: {} · Generated by Dockline SQL</p>",
        tables.len()
    );

    out.push_str("<h2>Table Overview</h2>\n<table><thead><tr><th>#</th><th>Table</th><th>Engine</th><th>Collation</th><th>Columns</th><th>Comment</th></tr></thead><tbody>");
    for (i, t) in tables.iter().enumerate() {
        let s = &t.structure;
        let _ = writeln!(
            out,
            "<tr><td>{}</td><td><a href=\"#tbl-{}\"><code>{}</code></a></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            i + 1,
            i + 1,
            html_escape(&s.name),
            html_escape(&s.engine),
            html_escape(&s.collation),
            s.columns.len(),
            html_escape(&s.comment)
        );
    }
    out.push_str("</tbody></table>\n");

    for (i, t) in tables.iter().enumerate() {
        let s = &t.structure;
        let pks = pk_col_set(s);
        let _ = writeln!(
            out,
            "<h2 id=\"tbl-{}\">{}. {}</h2>",
            i + 1,
            i + 1,
            html_escape(&s.name)
        );
        let _ = writeln!(
            out,
            "<p class=\"meta\">Engine: <code>{}</code> · Collation: <code>{}</code>{}</p>",
            html_escape(&s.engine),
            html_escape(&s.collation),
            if s.comment.is_empty() {
                String::new()
            } else {
                format!(" · {}", html_escape(&s.comment))
            }
        );

        out.push_str("<h3>Columns</h3><table><thead><tr><th>#</th><th>Column</th><th>Type</th><th>Null</th><th>Key</th><th>Default</th><th>Extra</th><th>Comment</th></tr></thead><tbody>");
        for (ci, col) in s.columns.iter().enumerate() {
            let key = if pks.contains(&col.name.to_ascii_lowercase()) {
                "<span class=\"badge\">PK</span>"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "<tr><td>{}</td><td><code>{}</code></td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                ci + 1,
                html_escape(&col.name),
                html_escape(&col.column_type),
                if col.nullable { "YES" } else { "NO" },
                key,
                html_escape(col.default_value.as_deref().unwrap_or("")),
                html_escape(&col.extra),
                html_escape(&col.comment)
            );
        }
        out.push_str("</tbody></table>");

        if opts.include_indexes && !s.indexes.is_empty() {
            out.push_str("<h3>Indexes</h3><table><thead><tr><th>Index</th><th>Unique</th><th>Type</th><th>Columns</th></tr></thead><tbody>");
            for idx in &s.indexes {
                let _ = writeln!(
                    out,
                    "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td><code>{}</code></td></tr>",
                    html_escape(&idx.name),
                    if idx.unique { "YES" } else { "NO" },
                    html_escape(&idx.index_type),
                    html_escape(&idx.columns.join(", "))
                );
            }
            out.push_str("</tbody></table>");
        }

        if opts.include_foreign_keys && !t.foreign_keys.is_empty() {
            out.push_str("<h3>Foreign Keys</h3><table><thead><tr><th>Constraint</th><th>Columns</th><th>References</th><th>On Delete</th><th>On Update</th></tr></thead><tbody>");
            for fk in &t.foreign_keys {
                let _ = writeln!(
                    out,
                    "<tr><td><code>{}</code></td><td><code>{}</code></td><td><code>{}.{} ({})</code></td><td>{}</td><td>{}</td></tr>",
                    html_escape(&fk.name),
                    html_escape(&fk.columns.join(", ")),
                    html_escape(&fk.referenced_schema),
                    html_escape(&fk.referenced_table),
                    html_escape(&fk.referenced_columns.join(", ")),
                    html_escape(&fk.on_delete),
                    html_escape(&fk.on_update)
                );
            }
            out.push_str("</tbody></table>");
        }

        if opts.include_ddl && !t.create_sql.trim().is_empty() {
            let _ = writeln!(
                out,
                "<h3>CREATE TABLE DDL</h3><pre>{}</pre>",
                html_escape(t.create_sql.trim())
            );
        }
    }

    if opts.include_other_objects && !snap.objects.is_empty() {
        out.push_str("<h2>Views, Routines, Triggers &amp; Events</h2><table><thead><tr><th>Type</th><th>Name</th></tr></thead><tbody>");
        for obj in &snap.objects {
            let _ = writeln!(
                out,
                "<tr><td>{}</td><td><code>{}</code></td></tr>",
                html_escape(obj.kind.keyword()),
                html_escape(&obj.name)
            );
        }
        out.push_str("</tbody></table>");
    }

    out.push_str("</body></html>\n");
    out
}

fn docx_paragraph(body: &mut String, text: &str, style: Option<&str>, bold: bool) {
    body.push_str("<w:p>");
    if let Some(st) = style {
        let _ = write!(body, "<w:pPr><w:pStyle w:val=\"{st}\"/></w:pPr>");
    }
    body.push_str("<w:r>");
    if bold {
        body.push_str("<w:rPr><w:b/></w:rPr>");
    }
    let _ = write!(
        body,
        "<w:t xml:space=\"preserve\">{}</w:t>",
        xml_escape(text)
    );
    body.push_str("</w:r></w:p>");
}

fn docx_table(body: &mut String, headers: &[&str], rows: &[Vec<String>]) {
    body.push_str(
        "<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/>\
         <w:tblBorders>\
         <w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
         <w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
         <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
         <w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
         <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"E0E0E0\"/>\
         <w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"E0E0E0\"/>\
         </w:tblBorders></w:tblPr>",
    );
    body.push_str("<w:tr>");
    for h in headers {
        let _ = write!(
            body,
            "<w:tc><w:tcPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"E6F4F1\"/></w:tcPr>\
             <w:p><w:r><w:rPr><w:b/><w:sz w:val=\"19\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p></w:tc>",
            xml_escape(h)
        );
    }
    body.push_str("</w:tr>");
    for row in rows {
        body.push_str("<w:tr>");
        for cell in row {
            let _ = write!(
                body,
                "<w:tc><w:p><w:r><w:rPr><w:sz w:val=\"18\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p></w:tc>",
                xml_escape(cell)
            );
        }
        body.push_str("</w:tr>");
    }
    body.push_str("</w:tbl>");
}

pub fn write_dictionary_docx(
    path: &Path,
    snap: &SchemaSnapshot,
    selected_tables: &HashSet<String>,
    opts: &DictionaryOptions,
) -> Result<(), String> {
    let tables: Vec<_> = snap
        .tables
        .iter()
        .filter(|t| selected_tables.is_empty() || selected_tables.contains(&t.structure.name))
        .collect();

    let mut body = String::new();
    docx_paragraph(
        &mut body,
        &format!("Data Dictionary: {}", snap.schema),
        Some("Heading1"),
        true,
    );
    docx_paragraph(
        &mut body,
        &format!("Tables: {} · Exported by Dockline SQL", tables.len()),
        None,
        false,
    );

    docx_paragraph(&mut body, "Table Overview", Some("Heading2"), true);
    let overview_rows: Vec<Vec<String>> = tables
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let s = &t.structure;
            vec![
                (i + 1).to_string(),
                s.name.clone(),
                s.engine.clone(),
                s.collation.clone(),
                s.columns.len().to_string(),
                s.comment.clone(),
            ]
        })
        .collect();
    docx_table(
        &mut body,
        &["#", "Table", "Engine", "Collation", "Columns", "Comment"],
        &overview_rows,
    );

    for (i, t) in tables.iter().enumerate() {
        let s = &t.structure;
        let pks = pk_col_set(s);
        docx_paragraph(
            &mut body,
            &format!("{}. {}", i + 1, s.name),
            Some("Heading2"),
            true,
        );
        if !s.comment.is_empty() {
            docx_paragraph(&mut body, &s.comment, None, false);
        }
        let col_rows: Vec<Vec<String>> = s
            .columns
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                vec![
                    (ci + 1).to_string(),
                    c.name.clone(),
                    c.column_type.clone(),
                    if c.nullable { "YES" } else { "NO" }.into(),
                    if pks.contains(&c.name.to_ascii_lowercase()) {
                        "PK"
                    } else {
                        ""
                    }
                    .into(),
                    c.default_value.clone().unwrap_or_default(),
                    c.extra.clone(),
                    c.comment.clone(),
                ]
            })
            .collect();
        docx_table(
            &mut body,
            &[
                "#", "Column", "Type", "Null", "Key", "Default", "Extra", "Comment",
            ],
            &col_rows,
        );

        if opts.include_indexes && !s.indexes.is_empty() {
            docx_paragraph(&mut body, "Indexes", Some("Heading3"), true);
            let idx_rows: Vec<Vec<String>> = s
                .indexes
                .iter()
                .map(|ix| {
                    vec![
                        ix.name.clone(),
                        if ix.unique { "YES" } else { "NO" }.into(),
                        ix.index_type.clone(),
                        ix.columns.join(", "),
                    ]
                })
                .collect();
            docx_table(
                &mut body,
                &["Index", "Unique", "Type", "Columns"],
                &idx_rows,
            );
        }

        if opts.include_foreign_keys && !t.foreign_keys.is_empty() {
            docx_paragraph(&mut body, "Foreign Keys", Some("Heading3"), true);
            let fk_rows: Vec<Vec<String>> = t
                .foreign_keys
                .iter()
                .map(|fk| {
                    vec![
                        fk.name.clone(),
                        fk.columns.join(", "),
                        format!(
                            "{}.{} ({})",
                            fk.referenced_schema,
                            fk.referenced_table,
                            fk.referenced_columns.join(", ")
                        ),
                        fk.on_delete.clone(),
                        fk.on_update.clone(),
                    ]
                })
                .collect();
            docx_table(
                &mut body,
                &[
                    "Constraint",
                    "Columns",
                    "References",
                    "On Delete",
                    "On Update",
                ],
                &fk_rows,
            );
        }

        if opts.include_ddl && !t.create_sql.trim().is_empty() {
            docx_paragraph(&mut body, "CREATE TABLE DDL", Some("Heading3"), true);
            for line in t.create_sql.trim().lines() {
                docx_paragraph(&mut body, line, None, false);
            }
        }
    }

    if opts.include_other_objects && !snap.objects.is_empty() {
        docx_paragraph(
            &mut body,
            "Views, Routines, Triggers & Events",
            Some("Heading2"),
            true,
        );
        let obj_rows: Vec<Vec<String>> = snap
            .objects
            .iter()
            .map(|o| vec![o.kind.keyword().to_owned(), o.name.clone()])
            .collect();
        docx_table(&mut body, &["Type", "Name"], &obj_rows);
    }

    let document_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
         <w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/>\
         <w:pgMar w:top=\"1134\" w:right=\"1134\" w:bottom=\"1134\" w:left=\"1134\"/></w:sectPr></w:body></w:document>"
    );

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;

    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:spacing w:before="240" w:after="120"/></w:pPr><w:rPr><w:b/><w:color w:val="0F766E"/><w:sz w:val="32"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:pPr><w:spacing w:before="220" w:after="80"/></w:pPr><w:rPr><w:b/><w:color w:val="134E4A"/><w:sz w:val="26"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:pPr><w:spacing w:before="160" w:after="60"/></w:pPr><w:rPr><w:b/><w:color w:val="374151"/><w:sz w:val="22"/></w:rPr></w:style>
</w:styles>"#;

    let file = File::create(path).map_err(|e| format!("Could not create .docx file: {e}"))?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    zip.write_entry("[Content_Types].xml", content_types.as_bytes())
        .map_err(|e| e.to_string())?;
    zip.write_entry("_rels/.rels", rels.as_bytes())
        .map_err(|e| e.to_string())?;
    zip.write_entry("word/_rels/document.xml.rels", doc_rels.as_bytes())
        .map_err(|e| e.to_string())?;
    zip.write_entry("word/styles.xml", styles_xml.as_bytes())
        .map_err(|e| e.to_string())?;
    zip.write_entry("word/document.xml", document_xml.as_bytes())
        .map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())
}

pub fn export_dictionary_to_file(
    path: &Path,
    format: DictionaryFormat,
    snap: &SchemaSnapshot,
    selected_tables: &HashSet<String>,
    opts: &DictionaryOptions,
) -> Result<(), String> {
    match format {
        DictionaryFormat::Markdown => {
            let content = render_dictionary_markdown(snap, selected_tables, opts);
            std::fs::write(path, content).map_err(|e| format!("Could not write Markdown file: {e}"))
        }
        DictionaryFormat::Html => {
            let content = render_dictionary_html(snap, selected_tables, opts);
            std::fs::write(path, content).map_err(|e| format!("Could not write HTML file: {e}"))
        }
        DictionaryFormat::Docx => write_dictionary_docx(path, snap, selected_tables, opts),
    }
}

// ============================================================================
// #13 Code Generation (Java / MyBatis / Rust / TypeScript / Go / SQL CRUD)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CodegenTarget {
    #[default]
    JavaEntity,
    MyBatisMapperXml,
    RustStruct,
    TypeScriptInterface,
    GoStruct,
    SqlCrudTemplates,
}

impl CodegenTarget {
    pub const ALL: [Self; 6] = [
        Self::JavaEntity,
        Self::MyBatisMapperXml,
        Self::RustStruct,
        Self::TypeScriptInterface,
        Self::GoStruct,
        Self::SqlCrudTemplates,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::JavaEntity => "Java Entity",
            Self::MyBatisMapperXml => "MyBatis Mapper XML",
            Self::RustStruct => "Rust Struct (serde)",
            Self::TypeScriptInterface => "TypeScript Interface",
            Self::GoStruct => "Go Struct",
            Self::SqlCrudTemplates => "SQL CRUD Templates",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::JavaEntity => "java",
            Self::MyBatisMapperXml => "xml",
            Self::RustStruct => "rs",
            Self::TypeScriptInterface => "ts",
            Self::GoStruct => "go",
            Self::SqlCrudTemplates => "sql",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CodegenOptions {
    pub target: CodegenTarget,
    pub package_name: String,
    pub strip_table_prefix: String,
    pub use_lombok: bool,
    pub use_mybatis_plus: bool,
    pub camel_case_fields: bool,
}

impl Default for CodegenOptions {
    fn default() -> Self {
        Self {
            target: CodegenTarget::JavaEntity,
            package_name: "com.example.model".into(),
            strip_table_prefix: String::new(),
            use_lombok: true,
            use_mybatis_plus: false,
            camel_case_fields: true,
        }
    }
}

pub fn to_pascal_case(input: &str) -> String {
    let mut out = String::new();
    for part in input.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(&chars.as_str().to_ascii_lowercase());
        }
    }
    if out.is_empty() { "Entity".into() } else { out }
}

pub fn to_camel_case(input: &str) -> String {
    let pascal = to_pascal_case(input);
    let mut chars = pascal.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_lowercase(), chars.as_str()),
        None => "field".into(),
    }
}

fn base_sql_type(column_type: &str) -> String {
    let lower = column_type.trim().to_ascii_lowercase();
    lower
        .split(|c: char| c == '(' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .to_owned()
}

fn java_type(col: &TableColumnDef) -> (&'static str, Option<&'static str>) {
    let lower = col.column_type.to_ascii_lowercase();
    let base = base_sql_type(&col.column_type);
    if base == "tinyint" && lower.starts_with("tinyint(1)") {
        return ("Boolean", None);
    }
    match base.as_str() {
        "bigint" => ("Long", None),
        "int" | "integer" | "mediumint" | "smallint" | "tinyint" | "year" => ("Integer", None),
        "decimal" | "numeric" => ("BigDecimal", Some("java.math.BigDecimal")),
        "double" => ("Double", None),
        "float" => ("Float", None),
        "bit" => ("Boolean", None),
        "date" => ("LocalDate", Some("java.time.LocalDate")),
        "time" => ("LocalTime", Some("java.time.LocalTime")),
        "datetime" | "timestamp" => ("LocalDateTime", Some("java.time.LocalDateTime")),
        "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" => {
            ("byte[]", None)
        }
        _ => ("String", None),
    }
}

fn jdbc_type(col: &TableColumnDef) -> &'static str {
    match base_sql_type(&col.column_type).as_str() {
        "bigint" => "BIGINT",
        "int" | "integer" | "mediumint" => "INTEGER",
        "smallint" => "SMALLINT",
        "tinyint" => "TINYINT",
        "decimal" | "numeric" => "DECIMAL",
        "double" => "DOUBLE",
        "float" => "FLOAT",
        "bit" => "BIT",
        "date" => "DATE",
        "time" => "TIME",
        "datetime" | "timestamp" => "TIMESTAMP",
        "char" => "CHAR",
        "text" | "tinytext" | "mediumtext" | "longtext" => "LONGVARCHAR",
        "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" => "VARBINARY",
        _ => "VARCHAR",
    }
}

fn rust_type(col: &TableColumnDef) -> String {
    let lower = col.column_type.to_ascii_lowercase();
    let unsigned = lower.contains("unsigned");
    let base = base_sql_type(&col.column_type);
    let inner = if base == "tinyint" && lower.starts_with("tinyint(1)") {
        "bool"
    } else {
        match base.as_str() {
            "bigint" => {
                if unsigned {
                    "u64"
                } else {
                    "i64"
                }
            }
            "int" | "integer" | "mediumint" => {
                if unsigned {
                    "u32"
                } else {
                    "i32"
                }
            }
            "smallint" | "year" => {
                if unsigned {
                    "u16"
                } else {
                    "i16"
                }
            }
            "tinyint" => {
                if unsigned {
                    "u8"
                } else {
                    "i8"
                }
            }
            "float" => "f32",
            "double" => "f64",
            "bit" => "bool",
            "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" => "Vec<u8>",
            "json" => "serde_json::Value",
            _ => "String",
        }
    };
    if col.nullable {
        format!("Option<{inner}>")
    } else {
        inner.to_owned()
    }
}

fn ts_type(col: &TableColumnDef) -> String {
    let lower = col.column_type.to_ascii_lowercase();
    let base = base_sql_type(&col.column_type);
    let inner = if (base == "tinyint" && lower.starts_with("tinyint(1)")) || base == "bit" {
        "boolean"
    } else {
        match base.as_str() {
            "int" | "integer" | "mediumint" | "smallint" | "tinyint" | "year" | "float"
            | "double" => "number",
            "json" => "Record<string, unknown>",
            _ => "string",
        }
    };
    if col.nullable {
        format!("{inner} | null")
    } else {
        inner.to_owned()
    }
}

fn go_type(col: &TableColumnDef) -> String {
    let lower = col.column_type.to_ascii_lowercase();
    let unsigned = lower.contains("unsigned");
    let base = base_sql_type(&col.column_type);
    let inner = if (base == "tinyint" && lower.starts_with("tinyint(1)")) || base == "bit" {
        "bool"
    } else {
        match base.as_str() {
            "bigint" => {
                if unsigned {
                    "uint64"
                } else {
                    "int64"
                }
            }
            "int" | "integer" | "mediumint" | "smallint" | "tinyint" | "year" => {
                if unsigned {
                    "uint32"
                } else {
                    "int32"
                }
            }
            "float" | "double" => "float64",
            "date" | "datetime" | "timestamp" => "time.Time",
            "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" => "[]byte",
            _ => "string",
        }
    };
    if col.nullable && inner != "[]byte" {
        format!("*{inner}")
    } else {
        inner.to_owned()
    }
}

pub fn generate_code(structure: &TableStructure, opts: &CodegenOptions) -> String {
    let raw_name = if !opts.strip_table_prefix.is_empty() {
        structure
            .name
            .strip_prefix(opts.strip_table_prefix.as_str())
            .unwrap_or(&structure.name)
    } else {
        &structure.name
    };
    let class_name = to_pascal_case(raw_name);
    let pks = pk_col_set(structure);

    match opts.target {
        CodegenTarget::JavaEntity => {
            let mut imports = std::collections::BTreeSet::new();
            if opts.use_lombok {
                imports.insert("lombok.Data");
            }
            if opts.use_mybatis_plus {
                imports.insert("com.baomidou.mybatisplus.annotation.TableName");
                imports.insert("com.baomidou.mybatisplus.annotation.TableField");
                imports.insert("com.baomidou.mybatisplus.annotation.TableId");
            }
            for col in &structure.columns {
                if let (_, Some(imp)) = java_type(col) {
                    imports.insert(imp);
                }
            }
            let mut out = String::new();
            if !opts.package_name.trim().is_empty() {
                let _ = writeln!(out, "package {};\n", opts.package_name.trim());
            }
            for imp in imports {
                let _ = writeln!(out, "import {imp};");
            }
            out.push('\n');
            if !structure.comment.is_empty() {
                let _ = writeln!(out, "/**\n * {}\n */", structure.comment);
            }
            if opts.use_lombok {
                out.push_str("@Data\n");
            }
            if opts.use_mybatis_plus {
                let _ = writeln!(out, "@TableName(\"{}\")", structure.name);
            }
            let _ = writeln!(out, "public class {class_name} {{\n");
            for col in &structure.columns {
                let (jtype, _) = java_type(col);
                let field = if opts.camel_case_fields {
                    to_camel_case(&col.name)
                } else {
                    col.name.clone()
                };
                if !col.comment.is_empty() {
                    let _ = writeln!(out, "    /** {} */", col.comment);
                }
                if opts.use_mybatis_plus {
                    if pks.contains(&col.name.to_ascii_lowercase()) {
                        let _ = writeln!(out, "    @TableId(\"{}\")", col.name);
                    } else {
                        let _ = writeln!(out, "    @TableField(\"{}\")", col.name);
                    }
                }
                let _ = writeln!(out, "    private {jtype} {field};\n");
            }
            out.push_str("}\n");
            out
        }
        CodegenTarget::MyBatisMapperXml => {
            let ns = if opts.package_name.trim().is_empty() {
                format!("{class_name}Mapper")
            } else {
                format!("{}.{class_name}Mapper", opts.package_name.trim())
            };
            let entity_fqn = if opts.package_name.trim().is_empty() {
                class_name.clone()
            } else {
                format!("{}.{class_name}", opts.package_name.trim())
            };
            let pk_cols: Vec<&TableColumnDef> = structure
                .columns
                .iter()
                .filter(|c| pks.contains(&c.name.to_ascii_lowercase()))
                .collect();
            let first_pk = pk_cols
                .first()
                .copied()
                .or_else(|| structure.columns.first());
            let mut out = String::new();
            out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
            out.push_str("<!DOCTYPE mapper PUBLIC \"-//mybatis.org//DTD Mapper 3.0//EN\" \"http://mybatis.org/dtd/mybatis-3-mapper.dtd\">\n");
            let _ = writeln!(out, "<mapper namespace=\"{ns}\">\n");
            let _ = writeln!(
                out,
                "  <resultMap id=\"BaseResultMap\" type=\"{entity_fqn}\">"
            );
            for col in &structure.columns {
                let tag = if pks.contains(&col.name.to_ascii_lowercase()) {
                    "id"
                } else {
                    "result"
                };
                let prop = if opts.camel_case_fields {
                    to_camel_case(&col.name)
                } else {
                    col.name.clone()
                };
                let _ = writeln!(
                    out,
                    "    <{tag} column=\"{}\" jdbcType=\"{}\" property=\"{prop}\" />",
                    col.name,
                    jdbc_type(col)
                );
            }
            out.push_str("  </resultMap>\n\n");

            let cols_csv = structure
                .columns
                .iter()
                .map(|c| db::identifier(&c.name))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                out,
                "  <sql id=\"Base_Column_List\">\n    {cols_csv}\n  </sql>\n"
            );

            let tbl_id = db::identifier(&structure.name);
            if let Some(pk) = first_pk {
                let pk_prop = if opts.camel_case_fields {
                    to_camel_case(&pk.name)
                } else {
                    pk.name.clone()
                };
                let _ = writeln!(
                    out,
                    "  <select id=\"selectByPrimaryKey\" resultMap=\"BaseResultMap\">\n\
                     \x20   SELECT <include refid=\"Base_Column_List\" />\n\
                     \x20   FROM {tbl_id}\n\
                     \x20   WHERE {} = #{{{pk_prop},jdbcType={}}}\n\
                     \x20 </select>\n",
                    db::identifier(&pk.name),
                    jdbc_type(pk)
                );
            }

            let params_csv = structure
                .columns
                .iter()
                .map(|c| {
                    let prop = if opts.camel_case_fields {
                        to_camel_case(&c.name)
                    } else {
                        c.name.clone()
                    };
                    format!("#{{{prop},jdbcType={}}}", jdbc_type(c))
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                out,
                "  <insert id=\"insert\" parameterType=\"{entity_fqn}\">\n\
                 \x20   INSERT INTO {tbl_id} ({cols_csv})\n\
                 \x20   VALUES ({params_csv})\n\
                 \x20 </insert>\n"
            );

            if let Some(pk) = first_pk {
                let pk_prop = if opts.camel_case_fields {
                    to_camel_case(&pk.name)
                } else {
                    pk.name.clone()
                };
                let _ = writeln!(
                    out,
                    "  <update id=\"updateByPrimaryKeySelective\" parameterType=\"{entity_fqn}\">\n\
                     \x20   UPDATE {tbl_id}\n\
                     \x20   <set>"
                );
                for col in &structure.columns {
                    if pks.contains(&col.name.to_ascii_lowercase()) {
                        continue;
                    }
                    let prop = if opts.camel_case_fields {
                        to_camel_case(&col.name)
                    } else {
                        col.name.clone()
                    };
                    let _ = writeln!(
                        out,
                        "      <if test=\"{prop} != null\">{} = #{{{prop},jdbcType={}}},</if>",
                        db::identifier(&col.name),
                        jdbc_type(col)
                    );
                }
                let _ = writeln!(
                    out,
                    "    </set>\n\
                     \x20   WHERE {} = #{{{pk_prop},jdbcType={}}}\n\
                     \x20 </update>\n",
                    db::identifier(&pk.name),
                    jdbc_type(pk)
                );
                let _ = writeln!(
                    out,
                    "  <delete id=\"deleteByPrimaryKey\">\n\
                     \x20   DELETE FROM {tbl_id}\n\
                     \x20   WHERE {} = #{{{pk_prop},jdbcType={}}}\n\
                     \x20 </delete>\n",
                    db::identifier(&pk.name),
                    jdbc_type(pk)
                );
            }
            out.push_str("</mapper>\n");
            out
        }
        CodegenTarget::RustStruct => {
            let mut out = String::from("use serde::{Deserialize, Serialize};\n\n");
            if !structure.comment.is_empty() {
                let _ = writeln!(out, "/// {}", structure.comment);
            }
            out.push_str("#[derive(Clone, Debug, Deserialize, Serialize)]\n");
            let _ = writeln!(out, "pub struct {class_name} {{");
            for col in &structure.columns {
                if !col.comment.is_empty() {
                    let _ = writeln!(out, "    /// {}", col.comment);
                }
                let fname = col.name.to_ascii_lowercase();
                if fname != col.name {
                    let _ = writeln!(out, "    #[serde(rename = \"{}\")]", col.name);
                }
                let _ = writeln!(out, "    pub {fname}: {},", rust_type(col));
            }
            out.push_str("}\n");
            out
        }
        CodegenTarget::TypeScriptInterface => {
            let mut out = String::new();
            if !structure.comment.is_empty() {
                let _ = writeln!(out, "/** {} */", structure.comment);
            }
            let _ = writeln!(out, "export interface {class_name} {{");
            for col in &structure.columns {
                if !col.comment.is_empty() {
                    let _ = writeln!(out, "  /** {} */", col.comment);
                }
                let field = if opts.camel_case_fields {
                    to_camel_case(&col.name)
                } else {
                    col.name.clone()
                };
                let _ = writeln!(out, "  {field}: {};", ts_type(col));
            }
            out.push_str("}\n");
            out
        }
        CodegenTarget::GoStruct => {
            let needs_time = structure.columns.iter().any(|c| {
                matches!(
                    base_sql_type(&c.column_type).as_str(),
                    "date" | "datetime" | "timestamp"
                )
            });
            let mut out = String::from("package model\n\n");
            if needs_time {
                out.push_str("import \"time\"\n\n");
            }
            if !structure.comment.is_empty() {
                let _ = writeln!(out, "// {class_name} {}", structure.comment);
            }
            let _ = writeln!(out, "type {class_name} struct {{");
            for col in &structure.columns {
                let gfield = to_pascal_case(&col.name);
                let json_key = if opts.camel_case_fields {
                    to_camel_case(&col.name)
                } else {
                    col.name.clone()
                };
                let comment = if col.comment.is_empty() {
                    String::new()
                } else {
                    format!(" // {}", col.comment)
                };
                let _ = writeln!(
                    out,
                    "\t{gfield} {} `db:\"{}\" json:\"{json_key}\"`{comment}",
                    go_type(col),
                    col.name
                );
            }
            out.push_str("}\n");
            out
        }
        CodegenTarget::SqlCrudTemplates => {
            let qual = format!(
                "{}.{}",
                db::identifier(&structure.schema),
                db::identifier(&structure.name)
            );
            let cols: Vec<String> = structure
                .columns
                .iter()
                .map(|c| db::identifier(&c.name))
                .collect();
            let non_auto_cols: Vec<&TableColumnDef> = structure
                .columns
                .iter()
                .filter(|c| !c.extra.to_ascii_lowercase().contains("auto_increment"))
                .collect();
            let pk_cols: Vec<&TableColumnDef> = structure
                .columns
                .iter()
                .filter(|c| pks.contains(&c.name.to_ascii_lowercase()))
                .collect();
            let where_pk = if pk_cols.is_empty() {
                structure
                    .columns
                    .first()
                    .map(|c| format!("{} = :{}", db::identifier(&c.name), c.name))
                    .unwrap_or_else(|| "1 = 1".into())
            } else {
                pk_cols
                    .iter()
                    .map(|c| format!("{} = :{}", db::identifier(&c.name), c.name))
                    .collect::<Vec<_>>()
                    .join(" AND ")
            };
            let set_clauses: Vec<String> = structure
                .columns
                .iter()
                .filter(|c| !pks.contains(&c.name.to_ascii_lowercase()))
                .map(|c| format!("    {} = :{}", db::identifier(&c.name), c.name))
                .collect();
            let ins_cols: Vec<String> = non_auto_cols
                .iter()
                .map(|c| db::identifier(&c.name))
                .collect();
            let ins_params: Vec<String> = non_auto_cols
                .iter()
                .map(|c| format!(":{}", c.name))
                .collect();
            format!(
                "-- SELECT\nSELECT\n    {}\nFROM {qual}\nWHERE {where_pk}\nLIMIT 100;\n\n\
                 -- INSERT\nINSERT INTO {qual} (\n    {}\n) VALUES (\n    {}\n);\n\n\
                 -- UPDATE\nUPDATE {qual}\nSET\n{}\nWHERE {where_pk}\nLIMIT 1;\n\n\
                 -- DELETE\nDELETE FROM {qual}\nWHERE {where_pk}\nLIMIT 1;\n",
                cols.join(",\n    "),
                ins_cols.join(",\n    "),
                ins_params.join(",\n    "),
                set_clauses.join(",\n")
            )
        }
    }
}

// ============================================================================
// #11 Mock / Test Data Generator
// ============================================================================

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MockColumnRule {
    SkipAutoIncrement,
    SequenceInt { start: i64, step: i64 },
    IntRange { min: i64, max: i64 },
    DecimalRange { min: i64, max: i64, scale: u8 },
    ChineseName,
    EnglishName,
    PhoneCn,
    Email,
    UuidV4,
    DateRange { start_year: i32, end_year: i32 },
    DateTimeRange { start_year: i32, end_year: i32 },
    Bool,
    ChoiceList { choices: String },
    ShortText { prefix: String },
    JsonObject,
    ForeignKeySample { parent_label: String },
    Constant { value: String },
}

impl MockColumnRule {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::SkipAutoIncrement => "Auto-increment (skip)",
            Self::SequenceInt { .. } => "Sequence integer",
            Self::IntRange { .. } => "Random integer range",
            Self::DecimalRange { .. } => "Random decimal range",
            Self::ChineseName => "Chinese full name",
            Self::EnglishName => "English full name",
            Self::PhoneCn => "Mobile phone (CN)",
            Self::Email => "Email address",
            Self::UuidV4 => "UUID v4",
            Self::DateRange { .. } => "Date range",
            Self::DateTimeRange { .. } => "DateTime range",
            Self::Bool => "Boolean (0 / 1)",
            Self::ChoiceList { .. } => "Choice list (CSV)",
            Self::ShortText { .. } => "Random text",
            Self::JsonObject => "JSON object",
            Self::ForeignKeySample { .. } => "Foreign key sample",
            Self::Constant { .. } => "Constant value",
        }
    }

    pub fn is_numeric_literal(&self) -> bool {
        matches!(
            self,
            Self::SequenceInt { .. }
                | Self::IntRange { .. }
                | Self::DecimalRange { .. }
                | Self::Bool
        )
    }
}

#[derive(Clone, Debug)]
pub struct MockColumnPlan {
    pub column_name: String,
    pub column_type: String,
    pub nullable: bool,
    pub null_percent: u8,
    pub rule: MockColumnRule,
    pub fk_values: Vec<String>,
    pub fk_is_numeric: bool,
}

#[derive(Clone, Debug)]
pub struct MockPlan {
    pub schema: String,
    pub table: String,
    pub row_count: usize,
    pub batch_size: usize,
    pub seed: u64,
    pub columns: Vec<MockColumnPlan>,
}

#[derive(Clone, Debug)]
pub enum MockProgress {
    Running { inserted: usize, total: usize },
    Done { inserted: usize, cancelled: bool },
    Error(String),
}

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range_usize(&mut self, len: usize) -> usize {
        if len <= 1 {
            0
        } else {
            (self.next_u64() as usize) % len
        }
    }

    fn range_i64(&mut self, min: i64, max: i64) -> i64 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        let span = (hi as i128 - lo as i128 + 1).max(1) as u128;
        let offset = (self.next_u64() as u128 % span) as i128;
        (lo as i128 + offset) as i64
    }
}

fn parse_enum_choices(column_type: &str) -> Option<String> {
    let lower = column_type.to_ascii_lowercase();
    if !(lower.starts_with("enum(") || lower.starts_with("set(")) {
        return None;
    }
    let start = column_type.find('(')? + 1;
    let end = column_type.rfind(')')?;
    if end <= start {
        return None;
    }
    let inner = &column_type[start..end];
    let vals: Vec<String> = inner
        .split(',')
        .map(|s| s.trim().trim_matches('\'').to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    (!vals.is_empty()).then(|| vals.join(", "))
}

pub fn infer_mock_plan(
    structure: &TableStructure,
    fks: &[TableForeignKeyDef],
    fk_samples: &HashMap<String, Vec<String>>,
) -> MockPlan {
    let mut fk_map: HashMap<String, &TableForeignKeyDef> = HashMap::new();
    for fk in fks {
        if fk.columns.len() == 1 {
            fk_map.insert(fk.columns[0].to_ascii_lowercase(), fk);
        }
    }

    let columns = structure
        .columns
        .iter()
        .map(|col| {
            let lower_name = col.name.to_ascii_lowercase();
            let base = base_sql_type(&col.column_type);
            let is_auto = col.extra.to_ascii_lowercase().contains("auto_increment");
            let fk_vals = fk_samples.get(&lower_name).cloned().unwrap_or_default();
            let fk_is_numeric = matches!(
                base.as_str(),
                "bigint" | "int" | "integer" | "mediumint" | "smallint" | "tinyint"
            );

            let rule = if is_auto {
                MockColumnRule::SkipAutoIncrement
            } else if let Some(fk) = fk_map.get(&lower_name) {
                MockColumnRule::ForeignKeySample {
                    parent_label: format!(
                        "{}.{}",
                        fk.referenced_table,
                        fk.referenced_columns.first().map_or("", String::as_str)
                    ),
                }
            } else if let Some(choices) = parse_enum_choices(&col.column_type) {
                MockColumnRule::ChoiceList { choices }
            } else if (base == "tinyint"
                && col
                    .column_type
                    .to_ascii_lowercase()
                    .starts_with("tinyint(1)"))
                || base == "bit"
                || lower_name.starts_with("is_")
                || lower_name.starts_with("has_")
            {
                MockColumnRule::Bool
            } else if matches!(base.as_str(), "decimal" | "numeric" | "float" | "double") {
                MockColumnRule::DecimalRange {
                    min: 10,
                    max: 9999,
                    scale: 2,
                }
            } else if matches!(
                base.as_str(),
                "bigint" | "int" | "integer" | "mediumint" | "smallint" | "tinyint"
            ) {
                if lower_name == "id" || lower_name.ends_with("_id") {
                    MockColumnRule::IntRange { min: 1, max: 1000 }
                } else if lower_name.contains("status") || lower_name.contains("type") {
                    MockColumnRule::IntRange { min: 0, max: 4 }
                } else {
                    MockColumnRule::IntRange { min: 1, max: 10000 }
                }
            } else if base == "date" {
                MockColumnRule::DateRange {
                    start_year: 2024,
                    end_year: 2026,
                }
            } else if matches!(base.as_str(), "datetime" | "timestamp") {
                MockColumnRule::DateTimeRange {
                    start_year: 2024,
                    end_year: 2026,
                }
            } else if base == "json" {
                MockColumnRule::JsonObject
            } else if lower_name.contains("email") || lower_name.contains("mail") {
                MockColumnRule::Email
            } else if lower_name.contains("phone")
                || lower_name.contains("mobile")
                || lower_name.contains("tel")
            {
                MockColumnRule::PhoneCn
            } else if lower_name.contains("uuid") || lower_name.contains("guid") {
                MockColumnRule::UuidV4
            } else if lower_name.contains("name")
                || lower_name.contains("author")
                || lower_name.contains("owner")
            {
                MockColumnRule::ChineseName
            } else if lower_name.contains("status") || lower_name.contains("state") {
                MockColumnRule::ChoiceList {
                    choices: "ACTIVE, PENDING, COMPLETED, CANCELLED".into(),
                }
            } else {
                MockColumnRule::ShortText {
                    prefix: col.name.clone(),
                }
            };

            MockColumnPlan {
                column_name: col.name.clone(),
                column_type: col.column_type.clone(),
                nullable: col.nullable,
                null_percent: if col.nullable && !is_auto { 5 } else { 0 },
                rule,
                fk_values: fk_vals,
                fk_is_numeric,
            }
        })
        .collect();

    MockPlan {
        schema: structure.schema.clone(),
        table: structure.name.clone(),
        row_count: 100,
        batch_size: 200,
        seed: 2026,
        columns,
    }
}

const CN_SURNAMES: &[&str] = &[
    "张", "王", "李", "赵", "陈", "刘", "杨", "黄", "周", "吴", "徐", "孙", "胡", "朱", "高", "林",
];
const CN_GIVEN: &[&str] = &[
    "伟", "芳", "娜", "敏", "静", "磊", "洋", "勇", "艳", "杰", "明", "秀", "强", "晨", "宇", "轩",
    "涵", "嘉", "泽", "宁",
];
const EN_FIRST: &[&str] = &[
    "Alice", "Bob", "Carol", "David", "Emma", "Frank", "Grace", "Henry", "Ivy", "Jack", "Kate",
    "Liam",
];
const EN_LAST: &[&str] = &[
    "Smith", "Johnson", "Brown", "Taylor", "Wilson", "Moore", "Clark", "Lewis", "Walker", "Hall",
];
const CN_PHONE_PREFIX: &[&str] = &["138", "139", "150", "158", "186", "188", "135", "177"];

fn generate_cell_sql(col: &MockColumnPlan, row_idx: usize, rng: &mut XorShift64) -> String {
    if col.nullable && col.null_percent > 0 && (rng.next_u64() % 100) < u64::from(col.null_percent)
    {
        return "NULL".into();
    }
    match &col.rule {
        MockColumnRule::SkipAutoIncrement => "DEFAULT".into(),
        MockColumnRule::SequenceInt { start, step } => {
            (start.saturating_add(step.saturating_mul(row_idx as i64))).to_string()
        }
        MockColumnRule::IntRange { min, max } => rng.range_i64(*min, *max).to_string(),
        MockColumnRule::DecimalRange { min, max, scale } => {
            let scale_u = (*scale).min(6) as u32;
            let whole = rng.range_i64(*min, *max);
            if scale_u == 0 {
                whole.to_string()
            } else {
                let modulo = 10_u64.pow(scale_u);
                let frac = rng.next_u64() % modulo;
                format!("{whole}.{frac:0width$}", width = scale_u as usize)
            }
        }
        MockColumnRule::ChineseName => {
            let s = CN_SURNAMES[rng.range_usize(CN_SURNAMES.len())];
            let g1 = CN_GIVEN[rng.range_usize(CN_GIVEN.len())];
            let g2 = if rng.next_u64().is_multiple_of(2) {
                CN_GIVEN[rng.range_usize(CN_GIVEN.len())]
            } else {
                ""
            };
            db::format_sql_string(&format!("{s}{g1}{g2}"), false)
        }
        MockColumnRule::EnglishName => {
            let f = EN_FIRST[rng.range_usize(EN_FIRST.len())];
            let l = EN_LAST[rng.range_usize(EN_LAST.len())];
            db::format_sql_string(&format!("{f} {l}"), false)
        }
        MockColumnRule::PhoneCn => {
            let pre = CN_PHONE_PREFIX[rng.range_usize(CN_PHONE_PREFIX.len())];
            let tail = rng.next_u64() % 100_000_000;
            db::format_sql_string(&format!("{pre}{tail:08}"), false)
        }
        MockColumnRule::Email => {
            let f = EN_FIRST[rng.range_usize(EN_FIRST.len())].to_ascii_lowercase();
            let n = rng.next_u64() % 9999;
            db::format_sql_string(&format!("{f}{n}@example.com"), false)
        }
        MockColumnRule::UuidV4 => {
            let a = rng.next_u64();
            let b = rng.next_u64();
            let s = format!(
                "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
                (a >> 32) as u32,
                ((a >> 16) & 0xFFFF) as u16,
                (a & 0x0FFF) as u16,
                (((b >> 48) & 0x3FFF) | 0x8000) as u16,
                b & 0xFFFF_FFFF_FFFF
            );
            db::format_sql_string(&s, false)
        }
        MockColumnRule::DateRange {
            start_year,
            end_year,
        } => {
            let y = rng.range_i64(i64::from(*start_year), i64::from(*end_year));
            let m = rng.range_i64(1, 12);
            let d = rng.range_i64(1, 28);
            db::format_sql_string(&format!("{y:04}-{m:02}-{d:02}"), false)
        }
        MockColumnRule::DateTimeRange {
            start_year,
            end_year,
        } => {
            let y = rng.range_i64(i64::from(*start_year), i64::from(*end_year));
            let m = rng.range_i64(1, 12);
            let d = rng.range_i64(1, 28);
            let hh = rng.range_i64(0, 23);
            let mm = rng.range_i64(0, 59);
            let ss = rng.range_i64(0, 59);
            db::format_sql_string(
                &format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}"),
                false,
            )
        }
        MockColumnRule::Bool => (rng.next_u64() % 2).to_string(),
        MockColumnRule::ChoiceList { choices } => {
            let list: Vec<&str> = choices
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let picked = if list.is_empty() {
                "value"
            } else {
                list[rng.range_usize(list.len())]
            };
            db::format_sql_string(picked, false)
        }
        MockColumnRule::ShortText { prefix } => {
            let n = rng.next_u64() % 100_000;
            db::format_sql_string(&format!("{prefix}_{n}"), false)
        }
        MockColumnRule::JsonObject => {
            let n = rng.next_u64() % 1000;
            db::format_sql_string(&format!(r#"{{"tag":"mock","seq":{n}}}"#), false)
        }
        MockColumnRule::ForeignKeySample { .. } => {
            if col.fk_values.is_empty() {
                if col.nullable {
                    "NULL".into()
                } else {
                    "1".into()
                }
            } else {
                let picked = &col.fk_values[rng.range_usize(col.fk_values.len())];
                if col.fk_is_numeric && db::is_sql_decimal_literal(picked) {
                    picked.clone()
                } else {
                    db::format_sql_string(picked, false)
                }
            }
        }
        MockColumnRule::Constant { value } => {
            if value.eq_ignore_ascii_case("NULL") {
                "NULL".into()
            } else if col.rule.is_numeric_literal() {
                value.clone()
            } else {
                db::format_sql_string(value, false)
            }
        }
    }
}

pub fn generate_mock_insert_sql(plan: &MockPlan, max_rows: usize) -> String {
    let active_cols: Vec<&MockColumnPlan> = plan
        .columns
        .iter()
        .filter(|c| !matches!(c.rule, MockColumnRule::SkipAutoIncrement))
        .collect();
    if active_cols.is_empty() || max_rows == 0 {
        return "-- No writable columns configured for mock generation.\n".into();
    }
    let qual = format!(
        "{}.{}",
        db::identifier(&plan.schema),
        db::identifier(&plan.table)
    );
    let col_list = active_cols
        .iter()
        .map(|c| db::identifier(&c.column_name))
        .collect::<Vec<_>>()
        .join(", ");
    let mut rng = XorShift64::new(plan.seed);
    let count = plan.row_count.min(max_rows);
    let batch_sz = plan.batch_size.clamp(1, 1000);
    let mut out = format!(
        "-- Mock data for {qual} ({count} rows, seed={})\n",
        plan.seed
    );
    let mut i = 0usize;
    while i < count {
        let end = (i + batch_sz).min(count);
        let _ = writeln!(out, "INSERT INTO {qual} ({col_list}) VALUES");
        for r in i..end {
            out.push_str("  (");
            for (ci, col) in active_cols.iter().enumerate() {
                if ci > 0 {
                    out.push_str(", ");
                }
                out.push_str(&generate_cell_sql(col, r, &mut rng));
            }
            if r + 1 < end {
                out.push_str("),\n");
            } else {
                out.push_str(");\n");
            }
        }
        i = end;
    }
    out
}

pub fn run_mock_insert(
    conn: &mut Conn,
    plan: &MockPlan,
    cancel: &Arc<AtomicBool>,
    mut report: impl FnMut(MockProgress),
) {
    let active_cols: Vec<&MockColumnPlan> = plan
        .columns
        .iter()
        .filter(|c| !matches!(c.rule, MockColumnRule::SkipAutoIncrement))
        .collect();
    if active_cols.is_empty() {
        report(MockProgress::Error(
            "No writable columns selected for mock insert.".into(),
        ));
        return;
    }
    let qual = format!(
        "{}.{}",
        db::identifier(&plan.schema),
        db::identifier(&plan.table)
    );
    let col_list = active_cols
        .iter()
        .map(|c| db::identifier(&c.column_name))
        .collect::<Vec<_>>()
        .join(", ");
    let total = plan.row_count.clamp(1, 200_000);
    let batch_sz = plan.batch_size.clamp(1, 2_000);
    let mut rng = XorShift64::new(plan.seed);
    let mut inserted = 0usize;

    let mut i = 0usize;
    while i < total {
        if cancel.load(Ordering::Relaxed) {
            report(MockProgress::Done {
                inserted,
                cancelled: true,
            });
            return;
        }
        let end = (i + batch_sz).min(total);
        let mut tuples = Vec::with_capacity(end - i);
        for r in i..end {
            let mut t = String::from("(");
            for (ci, col) in active_cols.iter().enumerate() {
                if ci > 0 {
                    t.push_str(", ");
                }
                t.push_str(&generate_cell_sql(col, r, &mut rng));
            }
            t.push(')');
            tuples.push(t);
        }
        let sql = format!(
            "INSERT INTO {qual} ({col_list}) VALUES {}",
            tuples.join(", ")
        );
        if let Err(err) = conn
            .query_drop("START TRANSACTION")
            .and_then(|()| conn.query_drop(&sql))
            .and_then(|()| conn.query_drop("COMMIT"))
        {
            let _ = conn.query_drop("ROLLBACK");
            report(MockProgress::Error(format!(
                "Insert failed at row {}: {err}",
                inserted + 1
            )));
            return;
        }
        inserted += end - i;
        i = end;
        report(MockProgress::Running { inserted, total });
    }
    report(MockProgress::Done {
        inserted,
        cancelled: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TableIndexDef;
    use crate::schema_diff::TableSnapshot;

    fn sample_structure() -> TableStructure {
        TableStructure {
            schema: "shop".into(),
            name: "t_order_item".into(),
            engine: "InnoDB".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
            comment: "Order line items".into(),
            columns: vec![
                TableColumnDef {
                    name: "id".into(),
                    column_type: "bigint unsigned".into(),
                    nullable: false,
                    extra: "auto_increment".into(),
                    comment: "Primary key".into(),
                    ..Default::default()
                },
                TableColumnDef {
                    name: "customer_name".into(),
                    column_type: "varchar(64)".into(),
                    nullable: false,
                    comment: "Customer full name".into(),
                    ..Default::default()
                },
                TableColumnDef {
                    name: "phone".into(),
                    column_type: "varchar(20)".into(),
                    nullable: true,
                    ..Default::default()
                },
                TableColumnDef {
                    name: "amount".into(),
                    column_type: "decimal(10,2)".into(),
                    nullable: false,
                    ..Default::default()
                },
                TableColumnDef {
                    name: "status".into(),
                    column_type: "enum('NEW','PAID','CANCELLED')".into(),
                    nullable: false,
                    ..Default::default()
                },
                TableColumnDef {
                    name: "order_id".into(),
                    column_type: "bigint".into(),
                    nullable: false,
                    ..Default::default()
                },
            ],
            indexes: vec![TableIndexDef {
                name: "PRIMARY".into(),
                unique: true,
                columns: vec!["id".into()],
                index_type: "BTREE".into(),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn exports_dictionary_markdown_html_and_valid_docx_zip() {
        let structure = sample_structure();
        let snap = SchemaSnapshot {
            schema: "shop".into(),
            tables: vec![TableSnapshot {
                structure,
                foreign_keys: vec![TableForeignKeyDef {
                    name: "fk_order".into(),
                    table: "t_order_item".into(),
                    columns: vec!["order_id".into()],
                    referenced_schema: "shop".into(),
                    referenced_table: "t_order".into(),
                    referenced_columns: vec!["id".into()],
                    on_delete: "RESTRICT".into(),
                    on_update: "CASCADE".into(),
                }],
                create_sql: "CREATE TABLE `t_order_item` (`id` BIGINT PRIMARY KEY);".into(),
            }],
            objects: Vec::new(),
        };
        let opts = DictionaryOptions {
            include_ddl: true,
            ..Default::default()
        };
        let md = render_dictionary_markdown(&snap, &HashSet::new(), &opts);
        assert!(md.contains("# Data Dictionary: `shop`"));
        assert!(md.contains("`customer_name`"));
        assert!(md.contains("fk_order"));

        let html = render_dictionary_html(&snap, &HashSet::new(), &opts);
        assert!(html.contains("<table>"));
        assert!(html.contains("t_order_item"));

        let dir = std::env::temp_dir().join(format!("dockline_docx_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let docx_path = dir.join("dict.docx");
        write_dictionary_docx(&docx_path, &snap, &HashSet::new(), &opts).unwrap();
        let bytes = std::fs::read(&docx_path).unwrap();
        assert_eq!(&bytes[0..4], b"PK\x03\x04");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("word/document.xml"));
        assert!(text.contains("t_order_item"));
        let _ = std::fs::remove_file(&docx_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn generates_java_mybatis_rust_ts_go_and_sql_templates() {
        let s = sample_structure();
        let mut opts = CodegenOptions {
            strip_table_prefix: "t_".into(),
            use_mybatis_plus: true,
            ..Default::default()
        };
        let java = generate_code(&s, &opts);
        assert!(java.contains("public class OrderItem"));
        assert!(java.contains("private BigDecimal amount;"));
        assert!(java.contains("@TableId(\"id\")"));

        opts.target = CodegenTarget::MyBatisMapperXml;
        let xml = generate_code(&s, &opts);
        assert!(xml.contains("<resultMap id=\"BaseResultMap\""));
        assert!(xml.contains("selectByPrimaryKey"));

        opts.target = CodegenTarget::RustStruct;
        let rs = generate_code(&s, &opts);
        assert!(rs.contains("pub struct OrderItem"));
        assert!(rs.contains("pub phone: Option<String>,"));

        opts.target = CodegenTarget::TypeScriptInterface;
        let ts = generate_code(&s, &opts);
        assert!(ts.contains("export interface OrderItem"));
        assert!(ts.contains("phone: string | null;"));

        opts.target = CodegenTarget::GoStruct;
        let go = generate_code(&s, &opts);
        assert!(go.contains("type OrderItem struct"));
        assert!(go.contains("Phone *string"));

        opts.target = CodegenTarget::SqlCrudTemplates;
        let sql = generate_code(&s, &opts);
        assert!(sql.contains("INSERT INTO `shop`.`t_order_item`"));
        assert!(sql.contains("UPDATE `shop`.`t_order_item`"));
    }

    #[test]
    fn infers_mock_rules_respecting_enums_and_foreign_keys() {
        let s = sample_structure();
        let fks = vec![TableForeignKeyDef {
            name: "fk_order".into(),
            table: "t_order_item".into(),
            columns: vec!["order_id".into()],
            referenced_schema: "shop".into(),
            referenced_table: "t_order".into(),
            referenced_columns: vec!["id".into()],
            on_delete: "RESTRICT".into(),
            on_update: "RESTRICT".into(),
        }];
        let mut samples = HashMap::new();
        samples.insert("order_id".into(), vec!["101".into(), "102".into()]);
        let mut plan = infer_mock_plan(&s, &fks, &samples);
        plan.row_count = 5;
        let sql = generate_mock_insert_sql(&plan, 10);
        assert!(sql.contains("INSERT INTO `shop`.`t_order_item`"));
        assert!(!sql.contains("(`id`,"));
        assert!(sql.contains("101") || sql.contains("102"));
    }
}
