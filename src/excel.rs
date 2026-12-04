use crate::db::{Cell, ColumnMeta};
use flate2::read::DeflateDecoder;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

// ---------------------------------------------------------------------------
// Shared numeric & XML helpers
// ---------------------------------------------------------------------------

/// Parses a numeric cell safely for Excel numeric cells without losing precision
/// on >15-digit integers (such as 64-bit snowflake IDs) or leading-zero codes.
fn excel_number(cell: &Cell, meta: Option<&ColumnMeta>) -> Option<f64> {
    if !meta.is_some_and(|m| m.is_numeric) || matches!(cell, Cell::Null) {
        return None;
    }
    let s = cell.text().trim();
    if s.is_empty() {
        return None;
    }
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    if unsigned.len() > 1 && unsigned.starts_with('0') && !unsigned.starts_with("0.") {
        return None;
    }
    let digits = unsigned.chars().filter(|c| c.is_ascii_digit()).count();
    if digits > 15 {
        return None;
    }
    let v = s.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

fn col_letters(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn write_xml_escaped(w: &mut Vec<u8>, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => w.extend_from_slice(b"&amp;"),
            '<' => w.extend_from_slice(b"&lt;"),
            '>' => w.extend_from_slice(b"&gt;"),
            '"' => w.extend_from_slice(b"&quot;"),
            '\'' => w.extend_from_slice(b"&apos;"),
            '\t' | '\n' | '\r' => {
                let mut buf = [0u8; 4];
                w.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            c if (c as u32) < 0x20 => {}
            c => {
                let mut buf = [0u8; 4];
                w.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Minimal CRC-32 & ZIP writer (Stored method, zero external dependencies)
// ---------------------------------------------------------------------------

struct Crc32(u32);

impl Crc32 {
    fn new() -> Self {
        Self(0xFFFF_FFFF)
    }

    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u32::from(b);
            for _ in 0..8 {
                let mask = (self.0 & 1).wrapping_neg();
                self.0 = (self.0 >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
    }

    fn finalize(self) -> u32 {
        !self.0
    }
}

struct ZipEntry {
    name: String,
    crc32: u32,
    size: u32,
    local_header_offset: u32,
}

pub(crate) struct ZipWriter<W: Write + Seek> {
    inner: W,
    entries: Vec<ZipEntry>,
}

impl<W: Write + Seek> ZipWriter<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self {
            inner,
            entries: Vec::new(),
        }
    }

    pub(crate) fn write_entry(&mut self, name: &str, data: &[u8]) -> std::io::Result<()> {
        let mut crc = Crc32::new();
        crc.update(data);
        let crc32 = crc.finalize();
        let size = u32::try_from(data.len())
            .map_err(|_| std::io::Error::other("ZIP entry exceeds 4 GiB"))?;
        let offset = u32::try_from(self.inner.stream_position()?)
            .map_err(|_| std::io::Error::other("ZIP archive exceeds 4 GiB"))?;
        self.write_local_header(name, crc32, size)?;
        self.inner.write_all(data)?;
        self.entries.push(ZipEntry {
            name: name.to_owned(),
            crc32,
            size,
            local_header_offset: offset,
        });
        Ok(())
    }

    fn begin_streaming_entry(&mut self, name: &str) -> std::io::Result<(String, u64)> {
        let offset = self.inner.stream_position()?;
        self.write_local_header(name, 0, 0)?;
        Ok((name.to_owned(), offset))
    }

    fn finish_streaming_entry(
        &mut self,
        name: String,
        offset: u64,
        crc32: u32,
        size: u64,
    ) -> std::io::Result<()> {
        let end = self.inner.stream_position()?;
        let size32 =
            u32::try_from(size).map_err(|_| std::io::Error::other("ZIP entry exceeds 4 GiB"))?;
        let offset32 = u32::try_from(offset)
            .map_err(|_| std::io::Error::other("ZIP archive exceeds 4 GiB"))?;
        self.inner.seek(SeekFrom::Start(offset + 14))?;
        self.inner.write_all(&crc32.to_le_bytes())?;
        self.inner.write_all(&size32.to_le_bytes())?;
        self.inner.write_all(&size32.to_le_bytes())?;
        self.inner.seek(SeekFrom::Start(end))?;
        self.entries.push(ZipEntry {
            name,
            crc32,
            size: size32,
            local_header_offset: offset32,
        });
        Ok(())
    }

    fn write_local_header(&mut self, name: &str, crc32: u32, size: u32) -> std::io::Result<()> {
        let name_bytes = name.as_bytes();
        self.inner.write_all(&0x0403_4B50u32.to_le_bytes())?;
        self.inner.write_all(&20u16.to_le_bytes())?;
        self.inner.write_all(&0x0800u16.to_le_bytes())?;
        self.inner.write_all(&0u16.to_le_bytes())?;
        self.inner.write_all(&0u16.to_le_bytes())?;
        self.inner.write_all(&0x5421u16.to_le_bytes())?;
        self.inner.write_all(&crc32.to_le_bytes())?;
        self.inner.write_all(&size.to_le_bytes())?;
        self.inner.write_all(&size.to_le_bytes())?;
        self.inner
            .write_all(&(name_bytes.len() as u16).to_le_bytes())?;
        self.inner.write_all(&0u16.to_le_bytes())?;
        self.inner.write_all(name_bytes)?;
        Ok(())
    }

    pub(crate) fn finish(mut self) -> std::io::Result<()> {
        let cd_offset = u32::try_from(self.inner.stream_position()?)
            .map_err(|_| std::io::Error::other("ZIP archive exceeds 4 GiB"))?;
        for entry in &self.entries {
            let name_bytes = entry.name.as_bytes();
            self.inner.write_all(&0x0201_4B50u32.to_le_bytes())?;
            self.inner.write_all(&20u16.to_le_bytes())?;
            self.inner.write_all(&20u16.to_le_bytes())?;
            self.inner.write_all(&0x0800u16.to_le_bytes())?;
            self.inner.write_all(&0u16.to_le_bytes())?;
            self.inner.write_all(&0u16.to_le_bytes())?;
            self.inner.write_all(&0x5421u16.to_le_bytes())?;
            self.inner.write_all(&entry.crc32.to_le_bytes())?;
            self.inner.write_all(&entry.size.to_le_bytes())?;
            self.inner.write_all(&entry.size.to_le_bytes())?;
            self.inner
                .write_all(&(name_bytes.len() as u16).to_le_bytes())?;
            self.inner.write_all(&0u16.to_le_bytes())?;
            self.inner.write_all(&0u16.to_le_bytes())?;
            self.inner.write_all(&0u16.to_le_bytes())?;
            self.inner.write_all(&0u16.to_le_bytes())?;
            self.inner.write_all(&0u32.to_le_bytes())?;
            self.inner
                .write_all(&entry.local_header_offset.to_le_bytes())?;
            self.inner.write_all(name_bytes)?;
        }
        let cd_end = u32::try_from(self.inner.stream_position()?)
            .map_err(|_| std::io::Error::other("ZIP archive exceeds 4 GiB"))?;
        let cd_size = cd_end - cd_offset;
        let count = self.entries.len() as u16;
        self.inner.write_all(&0x0605_4B50u32.to_le_bytes())?;
        self.inner.write_all(&0u16.to_le_bytes())?;
        self.inner.write_all(&0u16.to_le_bytes())?;
        self.inner.write_all(&count.to_le_bytes())?;
        self.inner.write_all(&count.to_le_bytes())?;
        self.inner.write_all(&cd_size.to_le_bytes())?;
        self.inner.write_all(&cd_offset.to_le_bytes())?;
        self.inner.write_all(&0u16.to_le_bytes())?;
        self.inner.flush()
    }
}

// ---------------------------------------------------------------------------
// OOXML .xlsx Streaming Writer
// ---------------------------------------------------------------------------

const XLSX_CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;

const XLSX_ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

const XLSX_WORKBOOK: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Sheet1" sheetId="1" r:id="rId1"/>
  </sheets>
</workbook>"#;

const XLSX_WORKBOOK_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

const XLSX_STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2">
    <font><sz val="11"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><name val="Calibri"/></font>
  </fonts>
  <fills count="3">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFEAF1F4"/><bgColor indexed="64"/></patternFill></fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border><left/><right/><top/><bottom style="thin"><color rgb="FFCBD5E1"/></bottom><diagonal/></border>
  </borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="2">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1"/>
  </cellXfs>
</styleSheet>"#;

pub struct XlsxWriter {
    zip: ZipWriter<BufWriter<File>>,
    sheet_entry_name: String,
    sheet_entry_offset: u64,
    sheet_crc: Crc32,
    sheet_bytes: u64,
    col_letters: Vec<String>,
    meta: Vec<ColumnMeta>,
    null_literal: bool,
    row_index: usize,
    row_buf: Vec<u8>,
}

impl XlsxWriter {
    pub fn create(
        path: &Path,
        columns: &[String],
        meta: &[ColumnMeta],
        null_literal: bool,
    ) -> Result<Self, String> {
        if columns.len() > 16_384 {
            return Err("Excel (.xlsx) supports at most 16,384 columns.".into());
        }
        let file = File::create(path).map_err(|e| e.to_string())?;
        let mut zip = ZipWriter::new(BufWriter::new(file));
        zip.write_entry("[Content_Types].xml", XLSX_CONTENT_TYPES.as_bytes())
            .map_err(|e| e.to_string())?;
        zip.write_entry("_rels/.rels", XLSX_ROOT_RELS.as_bytes())
            .map_err(|e| e.to_string())?;
        zip.write_entry("xl/workbook.xml", XLSX_WORKBOOK.as_bytes())
            .map_err(|e| e.to_string())?;
        zip.write_entry("xl/_rels/workbook.xml.rels", XLSX_WORKBOOK_RELS.as_bytes())
            .map_err(|e| e.to_string())?;
        zip.write_entry("xl/styles.xml", XLSX_STYLES.as_bytes())
            .map_err(|e| e.to_string())?;

        let (sheet_entry_name, sheet_entry_offset) = zip
            .begin_streaming_entry("xl/worksheets/sheet1.xml")
            .map_err(|e| e.to_string())?;

        let col_letters: Vec<String> = (0..columns.len()).map(col_letters).collect();
        let mut writer = Self {
            zip,
            sheet_entry_name,
            sheet_entry_offset,
            sheet_crc: Crc32::new(),
            sheet_bytes: 0,
            col_letters,
            meta: meta.to_vec(),
            null_literal,
            row_index: 1,
            row_buf: Vec::with_capacity(1024),
        };

        let mut header_xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<sheetViews><sheetView tabSelected="1" workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>
"#,
        );
        if !columns.is_empty() {
            header_xml.push_str("<cols>");
            for (i, col) in columns.iter().enumerate() {
                let width = (col.chars().count() as f32 * 1.45 + 5.0).clamp(12.0, 44.0);
                let idx = i + 1;
                header_xml.push_str(&format!(
                    r#"<col min="{idx}" max="{idx}" width="{width:.1}" customWidth="1"/>"#
                ));
            }
            header_xml.push_str("</cols>\n");
        }
        header_xml.push_str("<sheetData>\n");
        writer.write_sheet_bytes(header_xml.as_bytes())?;

        // Row 1: bold styled column headers.
        writer.row_buf.clear();
        writer.row_buf.extend_from_slice(b"<row r=\"1\">");
        for (i, name) in columns.iter().enumerate() {
            let col = &writer.col_letters[i];
            let _ = write!(
                writer.row_buf,
                "<c r=\"{col}1\" t=\"inlineStr\" s=\"1\"><is><t xml:space=\"preserve\">"
            );
            write_xml_escaped(&mut writer.row_buf, name);
            writer.row_buf.extend_from_slice(b"</t></is></c>");
        }
        writer.row_buf.extend_from_slice(b"</row>\n");
        let buf = std::mem::take(&mut writer.row_buf);
        let res = writer.write_sheet_bytes(&buf);
        writer.row_buf = buf;
        res?;
        Ok(writer)
    }

    fn write_sheet_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.zip.inner.write_all(bytes).map_err(|e| e.to_string())?;
        self.sheet_crc.update(bytes);
        self.sheet_bytes += bytes.len() as u64;
        Ok(())
    }

    pub fn write_row(&mut self, cells: &[Cell]) -> Result<(), String> {
        if self.row_index >= 1_048_576 {
            return Err("Excel (.xlsx) supports at most 1,048,576 rows per sheet.".into());
        }
        self.row_index += 1;
        let row_num = self.row_index;
        self.row_buf.clear();
        let _ = write!(self.row_buf, "<row r=\"{row_num}\">");
        for (i, cell) in cells.iter().enumerate().take(self.col_letters.len()) {
            let col = &self.col_letters[i];
            if matches!(cell, Cell::Null) {
                if self.null_literal {
                    let _ = write!(
                        self.row_buf,
                        "<c r=\"{col}{row_num}\" t=\"inlineStr\"><is><t>NULL</t></is></c>"
                    );
                }
                continue;
            }
            if let Some(num) = excel_number(cell, self.meta.get(i)) {
                let _ = write!(self.row_buf, "<c r=\"{col}{row_num}\"><v>{num}</v></c>");
            } else {
                let _ = write!(
                    self.row_buf,
                    "<c r=\"{col}{row_num}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">"
                );
                let raw_text = cell.text();
                let safe_text: std::borrow::Cow<'_, str> =
                    if raw_text.len() > 32_767 && raw_text.chars().count() > 32_767 {
                        std::borrow::Cow::Owned(raw_text.chars().take(32_767).collect())
                    } else {
                        std::borrow::Cow::Borrowed(raw_text)
                    };
                write_xml_escaped(&mut self.row_buf, &safe_text);
                self.row_buf.extend_from_slice(b"</t></is></c>");
            }
        }
        self.row_buf.extend_from_slice(b"</row>\n");
        let buf = std::mem::take(&mut self.row_buf);
        let res = self.write_sheet_bytes(&buf);
        self.row_buf = buf;
        res
    }

    pub fn finish(mut self) -> Result<(), String> {
        self.write_sheet_bytes(b"</sheetData>\n</worksheet>\n")?;
        let crc = self.sheet_crc.finalize();
        self.zip
            .finish_streaming_entry(
                self.sheet_entry_name,
                self.sheet_entry_offset,
                crc,
                self.sheet_bytes,
            )
            .map_err(|e| e.to_string())?;
        self.zip.finish().map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------------
// Native Excel 97-2003 BIFF8 (.xls) Writer inside OLE2 Compound Document
// ---------------------------------------------------------------------------

const BIFF8_MAX_ROWS: usize = 65_536;
const BIFF8_MAX_COLS: usize = 256;
const BIFF8_MAX_RECORD_DATA: usize = 8_224;

pub struct XlsWriter {
    path: std::path::PathBuf,
    columns: Vec<String>,
    meta: Vec<ColumnMeta>,
    null_literal: bool,
    sst_strings: Vec<String>,
    sst_index: HashMap<String, u32>,
    sst_total_refs: u32,
    sheet_records: Vec<u8>,
    row_count: usize,
}

impl XlsWriter {
    pub fn create(
        path: &Path,
        columns: &[String],
        meta: &[ColumnMeta],
        null_literal: bool,
    ) -> Result<Self, String> {
        if columns.len() > BIFF8_MAX_COLS {
            return Err(
                "Excel 97-2003 (.xls) supports at most 256 columns. Use .xlsx instead.".into(),
            );
        }
        let mut writer = Self {
            path: path.to_path_buf(),
            columns: columns.to_vec(),
            meta: meta.to_vec(),
            null_literal,
            sst_strings: Vec::new(),
            sst_index: HashMap::new(),
            sst_total_refs: 0,
            sheet_records: Vec::with_capacity(4096),
            row_count: 1,
        };
        for (col_idx, name) in columns.iter().enumerate() {
            let sst = writer.intern_string(name);
            write_labelsst(&mut writer.sheet_records, 0, col_idx as u16, 16, sst);
        }
        Ok(writer)
    }

    fn intern_string(&mut self, s: &str) -> u32 {
        self.sst_total_refs = self.sst_total_refs.saturating_add(1);
        let truncated: String = s.chars().take(32_767).collect();
        if let Some(&idx) = self.sst_index.get(&truncated) {
            return idx;
        }
        let idx = self.sst_strings.len() as u32;
        self.sst_strings.push(truncated.clone());
        self.sst_index.insert(truncated, idx);
        idx
    }

    pub fn write_row(&mut self, cells: &[Cell]) -> Result<(), String> {
        if self.row_count >= BIFF8_MAX_ROWS {
            return Err(
                "Excel 97-2003 (.xls) supports at most 65,536 rows. Use .xlsx for larger exports."
                    .into(),
            );
        }
        let row_idx = self.row_count as u16;
        self.row_count += 1;
        for (col_idx, cell) in cells.iter().enumerate().take(self.columns.len()) {
            if matches!(cell, Cell::Null) {
                if self.null_literal {
                    let sst = self.intern_string("NULL");
                    write_labelsst(&mut self.sheet_records, row_idx, col_idx as u16, 15, sst);
                }
                continue;
            }
            if let Some(num) = excel_number(cell, self.meta.get(col_idx)) {
                write_number(&mut self.sheet_records, row_idx, col_idx as u16, 15, num);
            } else {
                let sst = self.intern_string(cell.text());
                write_labelsst(&mut self.sheet_records, row_idx, col_idx as u16, 15, sst);
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<(), String> {
        let mut globals = Vec::with_capacity(2048);
        // BOF: BIFF8 Workbook Globals (0x0005)
        biff_record(
            &mut globals,
            0x0809,
            &[
                0x00, 0x06, 0x05, 0x00, 0xBB, 0x0D, 0xCC, 0x07, 0x00, 0x00, 0x00, 0x00, 0x06, 0x00,
                0x00, 0x00,
            ],
        );
        // CODEPAGE: UTF-16LE (1200)
        biff_record(&mut globals, 0x0042, &1200u16.to_le_bytes());
        // WINDOW1
        biff_record(
            &mut globals,
            0x003D,
            &[
                0xE0, 0x01, 0x69, 0x00, 0xCF, 0x3C, 0xB8, 0x1E, 0x38, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x01, 0x00, 0x58, 0x02,
            ],
        );
        // FONT records: indices 0, 1, 2, 3 (4 skipped by BIFF8 spec), index 5 = bold header
        for _ in 0..4 {
            write_font(&mut globals, 200, false);
        }
        write_font(&mut globals, 200, true);
        // 15 built-in Style XFs (0..14) + default Cell XF (15) + bold header Cell XF (16)
        for _ in 0..15 {
            write_xf(&mut globals, 0, true);
        }
        write_xf(&mut globals, 0, false); // XF 15: normal data
        write_xf(&mut globals, 5, false); // XF 16: bold header
        // Built-in Normal style (STYLE record)
        biff_record(&mut globals, 0x0293, &[0x00, 0x80, 0x00, 0xFF]);

        // BOUNDSHEET placeholder (patch absolute stream offset after SST + EOF)
        let boundsheet_offset_pos = globals.len() + 4;
        let mut bs_data = Vec::new();
        bs_data.extend_from_slice(&0u32.to_le_bytes()); // offset patched below
        bs_data.push(0x00); // visible
        bs_data.push(0x00); // worksheet
        bs_data.push(6); // "Sheet1".len()
        bs_data.push(0x00); // compressed Latin-1
        bs_data.extend_from_slice(b"Sheet1");
        biff_record(&mut globals, 0x0085, &bs_data);

        // Shared String Table (SST + CONTINUE records)
        write_sst(&mut globals, self.sst_total_refs, &self.sst_strings);

        // Workbook Globals EOF
        biff_record(&mut globals, 0x000A, &[]);

        // Patch BOUNDSHEET offset to point right at Worksheet BOF
        let sheet_offset = globals.len() as u32;
        globals[boundsheet_offset_pos..boundsheet_offset_pos + 4]
            .copy_from_slice(&sheet_offset.to_le_bytes());

        // Worksheet Substream
        let mut workbook = globals;
        // BOF: BIFF8 Worksheet (0x0010)
        biff_record(
            &mut workbook,
            0x0809,
            &[
                0x00, 0x06, 0x10, 0x00, 0xBB, 0x0D, 0xCC, 0x07, 0x00, 0x00, 0x00, 0x00, 0x06, 0x00,
                0x00, 0x00,
            ],
        );
        // DIMENSIONS
        let mut dim = Vec::with_capacity(14);
        dim.extend_from_slice(&0u32.to_le_bytes()); // first row
        dim.extend_from_slice(&(self.row_count as u32).to_le_bytes()); // last row + 1
        dim.extend_from_slice(&0u16.to_le_bytes()); // first col
        dim.extend_from_slice(&(self.columns.len() as u16).to_le_bytes()); // last col + 1
        dim.extend_from_slice(&0u16.to_le_bytes()); // reserved
        biff_record(&mut workbook, 0x0200, &dim);

        // COLINFO column widths (1/256th char width units)
        for (idx, col) in self.columns.iter().enumerate() {
            let width_chars = (col.chars().count() as u16).clamp(12, 42) + 4;
            let mut ci = Vec::with_capacity(12);
            ci.extend_from_slice(&(idx as u16).to_le_bytes());
            ci.extend_from_slice(&(idx as u16).to_le_bytes());
            ci.extend_from_slice(&(width_chars * 256).to_le_bytes());
            ci.extend_from_slice(&15u16.to_le_bytes()); // default XF
            ci.extend_from_slice(&0u16.to_le_bytes()); // options
            ci.extend_from_slice(&0u16.to_le_bytes()); // reserved
            biff_record(&mut workbook, 0x007D, &ci);
        }

        workbook.extend_from_slice(&self.sheet_records);

        // WINDOW2 (display gridlines, headers, selected sheet)
        biff_record(
            &mut workbook,
            0x023E,
            &[
                0xB6, 0x06, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00,
            ],
        );
        // Worksheet EOF
        biff_record(&mut workbook, 0x000A, &[]);

        write_ole2_cfb(&self.path, &workbook)
    }
}

fn biff_record(out: &mut Vec<u8>, opcode: u16, data: &[u8]) {
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    out.extend_from_slice(data);
}

fn write_font(out: &mut Vec<u8>, height_twips: u16, bold: bool) {
    let mut data = Vec::new();
    data.extend_from_slice(&height_twips.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes()); // grbit
    data.extend_from_slice(&0x7FFFu16.to_le_bytes()); // auto color
    data.extend_from_slice(&(if bold { 700u16 } else { 400u16 }).to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes()); // sss
    data.push(0); // uls
    data.push(0); // family
    data.push(0); // charset
    data.push(0); // reserved
    let name = b"Arial";
    data.push(name.len() as u8);
    data.push(0); // Latin-1
    data.extend_from_slice(name);
    biff_record(out, 0x0031, &data);
}

fn write_xf(out: &mut Vec<u8>, font_idx: u16, is_style: bool) {
    let mut data = [0u8; 20];
    data[0..2].copy_from_slice(&font_idx.to_le_bytes());
    data[2..4].copy_from_slice(&0u16.to_le_bytes()); // format index 0 (General)
    let flags: u16 = if is_style { 0xFFF5 } else { 0x0001 };
    data[4..6].copy_from_slice(&flags.to_le_bytes());
    data[6] = 0x20; // vertical bottom align
    data[18..20].copy_from_slice(&0x20C0u16.to_le_bytes()); // default pattern colors
    biff_record(out, 0x00E0, &data);
}

fn write_number(out: &mut Vec<u8>, row: u16, col: u16, xf: u16, value: f64) {
    let mut data = [0u8; 14];
    data[0..2].copy_from_slice(&row.to_le_bytes());
    data[2..4].copy_from_slice(&col.to_le_bytes());
    data[4..6].copy_from_slice(&xf.to_le_bytes());
    data[6..14].copy_from_slice(&value.to_le_bytes());
    biff_record(out, 0x0203, &data);
}

fn write_labelsst(out: &mut Vec<u8>, row: u16, col: u16, xf: u16, sst_idx: u32) {
    let mut data = [0u8; 10];
    data[0..2].copy_from_slice(&row.to_le_bytes());
    data[2..4].copy_from_slice(&col.to_le_bytes());
    data[4..6].copy_from_slice(&xf.to_le_bytes());
    data[6..10].copy_from_slice(&sst_idx.to_le_bytes());
    biff_record(out, 0x00FD, &data);
}

fn write_sst(out: &mut Vec<u8>, total_refs: u32, strings: &[String]) {
    let mut opcode = 0x00FCu16; // SST
    let mut chunk = Vec::with_capacity(BIFF8_MAX_RECORD_DATA);
    chunk.extend_from_slice(&total_refs.to_le_bytes());
    chunk.extend_from_slice(&(strings.len() as u32).to_le_bytes());

    for s in strings {
        let utf16: Vec<u16> = s.encode_utf16().collect();
        let cch = utf16.len().min(32_767);
        // Header (cch u16 + grbit u8 = 3 bytes) + at least 1 code unit if non-empty must fit.
        let min_needed = 3 + if cch > 0 { 2 } else { 0 };
        if chunk.len() + min_needed > BIFF8_MAX_RECORD_DATA {
            biff_record(out, opcode, &chunk);
            opcode = 0x003C; // CONTINUE
            chunk.clear();
        }
        chunk.extend_from_slice(&(cch as u16).to_le_bytes());
        chunk.push(0x01); // uncompressed UTF-16LE
        let mut written = 0usize;
        while written < cch {
            let avail_bytes = BIFF8_MAX_RECORD_DATA - chunk.len();
            let avail_units = avail_bytes / 2;
            if avail_units == 0 {
                biff_record(out, opcode, &chunk);
                opcode = 0x003C;
                chunk.clear();
                chunk.push(0x01); // CONTINUE string continuation flag: UTF-16LE
                continue;
            }
            let take = (cch - written).min(avail_units);
            for &unit in &utf16[written..written + take] {
                chunk.extend_from_slice(&unit.to_le_bytes());
            }
            written += take;
            if written < cch {
                biff_record(out, opcode, &chunk);
                opcode = 0x003C;
                chunk.clear();
                chunk.push(0x01); // CONTINUE UTF-16LE flag
            }
        }
    }
    biff_record(out, opcode, &chunk);
}

fn write_ole2_cfb(path: &Path, workbook_stream: &[u8]) -> Result<(), String> {
    const SECTOR_SIZE: usize = 512;
    const ENTRIES_PER_FAT: usize = 128;
    const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
    const FREESECT: u32 = 0xFFFF_FFFF;
    const FATSECT: u32 = 0xFFFF_FFFD;

    // Pad stream to at least 4096 bytes so it always resides in regular FAT sectors (no MiniFAT).
    let stream_len = workbook_stream.len().max(4096);
    let stream_sectors = stream_len.div_ceil(SECTOR_SIZE);
    let dir_sector = stream_sectors as u32;

    // Compute number of FAT sectors needed to map [stream_sectors + 1 dir sector + fat_sectors].
    let mut fat_sectors = 1usize;
    loop {
        let total = stream_sectors + 1 + fat_sectors;
        let needed = total.div_ceil(ENTRIES_PER_FAT);
        if needed == fat_sectors {
            break;
        }
        fat_sectors = needed;
    }
    if fat_sectors > 109 {
        return Err(
            "Dataset is too large for .xls (OLE2 DIFAT limit). Please export as .xlsx instead."
                .into(),
        );
    }

    let first_fat_sector = dir_sector + 1;

    // 1. OLE2 Header Sector (512 bytes)
    let mut header = [0u8; SECTOR_SIZE];
    header[0..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    header[24..26].copy_from_slice(&0x003Eu16.to_le_bytes()); // minor version
    header[26..28].copy_from_slice(&0x0003u16.to_le_bytes()); // major version (v3)
    header[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes()); // little-endian BOM
    header[30..32].copy_from_slice(&9u16.to_le_bytes()); // sector shift (512B)
    header[32..34].copy_from_slice(&6u16.to_le_bytes()); // mini sector shift (64B)
    header[44..48].copy_from_slice(&(fat_sectors as u32).to_le_bytes()); // # FAT sectors
    header[48..52].copy_from_slice(&dir_sector.to_le_bytes()); // first directory sector
    header[56..60].copy_from_slice(&4096u32.to_le_bytes()); // mini stream cutoff
    header[60..64].copy_from_slice(&ENDOFCHAIN.to_le_bytes()); // first mini FAT sector
    header[64..68].copy_from_slice(&0u32.to_le_bytes()); // # mini FAT sectors
    header[68..72].copy_from_slice(&ENDOFCHAIN.to_le_bytes()); // first DIFAT sector
    header[72..76].copy_from_slice(&0u32.to_le_bytes()); // # DIFAT sectors
    for i in 0..109 {
        let val = if i < fat_sectors {
            first_fat_sector + i as u32
        } else {
            FREESECT
        };
        let off = 76 + i * 4;
        header[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    // 2. Directory Sector (512 bytes = 4 entries of 128 bytes)
    let mut dir = [0u8; SECTOR_SIZE];
    write_dir_entry(&mut dir[0..128], "Root Entry", 5, 1, ENDOFCHAIN, 0);
    write_dir_entry(
        &mut dir[128..256],
        "Workbook",
        2,
        0xFFFF_FFFF,
        0,
        stream_len as u32,
    );

    // 3. FAT Sectors
    let mut fat = vec![FREESECT; fat_sectors * ENTRIES_PER_FAT];
    for (s, entry) in fat.iter_mut().enumerate().take(stream_sectors) {
        *entry = if s + 1 < stream_sectors {
            (s + 1) as u32
        } else {
            ENDOFCHAIN
        };
    }
    fat[dir_sector as usize] = ENDOFCHAIN;
    for i in 0..fat_sectors {
        fat[first_fat_sector as usize + i] = FATSECT;
    }

    let mut out = BufWriter::new(File::create(path).map_err(|e| e.to_string())?);
    out.write_all(&header).map_err(|e| e.to_string())?;
    out.write_all(workbook_stream).map_err(|e| e.to_string())?;
    let pad_bytes = stream_sectors * SECTOR_SIZE - workbook_stream.len();
    if pad_bytes > 0 {
        out.write_all(&vec![0u8; pad_bytes])
            .map_err(|e| e.to_string())?;
    }
    out.write_all(&dir).map_err(|e| e.to_string())?;
    for entry in fat {
        out.write_all(&entry.to_le_bytes())
            .map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())
}

fn write_dir_entry(
    slot: &mut [u8],
    name: &str,
    obj_type: u8,
    child_id: u32,
    start_sector: u32,
    stream_size: u32,
) {
    let mut utf16: Vec<u16> = name.encode_utf16().collect();
    utf16.push(0);
    for (i, unit) in utf16.iter().enumerate() {
        let off = i * 2;
        if off + 2 <= 64 {
            slot[off..off + 2].copy_from_slice(&unit.to_le_bytes());
        }
    }
    let name_bytes = (utf16.len() * 2) as u16;
    slot[64..66].copy_from_slice(&name_bytes.to_le_bytes());
    slot[66] = obj_type; // 5 = Root Storage, 2 = Stream
    slot[67] = 1; // black node in red-black tree
    slot[68..72].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // left sibling
    slot[72..76].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // right sibling
    slot[76..80].copy_from_slice(&child_id.to_le_bytes());
    slot[116..120].copy_from_slice(&start_sector.to_le_bytes());
    slot[120..124].copy_from_slice(&stream_size.to_le_bytes());
}

// ---------------------------------------------------------------------------
// Native Excel Readers (.xlsx OOXML & .xls OLE2/BIFF8)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<String>>,
}

pub fn read_workbook(path: &Path) -> Result<Vec<SheetData>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read file: {e}"))?;
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        read_xlsx_bytes(&bytes)
    } else if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        read_xls_bytes(&bytes)
    } else {
        Err("Unsupported Excel file format. Expected a valid .xlsx or .xls workbook.".into())
    }
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_f64_le(bytes: &[u8], off: usize) -> Option<f64> {
    let slice = bytes.get(off..off + 8)?;
    Some(f64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn format_excel_float(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v.fract() == 0.0 && v.abs() < 9_007_199_254_740_992.0 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v}");
        s
    }
}

// --- OOXML .xlsx Reader ---

fn read_zip_entries(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    // Locate End of Central Directory (0x06054b50) scanning backward from end.
    let min_eocd = 22usize;
    if bytes.len() < min_eocd {
        return Err("Invalid .xlsx archive (file too small).".into());
    }
    let search_start = bytes.len().saturating_sub(65_557);
    let eocd_pos = (search_start..=bytes.len() - min_eocd)
        .rev()
        .find(|&p| bytes.get(p..p + 4) == Some(b"PK\x05\x06"))
        .ok_or_else(|| "Invalid .xlsx archive (missing ZIP central directory).".to_owned())?;

    let entry_count = read_u16_le(bytes, eocd_pos + 10).unwrap_or(0) as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16).unwrap_or(0) as usize;

    let mut entries = HashMap::new();
    let mut pos = cd_offset;
    for _ in 0..entry_count {
        if bytes.get(pos..pos + 4) != Some(b"PK\x01\x02") {
            break;
        }
        let method = read_u16_le(bytes, pos + 10).unwrap_or(0);
        let comp_size = read_u32_le(bytes, pos + 20).unwrap_or(0) as usize;
        let name_len = read_u16_le(bytes, pos + 28).unwrap_or(0) as usize;
        let extra_len = read_u16_le(bytes, pos + 30).unwrap_or(0) as usize;
        let comment_len = read_u16_le(bytes, pos + 32).unwrap_or(0) as usize;
        let local_offset = read_u32_le(bytes, pos + 42).unwrap_or(0) as usize;
        let name_bytes = bytes
            .get(pos + 46..pos + 46 + name_len)
            .ok_or_else(|| "Truncated ZIP entry name.".to_owned())?;
        let name = String::from_utf8_lossy(name_bytes)
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();
        pos = pos + 46 + name_len + extra_len + comment_len;

        if bytes.get(local_offset..local_offset + 4) != Some(b"PK\x03\x04") {
            continue;
        }
        let l_name_len = read_u16_le(bytes, local_offset + 26).unwrap_or(0) as usize;
        let l_extra_len = read_u16_le(bytes, local_offset + 28).unwrap_or(0) as usize;
        let data_start = local_offset + 30 + l_name_len + l_extra_len;
        let Some(raw) = bytes.get(data_start..data_start.saturating_add(comp_size)) else {
            continue;
        };
        const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
        const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
        let content = match method {
            0 => {
                if raw.len() as u64 > MAX_ENTRY_BYTES {
                    return Err(format!(
                        "Entry {name} exceeds the 128 MiB uncompressed size limit."
                    ));
                }
                raw.to_vec()
            }
            8 => {
                let mut dec = DeflateDecoder::new(raw).take(MAX_ENTRY_BYTES + 1);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)
                    .map_err(|e| format!("Failed to decompress .xlsx entry {name}: {e}"))?;
                if out.len() as u64 > MAX_ENTRY_BYTES {
                    return Err(format!(
                        "Entry {name} exceeds the 128 MiB decompressed size limit."
                    ));
                }
                out
            }
            other => {
                return Err(format!(
                    "Unsupported ZIP compression method {other} in .xlsx entry {name}."
                ));
            }
        };
        let total_so_far: usize = entries.values().map(Vec::len).sum();
        if total_so_far.saturating_add(content.len()) > MAX_TOTAL_BYTES {
            return Err("Workbook exceeds the 256 MiB total decompressed size limit.".into());
        }
        entries.insert(name, content);
    }
    Ok(entries)
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(semi) = s[i + 1..].find(';')
            && semi <= 12
        {
            let entity = &s[i + 1..i + 1 + semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i += semi + 2;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn xml_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let mut search = tag;
    while let Some(pos) = search.find(attr) {
        let before_ok = pos == 0
            || search.as_bytes()[pos - 1].is_ascii_whitespace()
            || search.as_bytes()[pos - 1] == b':';
        let after = &search[pos + attr.len()..];
        let trimmed = after.trim_start();
        if before_ok && let Some(rest) = trimmed.strip_prefix('=') {
            let rest = rest.trim_start();
            if let Some(quote) = rest
                .as_bytes()
                .first()
                .filter(|&&b| b == b'"' || b == b'\'')
            {
                let inner = &rest[1..];
                if let Some(end) = inner.find(*quote as char) {
                    return Some(&inner[..end]);
                }
            }
        }
        search = &search[pos + attr.len()..];
    }
    None
}

const XLSX_MAX_COLS: usize = 16_384;

fn parse_col_ref(cell_ref: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut seen = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            seen = true;
            col = col
                .checked_mul(26)?
                .checked_add(usize::from(b.to_ascii_uppercase() - b'A') + 1)?;
            if col > XLSX_MAX_COLS {
                return None;
            }
        } else {
            break;
        }
    }
    seen.then(|| col - 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExcelDateKind {
    Date,
    Time,
    DateTime,
}

fn classify_date_numfmt(num_fmt_id: u32, custom_fmt: Option<&str>) -> Option<ExcelDateKind> {
    match num_fmt_id {
        14..=17 | 27..=31 | 36 | 50..=58 => return Some(ExcelDateKind::Date),
        18..=21 | 32..=35 | 45..=47 => return Some(ExcelDateKind::Time),
        22 => return Some(ExcelDateKind::DateTime),
        _ => {}
    }
    let fmt = custom_fmt?;
    // Inspect first section (before ';'), skipping quoted literals, escaped chars, and [locale/color] tags.
    let section = fmt.split(';').next().unwrap_or(fmt);
    let mut in_quotes = false;
    let mut in_brackets = false;
    let mut escaped = false;
    let mut has_date = false;
    let mut has_time = false;
    let mut has_m = false;
    let mut has_digit_placeholder = false;
    for ch in section.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if in_quotes {
            continue;
        }
        if ch == '[' {
            in_brackets = true;
            continue;
        }
        if ch == ']' {
            in_brackets = false;
            continue;
        }
        if in_brackets {
            continue;
        }
        match ch.to_ascii_lowercase() {
            'y' | 'd' => has_date = true,
            'h' | 's' => has_time = true,
            'm' => has_m = true,
            '0' | '#' | '?' => has_digit_placeholder = true,
            _ => {}
        }
    }
    if has_digit_placeholder && !has_date && !has_time {
        return None;
    }
    match (has_date || (has_m && !has_time), has_time) {
        (true, true) => Some(ExcelDateKind::DateTime),
        (true, false) => Some(ExcelDateKind::Date),
        (false, true) => Some(ExcelDateKind::Time),
        (false, false) => None,
    }
}

fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    // Howard Hinnant's civil-from-days algorithm (proleptic Gregorian calendar).
    let z = days_since_unix_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

fn format_excel_serial_date(serial: f64, is_1904: bool, kind: ExcelDateKind) -> Option<String> {
    if !serial.is_finite() || serial < 0.0 || serial > 2_958_466.0 {
        return None;
    }
    let mut whole_days = serial.floor() as i64;
    let mut secs = ((serial - whole_days as f64) * 86_400.0).round() as i64;
    if secs >= 86_400 {
        secs -= 86_400;
        whole_days += 1;
    } else if secs < 0 {
        secs = 0;
    }
    let hour = (secs / 3600) as u32;
    let minute = ((secs % 3600) / 60) as u32;
    let second = (secs % 60) as u32;

    if kind == ExcelDateKind::Time && whole_days == 0 {
        return Some(format!("{hour:02}:{minute:02}:{second:02}"));
    }

    // Days from 1970-01-01 to Excel epoch:
    // 1900 system: 1899-12-30 = -25569 (accounts for Excel's fictional 1900-02-29; serial < 60 needs +1).
    // 1904 system: 1904-01-01 = -24107.
    let epoch_offset = if is_1904 {
        -24_107i64
    } else if whole_days > 0 && whole_days < 60 {
        -25_568i64
    } else {
        -25_569i64
    };
    let (year, month, day) = civil_from_days(epoch_offset + whole_days);
    if !(1900..=9999).contains(&year) {
        return None;
    }
    match kind {
        ExcelDateKind::Date if secs == 0 => Some(format!("{year:04}-{month:02}-{day:02}")),
        ExcelDateKind::Date | ExcelDateKind::DateTime => Some(format!(
            "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
        )),
        ExcelDateKind::Time => Some(format!("{hour:02}:{minute:02}:{second:02}")),
    }
}

fn parse_xlsx_styles(xml: &str) -> Vec<Option<ExcelDateKind>> {
    let mut custom_fmts: HashMap<u32, String> = HashMap::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<numFmt") {
        let after = &rest[pos + 7..];
        if !after
            .as_bytes()
            .first()
            .is_some_and(|&b| b.is_ascii_whitespace())
        {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else {
            break;
        };
        let tag = &after[..gt];
        if let (Some(id_s), Some(code)) = (xml_attr(tag, "numFmtId"), xml_attr(tag, "formatCode"))
            && let Ok(id) = id_s.parse::<u32>()
        {
            custom_fmts.insert(id, unescape_xml(code));
        }
        rest = &after[gt + 1..];
    }

    let mut xf_dates = Vec::new();
    let Some(xfs_start) = xml.find("<cellXfs") else {
        return xf_dates;
    };
    let xfs_rest = &xml[xfs_start..];
    let xfs_body = xfs_rest
        .find("</cellXfs>")
        .map_or(xfs_rest, |end| &xfs_rest[..end]);
    let mut cur = xfs_body;
    while let Some(pos) = cur.find("<xf") {
        let after = &cur[pos + 3..];
        if !after
            .as_bytes()
            .first()
            .is_some_and(|&b| b == b'>' || b == b'/' || b.is_ascii_whitespace())
        {
            cur = after;
            continue;
        }
        let Some(gt) = after.find('>') else {
            break;
        };
        let tag = &after[..gt];
        let kind = xml_attr(tag, "numFmtId")
            .and_then(|s| s.parse::<u32>().ok())
            .and_then(|id| classify_date_numfmt(id, custom_fmts.get(&id).map(String::as_str)));
        xf_dates.push(kind);
        cur = &after[gt + 1..];
    }
    xf_dates
}

fn workbook_uses_1904_dates(entries: &HashMap<String, Vec<u8>>) -> bool {
    let Some(wb) = entries.get("xl/workbook.xml") else {
        return false;
    };
    let xml = String::from_utf8_lossy(wb);
    let Some(pos) = xml.find("<workbookPr") else {
        return false;
    };
    let after = &xml[pos..];
    let Some(gt) = after.find('>') else {
        return false;
    };
    xml_attr(&after[..gt], "date1904").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn extract_tag_texts(fragment: &str, tag_name: &str) -> String {
    let mut out = String::new();
    let mut rest = fragment;
    let open_prefix = format!("<{tag_name}");
    let close_tag = format!("</{tag_name}>");
    while let Some(start) = rest.find(&open_prefix) {
        let after_name = &rest[start + open_prefix.len()..];
        let valid_boundary = after_name
            .as_bytes()
            .first()
            .is_some_and(|&b| b == b'>' || b == b'/' || b.is_ascii_whitespace());
        if !valid_boundary {
            rest = after_name;
            continue;
        }
        let Some(gt) = after_name.find('>') else {
            break;
        };
        if after_name[..gt].ends_with('/') {
            rest = &after_name[gt + 1..];
            continue;
        }
        let body = &after_name[gt + 1..];
        let Some(end) = body.find(&close_tag) else {
            break;
        };
        out.push_str(&unescape_xml(&body[..end]));
        rest = &body[end + close_tag.len()..];
    }
    out
}

fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<si") {
        let after = &rest[start + 3..];
        if !after
            .as_bytes()
            .first()
            .is_some_and(|&b| b == b'>' || b.is_ascii_whitespace())
        {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else {
            break;
        };
        let body = &after[gt + 1..];
        let Some(end) = body.find("</si>") else {
            break;
        };
        strings.push(extract_tag_texts(&body[..end], "t"));
        rest = &body[end + 5..];
    }
    strings
}

fn parse_workbook_sheets(entries: &HashMap<String, Vec<u8>>) -> Vec<(String, String)> {
    let mut rels = HashMap::<String, String>::new();
    if let Some(rel_bytes) = entries.get("xl/_rels/workbook.xml.rels") {
        let xml = String::from_utf8_lossy(rel_bytes);
        let mut rest = xml.as_ref();
        while let Some(pos) = rest.find("<Relationship") {
            let after = &rest[pos..];
            let Some(end) = after.find('>') else {
                break;
            };
            let tag = &after[..=end];
            if let (Some(id), Some(target)) = (xml_attr(tag, "Id"), xml_attr(tag, "Target")) {
                let normalized = target.trim_start_matches('/');
                let full = if normalized.starts_with("xl/") {
                    normalized.to_owned()
                } else {
                    format!("xl/{normalized}")
                };
                rels.insert(id.to_owned(), full);
            }
            rest = &after[end + 1..];
        }
    }

    let mut sheets = Vec::new();
    if let Some(wb_bytes) = entries.get("xl/workbook.xml") {
        let xml = String::from_utf8_lossy(wb_bytes);
        let mut rest = xml.as_ref();
        while let Some(pos) = rest.find("<sheet") {
            let after = &rest[pos + 6..];
            if !after
                .as_bytes()
                .first()
                .is_some_and(|&b| b.is_ascii_whitespace())
            {
                rest = after;
                continue;
            }
            let Some(end) = after.find('>') else {
                break;
            };
            let tag = &after[..=end];
            if let (Some(name), Some(rid)) = (
                xml_attr(tag, "name"),
                xml_attr(tag, "r:id").or_else(|| xml_attr(tag, "id")),
            ) && let Some(target) = rels.get(rid)
            {
                sheets.push((unescape_xml(name), target.clone()));
            }
            rest = &after[end + 1..];
        }
    }

    if sheets.is_empty() {
        let mut paths: Vec<String> = entries
            .keys()
            .filter(|k| k.starts_with("xl/worksheets/sheet") && k.ends_with(".xml"))
            .cloned()
            .collect();
        paths.sort();
        for (idx, path) in paths.into_iter().enumerate() {
            sheets.push((format!("Sheet{}", idx + 1), path));
        }
    }
    sheets
}

fn parse_xlsx_sheet(
    xml: &str,
    shared_strings: &[String],
    xf_dates: &[Option<ExcelDateKind>],
    is_1904: bool,
) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut max_cols = 0usize;
    let body = xml.find("<sheetData").map_or(xml, |idx| &xml[idx..]);
    let mut rest = body;

    while let Some(r_start) = rest.find("<row") {
        let after = &rest[r_start + 4..];
        if !after
            .as_bytes()
            .first()
            .is_some_and(|&b| b == b'>' || b == b'/' || b.is_ascii_whitespace())
        {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else {
            break;
        };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let row_body = &after[gt + 1..];
        let Some(r_end) = row_body.find("</row>") else {
            break;
        };
        let row_frag = &row_body[..r_end];
        rest = &row_body[r_end + 6..];

        let mut row_cells: Vec<String> = Vec::new();
        let mut c_rest = row_frag;
        let mut fallback_col = 0usize;
        while let Some(c_start) = c_rest.find("<c") {
            let c_after = &c_rest[c_start + 2..];
            if !c_after
                .as_bytes()
                .first()
                .is_some_and(|&b| b == b'>' || b == b'/' || b.is_ascii_whitespace())
            {
                c_rest = c_after;
                continue;
            }
            let Some(c_gt) = c_after.find('>') else {
                break;
            };
            let tag = &c_after[..c_gt];
            let col_idx = xml_attr(tag, "r")
                .and_then(parse_col_ref)
                .unwrap_or(fallback_col);
            fallback_col = col_idx + 1;

            if tag.ends_with('/') {
                c_rest = &c_after[c_gt + 1..];
                continue;
            }
            let c_body = &c_after[c_gt + 1..];
            let Some(c_end) = c_body.find("</c>") else {
                break;
            };
            let cell_inner = &c_body[..c_end];
            c_rest = &c_body[c_end + 4..];

            let cell_type = xml_attr(tag, "t").unwrap_or("");
            let style_idx = xml_attr(tag, "s").and_then(|s| s.parse::<usize>().ok());
            let value = match cell_type {
                "s" => {
                    let idx_str = extract_tag_texts(cell_inner, "v");
                    idx_str
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared_strings.get(idx))
                        .cloned()
                        .unwrap_or_default()
                }
                "inlineStr" => extract_tag_texts(cell_inner, "t"),
                "b" => {
                    let v = extract_tag_texts(cell_inner, "v");
                    if v.trim() == "1" {
                        "1".into()
                    } else {
                        "0".into()
                    }
                }
                "" | "n" => {
                    let raw = extract_tag_texts(cell_inner, "v");
                    if let Some(date_kind) =
                        style_idx.and_then(|idx| xf_dates.get(idx).copied().flatten())
                        && let Ok(serial) = raw.trim().parse::<f64>()
                        && let Some(formatted) =
                            format_excel_serial_date(serial, is_1904, date_kind)
                    {
                        formatted
                    } else {
                        raw
                    }
                }
                _ => extract_tag_texts(cell_inner, "v"),
            };

            if col_idx >= XLSX_MAX_COLS {
                continue;
            }
            if col_idx >= row_cells.len() {
                row_cells.resize(col_idx + 1, String::new());
            }
            row_cells[col_idx] = value;
        }
        max_cols = max_cols.max(row_cells.len());
        if row_cells.iter().any(|v| !v.is_empty()) {
            rows.push(row_cells);
        }
    }
    for row in &mut rows {
        if row.len() < max_cols {
            row.resize(max_cols, String::new());
        }
    }
    rows
}

fn read_xlsx_bytes(bytes: &[u8]) -> Result<Vec<SheetData>, String> {
    let entries = read_zip_entries(bytes)?;
    let shared_strings = entries
        .get("xl/sharedStrings.xml")
        .map(|b| parse_shared_strings(&String::from_utf8_lossy(b)))
        .unwrap_or_default();
    let xf_dates = entries
        .get("xl/styles.xml")
        .map(|b| parse_xlsx_styles(&String::from_utf8_lossy(b)))
        .unwrap_or_default();
    let is_1904 = workbook_uses_1904_dates(&entries);
    let sheet_list = parse_workbook_sheets(&entries);
    if sheet_list.is_empty() {
        return Err("The .xlsx workbook contains no worksheets.".into());
    }
    let mut out = Vec::new();
    for (name, path) in sheet_list {
        if let Some(sheet_bytes) = entries.get(&path) {
            let xml = String::from_utf8_lossy(sheet_bytes);
            let rows = parse_xlsx_sheet(&xml, &shared_strings, &xf_dates, is_1904);
            out.push(SheetData { name, rows });
        }
    }
    if out.is_empty() {
        return Err("Could not locate worksheet XML inside .xlsx workbook.".into());
    }
    Ok(out)
}

// --- OLE2 Compound Document + BIFF8 .xls Reader ---

fn extract_ole2_workbook_stream(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() < 512 {
        return Err("Invalid .xls file (header truncated).".into());
    }
    let sector_shift = read_u16_le(bytes, 30).unwrap_or(9);
    let sector_size = 1usize.checked_shl(u32::from(sector_shift)).unwrap_or(512);
    if !matches!(sector_size, 512 | 4096) {
        return Err("Unsupported OLE2 sector size in .xls file.".into());
    }
    let mini_sector_shift = read_u16_le(bytes, 32).unwrap_or(6);
    let mini_sector_size = 1usize
        .checked_shl(u32::from(mini_sector_shift))
        .unwrap_or(64)
        .max(16);
    let first_dir_sector = read_u32_le(bytes, 48).unwrap_or(0xFFFF_FFFE);
    let mini_cutoff = read_u32_le(bytes, 56).unwrap_or(4096) as usize;
    let first_minifat_sector = read_u32_le(bytes, 60).unwrap_or(0xFFFF_FFFE);
    let first_difat_sector = read_u32_le(bytes, 68).unwrap_or(0xFFFF_FFFE);
    let difat_count = read_u32_le(bytes, 72).unwrap_or(0) as usize;

    let sector_slice = |sec: u32| -> Option<&[u8]> {
        let off = (sec as usize).checked_add(1)?.checked_mul(sector_size)?;
        bytes.get(off..off + sector_size)
    };

    // 1. Collect FAT sector indices from header DIFAT + chained DIFAT sectors.
    let mut fat_sectors: Vec<u32> = Vec::new();
    for i in 0..109 {
        let sec = read_u32_le(bytes, 76 + i * 4).unwrap_or(0xFFFF_FFFF);
        if sec < 0xFFFF_FFFA {
            fat_sectors.push(sec);
        }
    }
    let mut difat_sec = first_difat_sector;
    for _ in 0..difat_count.min(4096) {
        if difat_sec >= 0xFFFF_FFFA {
            break;
        }
        let Some(slice) = sector_slice(difat_sec) else {
            break;
        };
        let entries_in_sec = sector_size / 4 - 1;
        for i in 0..entries_in_sec {
            let sec = read_u32_le(slice, i * 4).unwrap_or(0xFFFF_FFFF);
            if sec < 0xFFFF_FFFA {
                fat_sectors.push(sec);
            }
        }
        difat_sec = read_u32_le(slice, entries_in_sec * 4).unwrap_or(0xFFFF_FFFE);
    }

    // 2. Build full FAT table.
    let mut fat: Vec<u32> = Vec::with_capacity(fat_sectors.len() * (sector_size / 4));
    for sec in fat_sectors {
        if let Some(slice) = sector_slice(sec) {
            for &chunk in slice.as_chunks::<4>().0 {
                fat.push(u32::from_le_bytes(chunk));
            }
        }
    }

    let read_chain = |start: u32, max_len: Option<usize>| -> Vec<u8> {
        let mut out = Vec::new();
        let mut cur = start;
        let mut steps = 0usize;
        let limit = fat.len().max(1);
        while (cur as usize) < fat.len() && steps <= limit {
            let Some(slice) = sector_slice(cur) else {
                break;
            };
            out.extend_from_slice(slice);
            if let Some(cap) = max_len
                && out.len() >= cap
            {
                out.truncate(cap);
                break;
            }
            let next = fat[cur as usize];
            if next >= 0xFFFF_FFFA {
                break;
            }
            cur = next;
            steps += 1;
        }
        out
    };

    // 3. Parse directory entries to find Root Entry (mini-stream) and Workbook/Book stream.
    let dir_bytes = read_chain(first_dir_sector, None);
    let mut root_start = 0xFFFF_FFFEu32;
    let mut root_size = 0usize;
    let mut wb_entry: Option<(u32, usize)> = None;

    for slot in dir_bytes.as_chunks::<128>().0 {
        let name_len = read_u16_le(slot, 64).unwrap_or(0) as usize;
        let obj_type = slot[66];
        if obj_type == 0 || !(2..=64).contains(&name_len) {
            continue;
        }
        let units: Vec<u16> = slot[..name_len - 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let name = String::from_utf16_lossy(&units);
        let start = read_u32_le(slot, 116).unwrap_or(0xFFFF_FFFE);
        let size = read_u32_le(slot, 120).unwrap_or(0) as usize;
        if obj_type == 5 {
            root_start = start;
            root_size = size;
        } else if obj_type == 2
            && (name.eq_ignore_ascii_case("Workbook") || name.eq_ignore_ascii_case("Book"))
        {
            wb_entry = Some((start, size));
        }
    }

    let Some((wb_start, wb_size)) = wb_entry else {
        return Err("No Workbook stream found inside .xls file.".into());
    };

    if wb_size < mini_cutoff && first_minifat_sector < 0xFFFF_FFFA && root_start < 0xFFFF_FFFA {
        let minifat_raw = read_chain(first_minifat_sector, None);
        let minifat: Vec<u32> = minifat_raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| u32::from_le_bytes(c))
            .collect();
        let ministream = read_chain(root_start, Some(root_size));
        let mut out = Vec::with_capacity(wb_size);
        let mut cur = wb_start;
        let mut steps = 0usize;
        while (cur as usize) < minifat.len() && steps <= minifat.len() && out.len() < wb_size {
            let off = (cur as usize) * mini_sector_size;
            let Some(slice) = ministream.get(off..off + mini_sector_size) else {
                break;
            };
            out.extend_from_slice(slice);
            let next = minifat[cur as usize];
            if next >= 0xFFFF_FFFA {
                break;
            }
            cur = next;
            steps += 1;
        }
        out.truncate(wb_size);
        Ok(out)
    } else {
        Ok(read_chain(wb_start, Some(wb_size)))
    }
}

fn decode_rk(rk: u32) -> f64 {
    let mut val = if (rk & 0x02) != 0 {
        f64::from((rk as i32) >> 2)
    } else {
        let bits = u64::from(rk & 0xFFFF_FFFC) << 32;
        f64::from_bits(bits)
    };
    if (rk & 0x01) != 0 {
        val /= 100.0;
    }
    val
}

fn read_biff8_short_string(data: &[u8], off: usize) -> Option<String> {
    let cch = *data.get(off)? as usize;
    let flags = *data.get(off + 1)?;
    let high_byte = (flags & 0x01) != 0;
    let start = off + 2;
    if high_byte {
        let raw = data.get(start..start + cch * 2)?;
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        Some(String::from_utf16_lossy(&units))
    } else {
        let raw = data.get(start..start + cch)?;
        Some(raw.iter().map(|&b| b as char).collect())
    }
}

fn read_biff8_u16_string(data: &[u8], off: usize) -> Option<String> {
    let cch = read_u16_le(data, off)? as usize;
    let flags = *data.get(off + 2)?;
    let high_byte = (flags & 0x01) != 0;
    let mut pos = off + 3;
    if (flags & 0x08) != 0 {
        pos += 2; // cRun
    }
    if (flags & 0x04) != 0 {
        pos += 4; // cbExtRst
    }
    if high_byte {
        let raw = data.get(pos..pos + cch * 2)?;
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        Some(String::from_utf16_lossy(&units))
    } else {
        let raw = data.get(pos..pos + cch)?;
        Some(raw.iter().map(|&b| b as char).collect())
    }
}

struct SstReader<'a> {
    chunks: Vec<&'a [u8]>,
    chunk_idx: usize,
    offset: usize,
}

impl<'a> SstReader<'a> {
    fn read_byte(&mut self) -> Option<u8> {
        while self.chunk_idx < self.chunks.len() {
            let chunk = self.chunks[self.chunk_idx];
            if self.offset < chunk.len() {
                let b = chunk[self.offset];
                self.offset += 1;
                return Some(b);
            }
            self.chunk_idx += 1;
            self.offset = 0;
        }
        None
    }

    fn read_u16(&mut self) -> Option<u16> {
        let lo = self.read_byte()?;
        let hi = self.read_byte()?;
        Some(u16::from_le_bytes([lo, hi]))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let b0 = self.read_byte()?;
        let b1 = self.read_byte()?;
        let b2 = self.read_byte()?;
        let b3 = self.read_byte()?;
        Some(u32::from_le_bytes([b0, b1, b2, b3]))
    }

    fn skip(&mut self, mut n: usize) {
        while n > 0 && self.chunk_idx < self.chunks.len() {
            let rem = self.chunks[self.chunk_idx].len() - self.offset;
            if rem >= n {
                self.offset += n;
                return;
            }
            n -= rem;
            self.chunk_idx += 1;
            self.offset = 0;
        }
    }

    fn read_string(&mut self) -> Option<String> {
        let cch = self.read_u16()? as usize;
        let flags = self.read_byte()?;
        let mut high_byte = (flags & 0x01) != 0;
        let rt_runs = if (flags & 0x08) != 0 {
            self.read_u16()? as usize
        } else {
            0
        };
        let ext_bytes = if (flags & 0x04) != 0 {
            self.read_u32()? as usize
        } else {
            0
        };

        let mut units: Vec<u16> = Vec::with_capacity(cch);
        let mut remaining = cch;
        while remaining > 0 {
            if self.chunk_idx >= self.chunks.len() {
                break;
            }
            let chunk = self.chunks[self.chunk_idx];
            if self.offset >= chunk.len() {
                self.chunk_idx += 1;
                self.offset = 0;
                if self.chunk_idx >= self.chunks.len() {
                    break;
                }
                // BIFF8 CONTINUE record inside a split string starts with a 1-byte grbit flag.
                let cont_flag = self.read_byte()?;
                high_byte = (cont_flag & 0x01) != 0;
                continue;
            }
            let avail_bytes = chunk.len() - self.offset;
            let char_size = if high_byte { 2 } else { 1 };
            let can_take = (avail_bytes / char_size).min(remaining);
            if can_take == 0 {
                self.chunk_idx += 1;
                self.offset = 0;
                continue;
            }
            if high_byte {
                for _ in 0..can_take {
                    let lo = chunk[self.offset];
                    let hi = chunk[self.offset + 1];
                    self.offset += 2;
                    units.push(u16::from_le_bytes([lo, hi]));
                }
            } else {
                for _ in 0..can_take {
                    units.push(u16::from(chunk[self.offset]));
                    self.offset += 1;
                }
            }
            remaining -= can_take;
        }
        self.skip(rt_runs * 4 + ext_bytes);
        Some(String::from_utf16_lossy(&units))
    }
}

fn read_xls_bytes(bytes: &[u8]) -> Result<Vec<SheetData>, String> {
    let stream = extract_ole2_workbook_stream(bytes)?;
    let mut pos = 0usize;
    let mut sst: Vec<String> = Vec::new();
    let mut boundsheets: Vec<(String, usize)> = Vec::new();
    let mut is_1904 = false;
    let mut custom_fmts: HashMap<u32, String> = HashMap::new();
    let mut xf_num_fmts: Vec<u32> = Vec::new();

    // Parse Workbook Globals substream.
    while pos + 4 <= stream.len() {
        let rec_id = read_u16_le(&stream, pos).unwrap_or(0);
        let rec_len = read_u16_le(&stream, pos + 2).unwrap_or(0) as usize;
        let data_start = pos + 4;
        let Some(data) = stream.get(data_start..data_start + rec_len) else {
            break;
        };
        pos = data_start + rec_len;

        match rec_id {
            0x000A => break, // EOF of workbook globals
            0x0022 => {
                // DATEMODE: 1 means 1904 date system
                if let Some(mode) = read_u16_le(data, 0) {
                    is_1904 = mode == 1;
                }
            }
            0x041E => {
                // FORMAT
                if let (Some(fmt_id), Some(code)) =
                    (read_u16_le(data, 0), read_biff8_u16_string(data, 2))
                {
                    custom_fmts.insert(u32::from(fmt_id), code);
                }
            }
            0x00E0 => {
                // XF: offset 2 holds the format index
                if let Some(fmt_id) = read_u16_le(data, 2) {
                    xf_num_fmts.push(u32::from(fmt_id));
                }
            }
            0x0085 => {
                // BOUNDSHEET
                if let Some(sheet_off) = read_u32_le(data, 0) {
                    let name = read_biff8_short_string(data, 6)
                        .unwrap_or_else(|| format!("Sheet{}", boundsheets.len() + 1));
                    boundsheets.push((name, sheet_off as usize));
                }
            }
            0x00FC => {
                // SST + any immediately following CONTINUE (0x003C) records
                let unique_count = read_u32_le(data, 4).unwrap_or(0) as usize;
                let mut chunks = vec![data];
                while pos + 4 <= stream.len() && read_u16_le(&stream, pos) == Some(0x003C) {
                    let c_len = read_u16_le(&stream, pos + 2).unwrap_or(0) as usize;
                    let c_start = pos + 4;
                    if let Some(c_data) = stream.get(c_start..c_start + c_len) {
                        chunks.push(c_data);
                        pos = c_start + c_len;
                    } else {
                        break;
                    }
                }
                let mut reader = SstReader {
                    chunks,
                    chunk_idx: 0,
                    offset: 8,
                };
                sst.reserve(unique_count.min(100_000));
                for _ in 0..unique_count {
                    let Some(s) = reader.read_string() else {
                        break;
                    };
                    sst.push(s);
                }
            }
            _ => {}
        }
    }

    let xf_dates: Vec<Option<ExcelDateKind>> = xf_num_fmts
        .into_iter()
        .map(|id| classify_date_numfmt(id, custom_fmts.get(&id).map(String::as_str)))
        .collect();
    let format_num = |val: f64, xf_idx: Option<u16>| -> String {
        if let Some(kind) = xf_idx
            .and_then(|i| xf_dates.get(usize::from(i)).copied())
            .flatten()
            && let Some(formatted) = format_excel_serial_date(val, is_1904, kind)
        {
            return formatted;
        }
        format_excel_float(val)
    };

    if boundsheets.is_empty() {
        return Err("No worksheets found inside .xls workbook.".into());
    }

    let mut sheets = Vec::new();
    for (sheet_name, start_off) in boundsheets {
        let mut cells: HashMap<(usize, usize), String> = HashMap::new();
        let mut max_row = 0usize;
        let mut max_col = 0usize;
        let mut p = start_off;
        let mut pending_formula_cell: Option<(usize, usize)> = None;

        while p + 4 <= stream.len() {
            let rec_id = read_u16_le(&stream, p).unwrap_or(0);
            let rec_len = read_u16_le(&stream, p + 2).unwrap_or(0) as usize;
            let d_start = p + 4;
            let Some(data) = stream.get(d_start..d_start + rec_len) else {
                break;
            };
            p = d_start + rec_len;

            let mut put = |r: usize, c: usize, val: String| {
                max_row = max_row.max(r + 1);
                max_col = max_col.max(c + 1);
                cells.insert((r, c), val);
            };

            match rec_id {
                0x000A => break, // EOF of worksheet
                0x00FD => {
                    // LABELSST
                    if let (Some(r), Some(c), Some(idx)) = (
                        read_u16_le(data, 0),
                        read_u16_le(data, 2),
                        read_u32_le(data, 6),
                    ) && let Some(s) = sst.get(idx as usize)
                    {
                        put(usize::from(r), usize::from(c), s.clone());
                    }
                }
                0x0204 => {
                    // LABEL
                    if let (Some(r), Some(c), Some(s)) = (
                        read_u16_le(data, 0),
                        read_u16_le(data, 2),
                        read_biff8_u16_string(data, 6),
                    ) {
                        put(usize::from(r), usize::from(c), s);
                    }
                }
                0x0203 => {
                    // NUMBER
                    if let (Some(r), Some(c), Some(v)) = (
                        read_u16_le(data, 0),
                        read_u16_le(data, 2),
                        read_f64_le(data, 6),
                    ) {
                        let xf = read_u16_le(data, 4);
                        put(usize::from(r), usize::from(c), format_num(v, xf));
                    }
                }
                0x027E => {
                    // RK
                    if let (Some(r), Some(c), Some(rk)) = (
                        read_u16_le(data, 0),
                        read_u16_le(data, 2),
                        read_u32_le(data, 6),
                    ) {
                        let xf = read_u16_le(data, 4);
                        put(
                            usize::from(r),
                            usize::from(c),
                            format_num(decode_rk(rk), xf),
                        );
                    }
                }
                0x00BD => {
                    // MULRK
                    if data.len() >= 6
                        && let (Some(r), Some(first_c), Some(last_c)) = (
                            read_u16_le(data, 0),
                            read_u16_le(data, 2),
                            read_u16_le(data, data.len() - 2),
                        )
                    {
                        let count = usize::from(last_c.saturating_sub(first_c)) + 1;
                        for idx in 0..count {
                            let xf = read_u16_le(data, 4 + idx * 6);
                            let rk_off = 4 + idx * 6 + 2;
                            if let Some(rk) = read_u32_le(data, rk_off) {
                                put(
                                    usize::from(r),
                                    usize::from(first_c) + idx,
                                    format_num(decode_rk(rk), xf),
                                );
                            }
                        }
                    }
                }
                0x0205 => {
                    // BOOLERR
                    if let (Some(r), Some(c)) = (read_u16_le(data, 0), read_u16_le(data, 2))
                        && data.len() >= 8
                        && data[7] == 0
                    {
                        put(
                            usize::from(r),
                            usize::from(c),
                            if data[6] != 0 { "1" } else { "0" }.into(),
                        );
                    }
                }
                0x0006 => {
                    // FORMULA cached value
                    pending_formula_cell = None;
                    if let (Some(r), Some(c)) = (read_u16_le(data, 0), read_u16_le(data, 2))
                        && data.len() >= 14
                    {
                        if data[12] == 0xFF && data[13] == 0xFF {
                            match data[6] {
                                0 => pending_formula_cell = Some((usize::from(r), usize::from(c))),
                                1 => put(
                                    usize::from(r),
                                    usize::from(c),
                                    if data[8] != 0 { "1" } else { "0" }.into(),
                                ),
                                _ => {}
                            }
                        } else if let Some(v) = read_f64_le(data, 6) {
                            put(usize::from(r), usize::from(c), format_excel_float(v));
                        }
                    }
                }
                0x0207 => {
                    // STRING record following a string-valued FORMULA
                    if let Some((r, c)) = pending_formula_cell.take()
                        && let Some(s) = read_biff8_u16_string(data, 0)
                    {
                        put(r, c, s);
                    }
                }
                _ => {}
            }
        }

        let mut rows = Vec::new();
        for r in 0..max_row {
            let mut row = Vec::with_capacity(max_col);
            let mut non_empty = false;
            for c in 0..max_col {
                let val = cells.remove(&(r, c)).unwrap_or_default();
                if !val.is_empty() {
                    non_empty = true;
                }
                row.push(val);
            }
            if non_empty {
                rows.push(row);
            }
        }
        sheets.push(SheetData {
            name: sheet_name,
            rows,
        });
    }

    Ok(sheets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta() -> Vec<ColumnMeta> {
        let col = |name: &str, is_numeric: bool| ColumnMeta {
            name: name.into(),
            type_name: if is_numeric { "bigint" } else { "varchar" }.into(),
            comment: String::new(),
            is_numeric,
            is_json: false,
            is_binary: false,
            is_primary_key: false,
            schema: String::new(),
            table: String::new(),
            org_table: String::new(),
            org_name: String::new(),
        };
        vec![col("id", true), col("snowflake", true), col("note", false)]
    }

    #[test]
    fn writes_valid_ooxml_xlsx_preserving_unicode_xml_escapes_and_large_ids() {
        let path = std::env::temp_dir().join("dockline_test_export.xlsx");
        let cols = vec!["id".into(), "snowflake".into(), "note".into()];
        let meta = sample_meta();
        let mut writer = XlsxWriter::create(&path, &cols, &meta, false).unwrap();
        writer
            .write_row(&[
                Cell::Text("42".into()),
                Cell::Text("1234567890123456789".into()),
                Cell::Text("测试 & <XML> \"ok\"".into()),
            ])
            .unwrap();
        writer
            .write_row(&[Cell::Null, Cell::Text("00123".into()), Cell::Null])
            .unwrap();
        writer.finish().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        // ZIP local file header & EOCD signatures
        assert_eq!(&bytes[0..4], b"PK\x03\x04");
        assert!(bytes.windows(4).any(|w| w == b"PK\x05\x06"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("xl/worksheets/sheet1.xml"));
        // Normal number stored as numeric `<v>42</v>`
        assert!(text.contains("<c r=\"A2\"><v>42</v></c>"));
        // 19-digit snowflake ID & leading-zero code stored as strings to avoid Excel truncation
        assert!(text.contains("1234567890123456789</t></is></c>"));
        assert!(text.contains("00123</t></is></c>"));
        assert!(text.contains("测试 &amp; &lt;XML&gt; &quot;ok&quot;"));
    }

    #[test]
    fn writes_valid_ole2_biff8_xls_with_utf16_chinese_and_sst_continue() {
        let path = std::env::temp_dir().join("dockline_test_export.xls");
        let cols = vec!["id".into(), "snowflake".into(), "note".into()];
        let meta = sample_meta();
        let mut writer = XlsWriter::create(&path, &cols, &meta, true).unwrap();
        // Include a long Chinese string (>5000 chars) to exercise BIFF8 SST CONTINUE splitting.
        let long_cjk = "浦东企业数据核查".repeat(700);
        writer
            .write_row(&[
                Cell::Text("100".into()),
                Cell::Text("9876543210987654321".into()),
                Cell::Text(long_cjk),
            ])
            .unwrap();
        writer
            .write_row(&[
                Cell::Null,
                Cell::Text("7".into()),
                Cell::Text("中文".into()),
            ])
            .unwrap();
        writer.finish().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(bytes.len() % 512, 0);
        // OLE2 Compound Document magic
        assert_eq!(
            &bytes[0..8],
            &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]
        );
        // Workbook BOF at sector 0 (offset 512)
        assert_eq!(&bytes[512..516], &[0x09, 0x08, 0x10, 0x00]);
        // Verify BIFF8 CONTINUE record (0x003C) was emitted for the large SST
        assert!(bytes[512..].windows(2).any(|w| w == [0x3C, 0x00]));
    }

    #[test]
    fn round_trips_xlsx_and_xls_workbooks_including_chinese_and_large_sst() {
        let dir = std::env::temp_dir();
        let xlsx_path = dir.join("dockline_roundtrip_test.xlsx");
        let xls_path = dir.join("dockline_roundtrip_test.xls");
        let cols = vec!["id".into(), "snowflake".into(), "note".into()];
        let meta = sample_meta();
        let long_cjk = "浦东企业数据核查".repeat(650);

        let mut w_xlsx = XlsxWriter::create(&xlsx_path, &cols, &meta, false).unwrap();
        w_xlsx
            .write_row(&[
                Cell::Text("42".into()),
                Cell::Text("1234567890123456789".into()),
                Cell::Text("测试 & <XML> \"ok\"".into()),
            ])
            .unwrap();
        w_xlsx
            .write_row(&[
                Cell::Null,
                Cell::Text("00123".into()),
                Cell::Text("中文".into()),
            ])
            .unwrap();
        w_xlsx.finish().unwrap();

        let sheets = read_workbook(&xlsx_path).unwrap();
        let _ = std::fs::remove_file(&xlsx_path);
        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].name, "Sheet1");
        assert_eq!(sheets[0].rows[0], vec!["id", "snowflake", "note"]);
        assert_eq!(
            sheets[0].rows[1],
            vec!["42", "1234567890123456789", "测试 & <XML> \"ok\""]
        );
        assert_eq!(sheets[0].rows[2], vec!["", "00123", "中文"]);

        let mut w_xls = XlsWriter::create(&xls_path, &cols, &meta, false).unwrap();
        w_xls
            .write_row(&[
                Cell::Text("100".into()),
                Cell::Text("9876543210987654321".into()),
                Cell::Text(long_cjk.clone()),
            ])
            .unwrap();
        w_xls
            .write_row(&[
                Cell::Null,
                Cell::Text("7".into()),
                Cell::Text("中文".into()),
            ])
            .unwrap();
        w_xls.finish().unwrap();

        let xls_sheets = read_workbook(&xls_path).unwrap();
        let _ = std::fs::remove_file(&xls_path);
        assert_eq!(xls_sheets.len(), 1);
        assert_eq!(xls_sheets[0].rows[0], vec!["id", "snowflake", "note"]);
        assert_eq!(xls_sheets[0].rows[1][0], "100");
        assert_eq!(xls_sheets[0].rows[1][1], "9876543210987654321");
        assert_eq!(xls_sheets[0].rows[1][2], long_cjk);
        assert_eq!(xls_sheets[0].rows[2], vec!["", "7", "中文"]);
    }

    #[test]
    fn decodes_excel_serial_dates_guards_col_refs_and_truncates_long_xlsx_cells() {
        // 1900 date system: 45292 == 2024-01-01; 45292.5 == 2024-01-01 12:00:00
        assert_eq!(
            format_excel_serial_date(45292.0, false, ExcelDateKind::Date).as_deref(),
            Some("2024-01-01")
        );
        assert_eq!(
            format_excel_serial_date(45292.5, false, ExcelDateKind::DateTime).as_deref(),
            Some("2024-01-01 12:00:00")
        );
        // 1904 date system: 0 == 1904-01-01
        assert_eq!(
            format_excel_serial_date(0.0, true, ExcelDateKind::Date).as_deref(),
            Some("1904-01-01")
        );

        // Column reference bounds & overflow protection
        assert_eq!(parse_col_ref("A1"), Some(0));
        assert_eq!(parse_col_ref("XFD1"), Some(16_383));
        assert_eq!(parse_col_ref("XFE1"), None);
        assert_eq!(parse_col_ref("ZZZZZZZZZZZZ1"), None);

        // XlsxWriter truncates cell strings to Excel's 32,767 char limit
        let path = std::env::temp_dir().join("dockline_long_cell_test.xlsx");
        let cols = vec!["body".into()];
        let meta = vec![ColumnMeta {
            name: "body".into(),
            ..Default::default()
        }];
        let huge = "A".repeat(40_000);
        let mut writer = XlsxWriter::create(&path, &cols, &meta, false).unwrap();
        writer.write_row(&[Cell::Text(huge)]).unwrap();
        writer.finish().unwrap();
        let sheets = read_workbook(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(sheets[0].rows[1][0].chars().count(), 32_767);
    }
}
