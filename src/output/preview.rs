//! Bound the final representation, after redaction and table layout.
use super::{Envelope, Output, redact};
use crate::Result;
use serde::Serialize;
use serde_json::{Value, json};

const ROWS: usize = 100;
const BYTES: usize = 65_536;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Complete,
    Profiles,
    More,
    Unavailable,
}

#[derive(Serialize)]
struct Preview<'a> {
    #[serde(flatten)]
    result: &'a Envelope,
    truncated: bool,
    continuation: &'static str,
}

impl Output {
    pub(crate) fn read(
        &mut self,
        mut result: Envelope,
        secrets: &[&str],
        full: bool,
        page: Page,
    ) -> Result<()> {
        if self.file.is_some() {
            return self.write(result, secrets);
        }
        if !self.show_secrets {
            redact(&mut result.data, secrets);
        }
        let bytes = self.preview(&mut result, full, page)?;
        self.emit(&result, bytes)
    }

    fn preview(&mut self, result: &mut Envelope, full: bool, page: Page) -> Result<Vec<u8>> {
        if page == Page::Unavailable {
            remove_cursor(&mut result.data);
        }
        let rows = Rows::find(&result.data, page);
        let count = rows.len(&result.data);
        if full || count <= ROWS {
            let bytes = match page {
                Page::Complete | Page::Profiles => self.render(result)?,
                Page::More => self.notice(result, "Use --all with the same filters and starting position to retrieve the entire list")?,
                Page::Unavailable => self.notice(result, "Continuation unavailable")?,
            };
            if full || bytes.len() <= BYTES {
                return Ok(bytes);
            }
        }

        // A server cursor would skip rows omitted here.
        if page != Page::Profiles {
            remove_cursor(&mut result.data);
        }
        let hint = if page == Page::Unavailable {
            "Continuation unavailable"
        } else {
            "Use --full-output with the same arguments to replay this page"
        };
        rows.limit(&mut result.data, ROWS);
        let original = result.data.take();
        // Re-render complete prefixes: column widths and styling depend on the rows.
        let mut high = count.min(ROWS);
        let mut low = 1;
        let mut best = None;
        while low <= high {
            let n = low + (high - low) / 2;
            result.data.clone_from(&original);
            rows.limit(&mut result.data, n);
            let bytes = self.notice(result, hint)?;
            if bytes.len() <= BYTES {
                best = Some(bytes);
                low = n + 1;
            } else {
                high = n - 1;
            }
        }
        if let Some(bytes) = best {
            return Ok(bytes);
        }
        self.headline.clear();
        result.data = rows.minimal(&original);
        self.notice(result, hint)
    }

    fn notice(&self, result: &Envelope, continuation: &'static str) -> Result<Vec<u8>> {
        let mut bytes = if self.format.is_machine_readable() {
            serde_json::to_vec(&Preview {
                result,
                truncated: true,
                continuation,
            })?
        } else {
            let mut bytes = self.render(result)?;
            bytes.extend_from_slice(format!("Output truncated. {continuation}.").as_bytes());
            bytes
        };
        bytes.push(b'\n');
        Ok(bytes)
    }
}

fn remove_cursor(data: &mut Value) {
    if let Some(map) = data.as_object_mut() {
        map.remove("next_cursor");
    }
}

fn identity(data: &Value) -> Value {
    for key in ["id", "payment_id"] {
        if let Some(id) = data[key].as_str().filter(|id| id.len() <= 128) {
            return json!({(key): id});
        }
    }
    Value::Null
}

enum Rows {
    Profiles,
    Array,
    Wrapped(&'static str),
    Single,
}

impl Rows {
    fn find(data: &Value, page: Page) -> Self {
        if page == Page::Profiles {
            return Self::Profiles;
        }
        if data.is_array() {
            return Self::Array;
        }
        for key in ["items", "entries", "assets", "events"] {
            if data[key].is_array() {
                return Self::Wrapped(key);
            }
        }
        Self::Single
    }

    fn len(&self, data: &Value) -> usize {
        match self {
            Self::Profiles => data.as_object().map_or(0, |map| map.len()),
            Self::Array => data.as_array().map_or(0, Vec::len),
            Self::Wrapped(key) => data[*key].as_array().map_or(0, Vec::len),
            Self::Single => 0,
        }
    }

