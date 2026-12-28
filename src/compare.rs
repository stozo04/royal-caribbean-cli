use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{
    OffsetDateTime, PrimitiveDateTime, format_description::well_known::Rfc3339,
    macros::format_description,
};

use crate::{
    error::{Error, Result},
    prices::{Kind, Quote, Sailing},
};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    version: u8,
    sailing_id: u32,
    ship: String,
    sail_date: String,
    nights: u16,
    guests: Option<u8>,
    pub checked_at: String,
    pub collected_at: String,
    pub items: Vec<Quote>,
}

impl Snapshot {
    pub fn new(
        sailing: &Sailing,
        guests: Option<u8>,
        checked_at: String,
        collected_at: String,
        items: Vec<Quote>,
    ) -> Self {
        Self {
            version: 1,
            sailing_id: sailing.sailing_id,
            ship: sailing.ship.clone(),
            sail_date: sailing.sail_date.clone(),
            nights: sailing.nights,
            guests,
            checked_at,
            collected_at,
            items,
        }
    }

    pub fn filename(&self) -> String {
        let scope = match self.guests {
            Some(n) => format!("fares-{n}"),
            None => "addons".to_string(),
        };
        format!("{}-{scope}.json", self.sailing_id)
    }
}

#[derive(Debug, Serialize)]
pub struct Change<'a> {
    pub events: Vec<&'static str>,
    pub current: &'a Quote,
    pub previous_price_cents: Option<u64>,
    pub previous_cruise_total_cents: Option<u64>,
    pub previous_promotion: Option<&'a str>,
    pub drop_cents: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Comparison<'a> {
    pub baseline: bool,
    pub previous_check: Option<&'a str>,
    pub previous_collection: Option<&'a str>,
    pub tracked: usize,
    pub no_longer_listed: usize,
    pub ambiguous_items: usize,
    pub drops: usize,
    pub changes: Vec<Change<'a>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key<'a> {
    Package(u32),
    Excursion(u16, Option<&'a str>, &'a str),
    Fare(&'a str),
}

fn key(q: &Quote) -> Option<Key<'_>> {
    match q.kind {
        Kind::Fare => Some(Key::Fare(&q.title)),
        Kind::Excursion => Some(Key::Excursion(q.day?, q.port.as_deref(), &q.title)),
        _ => Some(Key::Package(q.product_id?)),
    }
}

fn index(items: &[Quote]) -> Result<BTreeMap<Key<'_>, Option<&Quote>>> {
    let mut result = BTreeMap::new();
    for q in items {
        result
            .entry(key(q).ok_or_else(Error::format)?)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(q));
    }
    Ok(result)
}

// Add-on timestamps have no offset. Compare two such readings as wall times only.
pub fn collected_time(s: &str) -> Option<(bool, i64)> {
    if let Ok(t) = OffsetDateTime::parse(s, &Rfc3339) {
        return Some((true, t.unix_timestamp()));
    }
    let naive = PrimitiveDateTime::parse(
        s,
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    )
    .ok()?;
    Some((false, naive.assume_utc().unix_timestamp()))
}

