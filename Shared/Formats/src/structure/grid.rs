use super::{Diagnostic, MAX_ROWS, Preview, Result};

const MAX_COLUMNS: usize = 256;
const MAX_CELLS: usize = 32768;

pub(super) fn parse(text: &str, delimiter: u8) -> Result<Preview> {
    check_quotes(text, delimiter)?;
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut grid = Vec::new();
    let mut cells = 0;
    for record in reader.records() {
        let row = record.map_err(|error| {
            let offset = record_start(text, error.position());
            let message = match error.kind() {
                csv::ErrorKind::UnequalLengths {
                    expected_len, len, ..
                } => {
                    format!("Expected {expected_len} columns, found {len}")
                }
                _ => "Invalid record".into(),
            };
            Diagnostic::new(offset, message)
        })?;
        cells += row.len();
        if grid.len() >= MAX_ROWS || row.len() > MAX_COLUMNS || cells > MAX_CELLS {
            return Err(Diagnostic::new(
                record_start(text, row.position()),
                "Table preview limit exceeded",
            ));
        }
        grid.push(crate::Record {
            offset: record_start(text, row.position()),
            cells: row.iter().map(str::to_owned).collect(),
        });
    }
    Ok(Preview::Grid(grid))
}

fn record_start(text: &str, position: Option<&csv::Position>) -> usize {
    let start = position.map_or(0, |p| p.byte() as usize);
    text.len() - text[start..].trim_start_matches(['\r', '\n']).len()
}

// The csv reader deliberately recovers bad quotes. Diagnose those first so
// a missing quote never silently swallows the rest of the table.
fn check_quotes(text: &str, delimiter: u8) -> Result {
    enum Field {
        Start,
        Bare,
        Quoted(usize),
        Closed(usize),
    }
    use Field::*;
    let mut field = Start;
    for (i, byte) in text.bytes().enumerate() {
        field = match (field, byte) {
            (Start, b'"') => Quoted(i),
            (Quoted(start), b'"') => Closed(start),
            (Quoted(start), _) | (Closed(start), b'"') => Quoted(start),
            (_, b'\r' | b'\n') => Start,
            (_, b) if b == delimiter => Start,
            (Closed(_), _) => {
                return Err(Diagnostic::new(
                    i,
                    "Expected a separator after closing quote",
                ));
            }
            (Bare, b'"') => {
                return Err(Diagnostic::new(i, "Unexpected quote inside unquoted field"));
            }
            _ => Bare,
        };
    }
    if let Quoted(start) = field {
        return Err(Diagnostic::new(start, "Unclosed quoted field"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::preview;
    use crate::{Format, Preview};

    #[test]
    fn quoted_records_keep_embedded_lines_and_delimiters() {
        for (format, sep) in [(Format::Csv, ','), (Format::Tsv, '\t')] {
            let text = format!("열{sep}내용\r\n1{sep}\"가{sep}\"\"나\"\"\r\n다\"\r\n2{sep}");
            let Preview::Grid(grid) = preview(format, &text).unwrap() else {
                panic!()
            };
            assert_eq!(grid.len(), 3);
            assert_eq!(grid[1].cells[1], format!("가{sep}\"나\"\r\n다"));
            assert_eq!(grid[2].cells[1], "");
        }
    }

    #[test]
    fn malformed_records_mark_the_first_bad_byte_or_row() {
        for (text, offset) in [
            ("a,b\n1,\"2", 6),
            ("a\"b,c", 1),
            ("\"a\"x,b", 3),
            ("한,글\r\n1", "한,글\r\n".len()),
            ("a,b\n1,2,3", 4),
        ] {
            assert_eq!(preview(Format::Csv, text).unwrap_err().offset, offset);
        }
        assert!(preview(Format::Tsv, &"\t".repeat(super::MAX_COLUMNS)).is_err());
    }
}
