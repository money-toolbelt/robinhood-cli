//! `rhd transactions splits` — stock splits paid into an account.
//!
//! A split is not an order, so neither order feed records it, and a
//! realized-gains replay built on the order feeds alone sells more shares
//! than it bought after a forward split (or fewer after a reverse one).
//! `GET /corp_actions/v2/split_payments/` is where Robinhood records what
//! each split did to each account: the shares before and after, the ratio
//! and the date (docs/api.md §3.15, LIVE-VERIFIED 2026-12-14).
//!
//! The listing answers for the default account unless `account_numbers`
//! scopes it to another, so `--all-accounts` fans out one read per
//! account, as the option-event read does. A row names its instruments by
//! id only; the tickers come from the batched instruments read.

use std::collections::HashMap;

use pk_cli_core::{output, CliError, Paged, RangeArgs};
use serde::Serialize;
use serde_json::Value;

use crate::commands::{date_of, date_within, fanout, str_at, trim_quantity, Ctx};
use crate::config::API_BASE;

pub const PATH: &str = "/corp_actions/v2/split_payments/";

/// A split's ratio in the family's corporate-action shape: `new` shares
/// for every `old` (a 4-for-1 is `{new: 4, old: 1}`, a 1-for-10 reverse
/// split `{new: 1, old: 10}`).
#[derive(Debug, Serialize, PartialEq)]
pub struct SplitRatio {
    pub new: String,
    pub old: String,
}

/// One split as paid into one account (`split-payment/v1`).
#[derive(Debug, Serialize)]
pub struct SplitPayment {
    pub id: String,
    /// The split's effective date (`split.effective_date`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// The payment's state: `paid` on the rows read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// `forward` | `reverse`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    /// From `split.multiplier` (new) and `split.divisor` (old).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split_ratio: Option<SplitRatio>,
    /// The split's own id, shared by every account it was paid into: the
    /// family's `corporate_action_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corporate_action_id: Option<String>,
    /// The ticker after the split, from the new instrument. Omitted when
    /// it did not resolve: a wrong ticker is worse than a missing one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    /// The ticker before the split, only when the split moved the shares
    /// to another instrument.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_symbol: Option<String>,
    /// Only when it differs from `instrument_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_instrument_id: Option<String>,
    /// Shares held before the split.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_shares: Option<String>,
    /// Shares held after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_shares: Option<String>,
    /// The wire's `fractional_remainder`: zero on the rows read
    /// (Robinhood accounts hold fractional shares). What a non-zero one means is
    /// UNVERIFIED-LIVE (docs/api.md §3.15).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fractional_remainder: Option<String>,
    /// The day the payment was made (the date of the wire's `paid_at`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_number: Option<String>,
    /// Tagged by `--all-accounts` (docs/api.md §3.14).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_kind: Option<String>,
    /// `true` on a row from the login's default account under
    /// `--all-accounts`; omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_default: Option<bool>,
}

/// An instrument id as the wire should carry it: a bare UUID. Anything
/// else is dropped before it can reach a URL that carries the bearer token.
fn uuid(v: &Value, key: &str) -> Option<String> {
    let s = str_at(v, key)?;
    let b = s.as_bytes();
    (s.len() == 36
        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
        && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
    .then_some(s)
}

fn instrument_url(id: &str) -> String {
    format!("{API_BASE}/instruments/{id}/")
}

fn split_of(v: &Value) -> &Value {
    v.get("split").unwrap_or(&Value::Null)
}

fn effective_date(v: &Value) -> Option<String> {
    str_at(split_of(v), "effective_date")
}

impl SplitPayment {
    /// Map one payment row. `None` only for a row with no `id`.
    pub fn from_json(v: &Value, symbols: &HashMap<String, String>) -> Option<Self> {
        let id = str_at(v, "id")?;
        let split = split_of(v);
        let new_id = uuid(split, "new_instrument_id");
        let old_id = uuid(split, "old_instrument_id").filter(|o| Some(o) != new_id.as_ref());
        let symbol_of = |id: &Option<String>| {
            id.as_deref()
                .and_then(|i| symbols.get(&instrument_url(i)))
                .cloned()
        };
        let qty = |k: &str| str_at(v, k).map(|q| trim_quantity(&q));
        let split_ratio = match (str_at(split, "multiplier"), str_at(split, "divisor")) {
            (Some(n), Some(o)) => Some(SplitRatio {
                new: trim_quantity(&n),
                old: trim_quantity(&o),
            }),
            _ => None,
        };
        Some(SplitPayment {
            id,
            date: effective_date(v),
            state: str_at(v, "state"),
            direction: str_at(split, "direction"),
            split_ratio,
            corporate_action_id: str_at(split, "id"),
            symbol: symbol_of(&new_id),
            old_symbol: symbol_of(&old_id),
            instrument_id: new_id,
            old_instrument_id: old_id,
            old_shares: qty("old_shares"),
            new_shares: qty("new_shares"),
            fractional_remainder: qty("fractional_remainder"),
            paid_at: date_of(v, "paid_at"),
            account_number: fanout::row_account(v),
            account_kind: fanout::kind_of(v),
            account_default: fanout::default_of(v),
        })
    }
}

/// Keep the rows in range, newest first, and apply `--limit`. An undated
/// row is kept: silently losing a split is the worse failure for tax work.
fn keep<'a>(rows: &'a [Value], range: &RangeArgs) -> Vec<&'a Value> {
    let mut kept: Vec<&Value> = rows
        .iter()
        .filter(|r| match effective_date(r) {
            Some(d) => date_within(&d, range.since.as_deref(), range.until.as_deref()),
            None => true,
        })
        .collect();
    kept.sort_by_key(|r| std::cmp::Reverse(effective_date(r)));
    if let Some(n) = range.limit {
        kept.truncate(n as usize);
    }
    kept
}