pub fn compare<'a>(old: Option<&'a Snapshot>, new: &'a Snapshot) -> Result<Comparison<'a>> {
    if new.items.is_empty() || new.items.iter().all(|q| q.price_cents.is_none()) {
        return Err(Error::source(
            "No usable prices. The previous comparison was kept.",
        ));
    }
    let current_time = collected_time(&new.collected_at).ok_or_else(Error::format)?;
    let current = index(&new.items)?;
    let mut report = Comparison {
        baseline: old.is_none(),
        previous_check: old.map(|s| s.checked_at.as_str()),
        previous_collection: old.map(|s| s.collected_at.as_str()),
        tracked: current.values().flatten().count(),
        ambiguous_items: new.items.len() - current.values().flatten().count(),
        no_longer_listed: 0,
        drops: 0,
        changes: vec![],
    };
    let Some(old) = old else {
        return Ok(report);
    };
    if old.version != new.version
        || old.ship != new.ship
        || old.sailing_id != new.sailing_id
        || old.sail_date != new.sail_date
        || old.nights != new.nights
        || old.guests != new.guests
    {
        return Err(Error::state(
            "Previous state belongs to a different trip, occupancy or version. Review the state file.",
        ));
    }
    let prior_time = collected_time(&old.collected_at)
        .ok_or(Error::state("The previous source timestamp is invalid."))?;
    if current_time.0 != prior_time.0 || current_time.1 < prior_time.1 {
        return Err(Error::source(
            "The source timestamp moved backwards or changed format. The baseline was kept.",
        ));
    }
    let previous = index(&old.items)?;
    report.no_longer_listed = previous
        .keys()
        .filter(|k| !current.contains_key(*k))
        .count();
    for (k, quote) in current {
        let Some(q) = quote else {
            continue;
        };
        let prior = match previous.get(&k) {
            Some(None) => {
                report.ambiguous_items += 1;
                report.tracked -= 1;
                continue;
            }
            Some(Some(before)) => Some(*before),
            None => None,
        };
        let mut events = Vec::new();
        let mut drop_cents = None;
        if let Some(p) = prior {
            if q.unit != p.unit || q.title != p.title || q.kind != p.kind {
                events.push("terms_changed");
            } else if q.available != p.available {
                events.push(if q.available {
                    "available_again"
                } else {
                    "unavailable"
                });
            } else if q.available
                && let (Some(now), Some(then)) = (q.price_cents, p.price_cents)
            {
                if now < then {
                    events.push("price_drop");
                    drop_cents = Some(then - now);
                    report.drops += 1;
                } else if now > then {
                    events.push("price_increase");
                } else if q.cruise_total_cents != p.cruise_total_cents {
                    events.push("total_changed");
                }
            }
            if p.promotion != q.promotion {
                events.push("promotion_changed");
            }
        } else {
            events.push("new_listing");
        }
        if !events.is_empty() {
            report.changes.push(Change {
                events,
                current: q,
                previous_price_cents: prior.and_then(|p| p.price_cents),
                previous_cruise_total_cents: prior.and_then(|p| p.cruise_total_cents),
                previous_promotion: prior.and_then(|p| p.promotion.as_deref()),
                drop_cents,
            });
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::snapshot;

    #[test]
    fn first_read_and_repeat_do_not_invent_drops() {
        let a = snapshot();
        let before = compare(None, &a).unwrap();
        assert!(before.baseline);
        assert_eq!(before.drops, 0);
        assert!(before.changes.is_empty());
        let same = compare(Some(&a), &a).unwrap();
        assert!(!same.baseline);
        assert!(same.changes.is_empty());
    }

    #[test]
    fn compares_cents_and_label_independently() {
        let a = snapshot();
        let mut b = snapshot();
        b.items[0].price_cents = Some(1899);
        b.items[0].promotion = Some("15% off".into());
        let diff = compare(Some(&a), &b).unwrap();
        assert_eq!(diff.drops, 1);
        assert_eq!(diff.changes[0].events, ["price_drop", "promotion_changed"]);
        assert_eq!(diff.changes[0].drop_cents, Some(100));
        b.items[0].price_cents = Some(1999);
        let diff = compare(Some(&a), &b).unwrap();
        assert_eq!(diff.drops, 0);
        assert_eq!(diff.changes[0].events, ["promotion_changed"]);
        b.items[0].price_cents = Some(2000);
        assert_eq!(
            compare(Some(&a), &b).unwrap().changes[0].events[0],
            "price_increase"
        );
    }

    #[test]
    fn terms_availability_and_replacements_do_not_count_as_price_drops() {
        let a = snapshot();
        let mut b = snapshot();
        b.items[0].price_cents = Some(1);
        b.items[0].available = false;
        let diff = compare(Some(&a), &b).unwrap();
        assert_eq!(diff.changes[0].events, ["unavailable"]);
        assert_eq!(diff.drops, 0);
        assert_eq!(
            compare(Some(&b), &a).unwrap().changes[0].events,
            ["available_again"]
        );
        b.items[0].available = true;
        b.items[0].unit = "per cruise".into();
        assert_eq!(
            compare(Some(&a), &b).unwrap().changes[0].events,
            ["terms_changed"]
        );
        b.items[0].product_id = Some(999);
        let diff = compare(Some(&a), &b).unwrap();
        assert_eq!(diff.drops, 0);
        assert_eq!(diff.no_longer_listed, 1);
        assert_eq!(diff.changes[0].events, ["new_listing"]);
    }

    #[test]
    fn no_comparisons_across_trips_occupancies_bad_timestamps_or_empty_data() {
        let a = snapshot();
        let mut b = snapshot();
        b.guests = Some(2);
        assert!(compare(Some(&a), &b).is_err());
        b.guests = None;
        b.sailing_id = 999;
        assert!(compare(Some(&a), &b).is_err());
        b.sailing_id = a.sailing_id;
        b.collected_at = "2020-01-01 02:00:00".into();
        assert!(compare(Some(&a), &b).is_err());
        b.collected_at = "2099-01-01T00:00:00Z".into();
        assert!(compare(Some(&a), &b).is_err());
        b.collected_at = a.collected_at.clone();
        b.items.clear();
        assert!(compare(None, &b).is_err());
    }

    #[test]
    fn duplicate_or_different_excursions_do_not_trigger_alerts() {
        let mut before = snapshot();
        let q = &mut before.items[0];
        q.kind = Kind::Excursion;
        q.product_id = None;
        q.port = Some("Port One".into());
        q.day = Some(2);
        let mut after = snapshot();
        after.items = before.items.clone();
        after.items[0].price_cents = Some(800);
        assert_eq!(compare(Some(&before), &after).unwrap().drops, 1);
        after.items[0].day = Some(4);
        assert_eq!(compare(Some(&before), &after).unwrap().drops, 0);
        after.items[0].day = Some(2);
        after.items.push(after.items[0].clone());
        let diff = compare(Some(&before), &after).unwrap();
        assert_eq!(diff.drops, 0);
        assert_eq!(diff.ambiguous_items, 2);
        assert_eq!(diff.tracked, 0);
        let resolved = compare(Some(&after), &before).unwrap();
        assert_eq!(resolved.tracked, 0);
        assert_eq!(resolved.ambiguous_items, 1);
        assert!(resolved.changes.is_empty());
    }

    #[test]
    fn only_the_total_changed_or_an_item_went_missing() {
        let mut a = snapshot();
        let mut b = snapshot();
        a.items[0].cruise_total_cents = Some(5000);
        b.items[0].cruise_total_cents = Some(4800);
        let mut missing = a.items[0].clone();
        missing.product_id = Some(22);
        a.items.push(missing);
        let diff = compare(Some(&a), &b).unwrap();
        assert_eq!(diff.changes[0].events, ["total_changed"]);
        assert_eq!(diff.changes[0].previous_cruise_total_cents, Some(5000));
        assert_eq!(diff.no_longer_listed, 1);
        assert_eq!(diff.drops, 0);
    }
}
