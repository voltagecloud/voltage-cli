//! Bound successful reads after redaction, before committing any bytes to stdout.
use super::{Envelope, Layout, human};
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
    fn bytes(&self, table: Option<human::View>) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if let Some(view) = table {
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
    ) -> Result<Vec<u8>> {
        if self == Self::Unlimited || result.event.is_some() {
            return Preview {
                result,
                notice: None,
            }
            .bytes(table);
        }
        let mut count = self.count(&result.data);
        let mut notice = (self == Self::Page && more_pages(&result.data, count)).then_some(MORE);
        if count > ROWS {
            count = ROWS;
            self.shorten(result, count);
            notice = Some(CLIPPED);
        }
        loop {
            let bytes = Preview { result, notice }.bytes(table)?;
            if bytes.len() <= BYTES {
                return Ok(bytes);
            }
            // Shrink by whole records. A single oversized record becomes an ID-only receipt.
            if count <= 1 {
                retain_ids(result);
                return Preview {
                    result,
                    notice: Some(CLIPPED),
                }
                .bytes(table);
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

fn more_pages(data: &Value, count: usize) -> bool {
    if let Some(more) = data.get("has_more").and_then(Value::as_bool) {
        return more;
    }
    if data
        .get("next_cursor")
        .and_then(Value::as_str)
        .is_some_and(|cursor| !cursor.is_empty())
    {
        return true;
    }
    let offset = data
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    data.get("total")
        .and_then(Value::as_u64)
        .is_some_and(|total| total > offset.saturating_add(count as u64))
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
        let bytes = budget.render(&mut result, None).unwrap();
        assert!(bytes.len() <= BYTES);
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn byte_limit_includes_the_newline_and_overflow_never_splits_utf8() {
        let mut empty = Envelope::local("").unwrap();
        let space = BYTES - Budget::Read.render(&mut empty, None).unwrap().len();
        let exact = "a".repeat(space);
        assert_eq!(preview(Budget::Read, json!(exact))["data"], exact);
        let over = preview(Budget::Read, json!(format!("{}é", &exact[1..])));
        assert_eq!(over["data"], Value::Null);
        assert_eq!(over["continuation"], "--full-output");
        let mut event = Envelope::event(json!(exact), "update".into(), None);
        let bytes = Budget::Read.render(&mut event, None).unwrap();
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

    #[test]
    fn page_hints_respect_explicit_end_and_offset_totals() {
        for page in [
            json!({"items":[1], "next_cursor":"abc"}),
            json!({"items":[1], "offset":2, "total":4}),
            json!({"items":[1], "has_more":true}),
        ] {
            let shown = preview(Budget::Page, page.clone());
            assert_eq!(shown["data"], page);
            assert_eq!(shown["continuation"], "--all");
        }
        for page in [
            json!({"items":[1], "next_cursor":"stale", "has_more":false}),
            json!({"items":[1], "offset":2, "total":3}),
            json!({"items":[], "next_cursor":""}),
        ] {
            assert!(preview(Budget::Page, page).get("truncated").is_none());
        }
    }
}