/// Both instruments of every kept row, as the URL-keyed rows the batched
/// symbol resolver reads.
fn instrument_rows(rows: &[&Value]) -> Vec<Value> {
    rows.iter()
        .flat_map(|r| {
            let s = split_of(r);
            [uuid(s, "old_instrument_id"), uuid(s, "new_instrument_id")]
        })
        .flatten()
        .map(|id| serde_json::json!({ "instrument": instrument_url(&id) }))
        .collect()
}

/// Map kept rows to payments. Pure.
pub fn join(rows: &[&Value], symbols: &HashMap<String, String>) -> Vec<SplitPayment> {
    rows.iter()
        .filter_map(|r| SplitPayment::from_json(r, symbols))
        .collect()
}

pub fn list(ctx: &Ctx, range: &RangeArgs, all_accounts: bool) -> Result<(), CliError> {
    let token = ctx.access_token()?;
    let scoped = |number: &str| {
        ctx.rh.paginate(
            &token,
            PATH,
            &[("account_numbers", number.to_string())],
            None,
        )
    };
    let rows = if all_accounts {
        fanout::read_all(ctx, &token, false, "split payment", |s| scoped(&s.number))?
    } else if let Some(a) = ctx.account.as_deref() {
        // The same per-row check as the fan-out: an ignored filter would
        // otherwise hand back another account's splits as this one's.
        let scope = fanout::Scope {
            number: a.to_string(),
            kind: None,
            default: false,
        };
        fanout::verify_and_tag(scoped(a)?, &scope, "split payment")?
    } else {
        ctx.rh.paginate(&token, PATH, &[], None)?
    };
    let kept = keep(&rows, range);

    let inst = instrument_rows(&kept);
    let inst_refs: Vec<&Value> = inst.iter().collect();
    let symbols = if inst_refs.is_empty() {
        HashMap::new()
    } else {
        crate::commands::instruments::resolve_symbols(ctx, &token, &inst_refs)?
    };

    let page = Paged::new("split-payment", join(&kept, &symbols));
    if ctx.common.json {
        page.emit(true);
    } else {
        output::table(&table_rows(&page.items));
    }
    Ok(())
}

