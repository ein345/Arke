use std::io::{Read, Seek, SeekFrom};

use calamine::{Data, Range, Reader, SheetType, SheetVisible, Xls, XlsError, XlsOptions};

use super::{
    Cell, MAX_CELL, MAX_FILE, OfficeError, SHEET_COLS, SHEET_ROWS, Sheet, Workbook, format_date,
};

// The BIFF reader materializes values and cached formula ranges across all sheets.
const MAX_WORKBOOK_CELLS: usize = 1_000_000;

/// Reads an Excel binary workbook into the same preview grid used for Open XML workbooks.
pub fn read_xls(mut reader: impl Read + Seek, index: usize) -> Result<Workbook, OfficeError> {
    if reader.seek(SeekFrom::End(0))? > MAX_FILE {
        return Err(OfficeError::TooLarge);
    }
    reader.rewind()?;
    let mut options = XlsOptions::default();
    options.max_cells = MAX_WORKBOOK_CELLS;
    let mut xls = Xls::new_with_options(reader, options).map_err(read_error)?;
    let names: Vec<_> = xls
        .sheets_metadata()
        .iter()
        .filter(|s| s.typ == SheetType::WorkSheet && s.visible == SheetVisible::Visible)
        .map(|s| s.name.clone())
        .collect();
    let index = index.min(names.len().saturating_sub(1));
    let mut sheet = Sheet::default();
    if let Some(name) = names.get(index) {
        let range = xls.worksheet_range(name).map_err(read_error)?;
        sheet = preview_sheet(&range, xls.has_1904_epoch());
    }
    Ok(Workbook {
        names,
        index,
        sheet,
    })
}

fn read_error(error: XlsError) -> OfficeError {
    match error {
        XlsError::Password => OfficeError::Protected,
        XlsError::CellLimitExceeded { .. } => OfficeError::TooLarge,
        XlsError::Io(io) => OfficeError::Io(io),
        other => {
            log::debug!("office: unreadable binary workbook: {other}");
            OfficeError::Malformed
        }
    }
}

fn preview_sheet(range: &Range<Data>, date1904: bool) -> Sheet {
    let Some((last_row, last_col)) = range.end() else {
        return Sheet::default();
    };
    let rows = last_row + 1;
    let cols = last_col + 1;
    Sheet {
        rows: (0..rows.min(SHEET_ROWS))
            .map(|r| {
                (0..cols.min(SHEET_COLS))
                    .map(|c| {
                        range
                            .get_value((r, c))
                            .map_or_else(Cell::default, |v| cell(v, date1904))
                    })
                    .collect()
            })
            .collect(),
        total_rows: Some(rows),
        more_rows: rows > SHEET_ROWS,
        more_cols: cols > SHEET_COLS,
        truncated: false,
    }
}

fn cell(value: &Data, date1904: bool) -> Cell {
    let text = match value {
        Data::String(s) => s
            .chars()
            .take(MAX_CELL)
            .collect::<String>()
            .replace(['\r', '\n', '\t'], " "),
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
        Data::DateTime(dt) => {
            let serial = dt.as_f64();
            if dt.is_duration() {
                let seconds = (serial * 86400.0).round() as i64;
                let sign = if seconds < 0 { "-" } else { "" };
                let seconds = seconds.unsigned_abs();
                format!(
                    "{sign}{}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                )
            } else {
                let date = serial >= 1.0 || date1904 && serial == 0.0;
                format_date(
                    serial,
                    date1904,
                    (date, !date || serial.fract() != 0.0, true),
                )
                .unwrap_or_else(|| serial.to_string())
            }
        }
        other => other.to_string(),
    };
    Cell {
        text,
        numeric: matches!(value, Data::Int(_) | Data::Float(_) | Data::DateTime(_)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn previews_binary_sheets_in_tab_order_at_their_original_coordinates() {
        let read = |index| read_xls(Cursor::new(super::super::fixtures::XLS), index).unwrap();
        let first = read(0);
        assert_eq!(first.names, ["汇总", "明细", "Empty"]);
        let grid = first.sheet;
        assert_eq!(grid.total_rows, Some(211));
        assert_eq!(grid.rows.len(), SHEET_ROWS as usize);
        assert_eq!(grid.columns(), SHEET_COLS as usize);
        assert!(grid.more_rows && grid.more_cols);
        assert_eq!(grid.rows[0][0], Cell::default());
        assert_eq!(grid.rows[1][1].text, "设备 编号");
        assert_eq!(grid.rows[1][2].text, "123.5");
        assert!(grid.rows[1][2].numeric);
        assert_eq!(grid.rows[2][1].text, "2026-07-25");
        assert_eq!(grid.rows[2][2].text, "TRUE");
        assert_eq!(read(1).sheet.rows[2][0].text, "明细内容");
        assert!(read(2).sheet.rows.is_empty());
    }
}