    fn limit(&self, data: &mut Value, n: usize) {
        let list = match self {
            Self::Profiles => {
                if let Some(map) = data.as_object_mut() {
                    let mut remaining = n;
                    map.retain(|_, _| {
                        let keep = remaining > 0;
                        remaining = remaining.saturating_sub(1);
                        keep
                    });
                }
                return;
            }
            Self::Array => data,
            Self::Wrapped(key) => &mut data[*key],
            Self::Single => return,
        };
        if let Some(rows) = list.as_array_mut() {
            rows.truncate(n);
        }
    }

    fn minimal(&self, data: &Value) -> Value {
        match self {
            Self::Array => json!([identity(&data[0])]),
            Self::Wrapped(_) if self.len(data) == 0 => identity(data),
            Self::Wrapped(key) => json!({(*key): [identity(&data[*key][0])]}),
            Self::Profiles => Value::Null,
            Self::Single => identity(data),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{output::OutputFormat, style::ColorChoice};
    use uuid::Uuid;

    fn output(format: OutputFormat) -> Output {
        Output::new(format, false, None, ColorChoice::Always, true).unwrap()
    }

    #[test]
    fn newline_counts_toward_the_exact_byte_boundary() {
        for format in [
            OutputFormat::Json,
            OutputFormat::Ndjson,
            OutputFormat::Table,
        ] {
            let mut out = output(format);
            let mut result = Envelope::local(json!({"id":"keep","message":"é"})).unwrap();
            result.resource_id = Some(Uuid::nil());
            let room = BYTES - out.render(&result).unwrap().len();
            result.data["message"] = json!(format!("é{}", "x".repeat(room)));
            let bytes = out.preview(&mut result, false, Page::Complete).unwrap();
            assert_eq!(bytes.len(), BYTES);
            assert_eq!(bytes.last(), Some(&b'\n'));
            result.data["message"] = json!("x".repeat(room + 3));
            let bytes = out.preview(&mut result, false, Page::Complete).unwrap();
            assert!(bytes.len() < BYTES);
            assert_eq!(result.data, json!({"id":"keep"}));
            if format.is_machine_readable() {
                let value: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(value["resource_id"], Uuid::nil().to_string());
                assert_eq!(value["truncated"], true);
            }
        }
    }

    #[test]
    fn headline_and_styles_share_the_table_budget() {
        let mut out = output(OutputFormat::Table);
        out.headline = vec![b'x'; BYTES - 1];
        let mut result = Envelope::local(json!({"id":"wallet"})).unwrap();
        let bytes = out.preview(&mut result, false, Page::Complete).unwrap();
        assert!(bytes.len() <= BYTES);
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .contains("Output truncated")
        );
    }

    #[test]
    fn wrapped_rows_keep_utf8_and_only_complete_pages_offer_the_cursor() {
        let mut out = output(OutputFormat::Json);
        for key in ["items", "entries", "assets", "events"] {
            let row = json!({"payment_id":"abc","memo":"é".repeat(14_000)});
            let mut result =
                Envelope::local(json!({(key):[row,row,row],"next_cursor":"two"})).unwrap();
            let full = out.preview(&mut result, true, Page::More).unwrap();
            let full: Value = serde_json::from_slice(&full).unwrap();
            assert_eq!(full["data"]["next_cursor"], "two");
            assert!(full["continuation"].as_str().unwrap().contains("--all"));
            let bytes = out.preview(&mut result, false, Page::More).unwrap();
            assert!(bytes.len() <= BYTES);
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(page["data"], json!({(key):[row,row]}));
            assert!(
                page["continuation"]
                    .as_str()
                    .unwrap()
                    .contains("--full-output")
            );
        }
    }

    #[test]
    fn oversized_rows_keep_only_short_identifiers() {
        let mut out = output(OutputFormat::Json);
        let big = "x".repeat(BYTES);
        for (data, expected) in [
            (json!({"id":big}), Value::Null),
            (
                json!([{"payment_id":"p","payload":big}]),
                json!([{"payment_id":"p"}]),
            ),
            (
                json!({"events":[{"payload":big}]}),
                json!({"events":[null]}),
            ),
            (json!({"items":[],"payload":big}), Value::Null),
        ] {
            let mut result = Envelope::local(data).unwrap();
            let bytes = out.preview(&mut result, false, Page::Complete).unwrap();
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(page["data"], expected);
            assert_eq!(page["truncated"], true);
        }
    }
}
