//! Bound successful reads after redaction, before committing any bytes to stdout.
use super::{Envelope, Layout, Line, human};
use crate::Result;
use serde::Serialize;
use serde_json::Value;
use std::io::Write;

const ROWS: usize = 100;
const BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Budget {
    Unlimited,
    Read,
    Page,
    Assets,
    Profiles,
}

#[derive(Clone, Copy, Serialize)]
struct Notice {
    truncated: bool,
    continuation: Continuation,
}

#[derive(Clone, Copy, Serialize)]
enum Continuation {
    #[serde(rename = "--all")]
    All,
    #[serde(rename = "--full-output")]
    FullOutput,
}

const CLIPPED: Notice = Notice {
    truncated: true,
    continuation: Continuation::FullOutput,
};
const MORE: Notice = Notice {
    truncated: true,
    continuation: Continuation::All,
};

#[derive(Serialize)]
struct Preview<'a> {
    #[serde(flatten)]
    result: &'a Envelope,
    #[serde(flatten)]
    notice: Option<Notice>,
}

impl Preview<'_> {
    fn bytes(&self, table: Option<human::View>, headline: &[Line]) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if let Some(view) = table {
            for line in headline {
                writeln!(bytes, "{}", line.as_str())?;
            }
            human::render(&mut bytes, self.result, view)?;
            if let Some(notice) = self.notice {
                let hint = match notice.continuation {
                    Continuation::All => "--all to the same read for all pages",
                    Continuation::FullOutput => {
                        "--full-output to the same read for the complete response"
                    }
                };
                writeln!(bytes, "Output truncated. Add {hint}.")?;
            }
        } else {
            serde_json::to_writer(&mut bytes, self)?;
            bytes.push(b'\n');
        }
        Ok(bytes)
    }
}

impl Budget {
    pub(super) fn render(
        self,
        result: &mut Envelope,
        table: Option<human::View>,
        mut headline: Vec<Line>,
    ) -> Result<Vec<u8>> {
        if self == Self::Unlimited || result.event.is_some() {
            return Preview {
                result,
                notice: None,
            }
            .bytes(table, &headline);
        }
        let mut count = self.count(&result.data);
        let mut notice = (self == Self::Page).then_some(MORE);
        if count > ROWS {
            count = ROWS;
            self.shorten(result, count);
            notice = Some(CLIPPED);
        }
        loop {
            let bytes = Preview { result, notice }.bytes(table, &headline)?;
            if bytes.len() <= BYTES {
                return Ok(bytes);
            }
            headline.clear();
            // Shrink by whole records. A single oversized record becomes an ID-only receipt.
            if count <= 1 {
                retain_ids(result);
                return Preview {
                    result,
                    notice: Some(CLIPPED),
                }
                .bytes(table, &headline);
            }
            count /= 2;
            self.shorten(result, count);
            notice = Some(CLIPPED);
        }
    }

    fn count(self, data: &Value) -> usize {
        if self == Self::Profiles {
            return data.as_object().map_or(0, |map| map.len());
        }
        if self == Self::Assets {
            return data
                .get("assets")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
        }
        human::list_items(data).map_or(0, <[_]>::len)
    }

    fn shorten(self, result: &mut Envelope, count: usize) {
        let data = &mut result.data;
        if self == Self::Profiles {
            if let Some(map) = data.as_object_mut() {
                let mut remaining = count;
                map.retain(|_, _| {
                    let keep = remaining > 0;
                    remaining = remaining.saturating_sub(1);
                    keep
                });
            }
        } else if self == Self::Assets {
            if let Some(items) = data.get_mut("assets").and_then(Value::as_array_mut) {
                items.truncate(count);
            }
        } else if let Some(items) = data.as_array_mut() {
            items.truncate(count);
        } else if let Some(map) = data.as_object_mut() {
            // The server cursor would skip the omitted tail.
            map.remove("next_cursor");
            for key in ["items", "entries"] {
                if let Some(items) = map.get_mut(key).and_then(Value::as_array_mut) {
                    items.truncate(count);
                    break;
                }
            }
        }
    }
}

fn retain_ids(result: &mut Envelope) {
    let mut ids = serde_json::Map::new();
    for key in ["id", "payment_id"] {
        if let Some(id) = result
            .data
            .get(key)
            .and_then(Value::as_str)
            .filter(|id| id.len() <= 256)
        {
            ids.insert(key.into(), Value::String(id.into()));
        }
    }
    result.data = if ids.is_empty() {
        Value::Null
    } else {
        Value::Object(ids)
    };
    result.layout = Layout::Fields;
    result.card = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn preview(budget: Budget, data: Value) -> Value {
        let mut result = Envelope::local(data).unwrap();
        let bytes = budget.render(&mut result, None, Vec::new()).unwrap();
        assert!(bytes.len() <= BYTES);
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn wallet_headline_shares_the_table_byte_limit() {
        let render = |budget: Budget, size: usize| {
            let mut wallet = Envelope::local(json!({"id":"w", "name":"wallet"})).unwrap();
            let lines = vec![Line::default().text(&"x".repeat(size))];
            let bytes = budget
                .render(&mut wallet, Some(human::View::plain()), lines)
                .unwrap();
            String::from_utf8(bytes).unwrap()
        };
        let space = BYTES - render(Budget::Read, 0).len();
        let exact = render(Budget::Read, space);
        assert_eq!(exact.len(), BYTES);
        assert!(exact.starts_with(&"x".repeat(space)));
        assert!(exact.contains("wallet"));
        for size in [space + 1, 70_000] {
            let clipped = render(Budget::Read, size);
            assert!(clipped.len() <= BYTES);
            assert!(!clipped.contains("xxx"));
            assert!(clipped.contains("Output truncated. Add --full-output"));
            assert_eq!(render(Budget::Unlimited, size).len(), BYTES + size - space);
        }
    }

    #[test]
    fn byte_limit_includes_the_newline_and_overflow_never_splits_utf8() {
        let mut empty = Envelope::local("").unwrap();
        let space = BYTES
            - Budget::Read
                .render(&mut empty, None, Vec::new())
                .unwrap()
                .len();
        let exact = "a".repeat(space);
        assert_eq!(preview(Budget::Read, json!(exact))["data"], exact);
        let over = preview(Budget::Read, json!(format!("{}é", &exact[1..])));
        assert_eq!(over["data"], Value::Null);
        assert_eq!(over["continuation"], "--full-output");
        let mut event = Envelope::event(json!(exact), "update".into(), None);
        let bytes = Budget::Read.render(&mut event, None, Vec::new()).unwrap();
        assert!(bytes.len() > BYTES);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["data"],
            exact
        );
    }

    #[test]
    fn byte_pressure_keeps_a_prefix_of_complete_entries() {
        let entry = "x".repeat(BYTES / 2);
        let page = preview(
            Budget::Page,
            json!({"entries":[entry, entry], "next_cursor":"skip"}),
        );
        assert_eq!(page["data"], json!({"entries":[entry]}));
        assert_eq!(page["continuation"], "--full-output");
    }

    #[test]
    fn profile_names_are_rows_only_for_the_profile_list() {
        let profiles: serde_json::Map<_, _> =
            (0..=ROWS).map(|n| (format!("p{n}"), json!({}))).collect();
        let data = Value::Object(profiles);
        assert_eq!(preview(Budget::Read, data.clone())["data"], data);
        let bounded = preview(Budget::Profiles, data);
        assert_eq!(bounded["data"].as_object().unwrap().len(), ROWS);
        assert_eq!(bounded["truncated"], true);
    }
}