fn table_rows(items: &[SplitPayment]) -> Vec<Value> {
    items
        .iter()
        .map(|p| {
            let ratio = p
                .split_ratio
                .as_ref()
                .map(|r| format!("{} for {}", r.new, r.old));
            serde_json::json!({
                "date": p.date.as_deref().unwrap_or("?"),
                "symbol": p.symbol.as_deref().unwrap_or("?"),
                "ratio": ratio.as_deref().unwrap_or("?"),
                "before": p.old_shares.as_deref().unwrap_or("?"),
                "after": p.new_shares.as_deref().unwrap_or("?"),
                "state": p.state.as_deref().unwrap_or("?"),
                "account": p.account_number.as_deref().unwrap_or(""),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Value> {
        let v: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/split_payments.json"
        )))
        .unwrap();
        v["results"].as_array().unwrap().clone()
    }

    fn symbols() -> HashMap<String, String> {
        HashMap::from([
            (
                instrument_url("00000000-0000-4000-8000-000000000001"),
                "SAMPL".to_string(),
            ),
            (
                instrument_url("00000000-0000-4000-8000-000000000003"),
                "TESTF".to_string(),
            ),
        ])
    }

    fn range(since: Option<&str>, until: Option<&str>, limit: Option<u32>) -> RangeArgs {
        RangeArgs {
            since: since.map(str::to_string),
            until: until.map(str::to_string),
            limit,
        }
    }

    #[test]
    fn a_forward_split_maps_its_ratio_shares_and_action() {
        let rows = rows();
        let p = SplitPayment::from_json(&rows[0], &symbols()).unwrap();
        assert_eq!(p.date.as_deref(), Some("2026-05-14"));
        assert_eq!(p.direction.as_deref(), Some("forward"));
        assert_eq!(
            p.split_ratio,
            Some(SplitRatio {
                new: "4".into(),
                old: "1".into()
            })
        );
        assert_eq!(p.old_shares.as_deref(), Some("2.5"));
        assert_eq!(p.new_shares.as_deref(), Some("10"));
        assert_eq!(p.fractional_remainder.as_deref(), Some("0"));
        assert_eq!(p.symbol.as_deref(), Some("SAMPL"));
        assert!(p.old_instrument_id.is_none(), "same instrument: no old id");
        assert!(p.old_symbol.is_none());
        assert_eq!(
            p.corporate_action_id.as_deref(),
            Some("00000000-0000-4000-8000-0000000000f5")
        );
        assert_eq!(p.paid_at.as_deref(), Some("2026-05-14"));
        assert_eq!(p.account_number.as_deref(), Some("SAMPLE01"));
    }

    /// A reverse split onto a new instrument keeps both: the old id, and
    /// no guessed ticker for an instrument that did not resolve.
    #[test]
    fn a_reverse_split_onto_a_new_instrument_keeps_the_old_one() {
        let rows = rows();
        let p = SplitPayment::from_json(&rows[1], &symbols()).unwrap();
        assert_eq!(p.direction.as_deref(), Some("reverse"));
        assert_eq!(
            p.split_ratio,
            Some(SplitRatio {
                new: "1".into(),
                old: "10".into()
            })
        );
        assert_eq!(p.symbol.as_deref(), Some("TESTF"));
        assert_eq!(
            p.old_instrument_id.as_deref(),
            Some("00000000-0000-4000-8000-000000000002")
        );
        assert!(p.old_symbol.is_none(), "unresolved: omitted, not guessed");
    }

    #[test]
    fn the_range_filters_on_the_effective_date_newest_first() {
        let rows = rows();
        let kept = keep(&rows, &range(Some("2026-01-01"), None, None));
        let dates: Vec<_> = kept.iter().filter_map(|r| effective_date(r)).collect();
        assert_eq!(dates, ["2026-05-14", "2026-03-10"]);
        let kept = keep(&rows, &range(None, None, Some(1)));
        assert_eq!(kept.len(), 1);
        assert_eq!(effective_date(kept[0]).as_deref(), Some("2026-05-14"));
    }

    /// `--until` bounds the range, and a row with no effective date is
    /// kept whatever the range: a split is never lost silently.
    #[test]
    fn the_range_bounds_until_and_keeps_an_undated_row() {
        let mut rows = rows();
        let kept = keep(&rows, &range(None, Some("2026-03-10"), None));
        let dates: Vec<_> = kept.iter().filter_map(|r| effective_date(r)).collect();
        assert_eq!(dates, ["2026-03-10", "2021-04-15"]);
        rows[0]["split"]
            .as_object_mut()
            .unwrap()
            .remove("effective_date");
        let kept = keep(&rows, &range(Some("2026-01-01"), Some("2026-03-01"), None));
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["id"], "00000000-0000-4000-8000-0000000000f1");
    }

    /// Both instruments of each row are resolved, and an id that is not a
    /// UUID never reaches a URL.
    #[test]
    fn both_instruments_are_resolved_and_only_uuids_are_used() {
        let mut rows = rows();
        rows[2]["split"]["old_instrument_id"] = Value::from("../accounts");
        let refs: Vec<&Value> = rows.iter().collect();
        let urls: Vec<String> = instrument_rows(&refs)
            .iter()
            .map(|r| r["instrument"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(urls.len(), 5);
        assert!(urls.iter().all(|u| !u.contains("..")));
    }
}
