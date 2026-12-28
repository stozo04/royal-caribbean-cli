use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

use crate::{
    calendar::sailing_url,
    cli::{Cabin, Since, parse_date},
    client::{Client, Tool},
    error::{Error, Result},
    prices::{Kind, Quote, Sailing, Usd, clean},
};

#[derive(Debug, Deserialize)]
struct History {
    sailing_id: u32,
    cruise_line: String,
    ship: String,
    sail_date: String,
    guests: u8,
    history: BTreeMap<String, Series>,
}

#[derive(Debug, Deserialize)]
struct Series {
    days: Vec<DailyLow>,
}

#[derive(Debug, Deserialize)]
struct DailyLow {
    date: String,
    lowest_price: Usd,
}

#[derive(Debug, Serialize)]
pub struct Low {
    pub date: String,
    pub lowest_price_cents: u64,
}

#[derive(Debug, Serialize)]
pub struct CabinPrice {
    #[serde(flatten)]
    pub quote: Quote,
    pub taxes_fees_cents: Option<u64>,
    pub lowest_tracked_cents: Option<u64>,
    pub highest_tracked_cents: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<Vec<Low>>,
}

pub fn prices(
    client: &mut Client,
    sailing: &Sailing,
    cabin: Option<Cabin>,
    days: Option<u16>,
) -> Result<Vec<CabinPrice>> {
    let mut history = if let Some(days) = days {
        let mut args = json!({"sailing_id":sailing.sailing_id,"guests":sailing.guests,"days":days});
        if let Some(cabin) = cabin {
            args["cabin"] = json!(cabin);
        }
        let data: History = client.read(Tool::FareHistory, args)?;
        if data.sailing_id != sailing.sailing_id
            || data.guests != sailing.guests
            || data.cruise_line != "royal"
            || data.sail_date != sailing.sail_date
            || data.ship != sailing.ship
        {
            return Err(Error::source(
                "Fare history did not match the requested sailing or occupancy.",
            ));
        }
        data.history
    } else {
        BTreeMap::new()
    };

    let mut rows = Vec::new();
    for (name, fare) in &sailing.prices {
        if cabin.is_some_and(|c| c.key() != name) {
            continue;
        }
        let mut lows = Vec::new();
        if let Some(series) = history.remove(name) {
            for d in series.days {
                if parse_date(&d.date).is_none() {
                    return Err(Error::format());
                }
                lows.push(Low {
                    date: d.date,
                    lowest_price_cents: d.lowest_price.0,
                });
            }
        }
        let quote = Quote {
            kind: Kind::Fare,
            title: clean(name),
            price_cents: fare.price.map(|v| v.0),
            unit: "per person, whole cruise".to_owned(),
            available: fare.price.is_some(),
            product_id: None,
            day: None,
            port: None,
            cruise_total_cents: None,
            onboard_cents: None,
            promotion: None,
        };
        rows.push(CabinPrice {
            quote,
            taxes_fees_cents: fare.taxes_fees.map(|v| v.0),
            lowest_tracked_cents: fare
                .reading
                .as_ref()
                .and_then(|r| r.lowest_tracked)
                .map(|v| v.0),
            highest_tracked_cents: fare
                .reading
                .as_ref()
                .and_then(|r| r.highest_tracked)
                .map(|v| v.0),
            history: days.map(|_| lows),
        });
    }
    Ok(rows)
}

#[derive(Debug, Deserialize)]
struct Drops {
    cabin: String,
    guests: u8,
    since: String,
    compared: Comparison,
    total: usize,
    drops: Vec<DropRow>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub today: String,
    pub before: String,
}

#[derive(Debug, Deserialize)]
struct DropRow {
    sailing_id: u32,
    cruise_line: String,
    ship: String,
    sail_date: String,
    itinerary: String,
    nights: u16,
    departure_port: String,
    was: Usd,
    now: Usd,
}

#[derive(Debug, Serialize)]
pub struct Drop {
    pub sailing_id: u32,
    pub url: String,
    pub ship: String,
    pub sail_date: String,
    pub itinerary: String,
    pub nights: u16,
    pub departure_port: String,
    pub previous_cents: u64,
    pub price_cents: u64,
    pub drop_cents: u64,
}

#[derive(Debug, Serialize)]
pub struct DropReport {
    pub compared: Comparison,
    pub total: usize,
    pub items: Vec<Drop>,
}

pub fn drops(
    client: &mut Client,
    cabin: Cabin,
    guests: u8,
    since: Since,
    limit: u8,
) -> Result<DropReport> {
    let data: Drops = client.read(
        Tool::FareDrops,
        json!({
            "cruise_lines":["royal"],"cabin":cabin,"guests":guests,"since":since,"limit":limit
        }),
    )?;
    if data.cabin != cabin.key()
        || data.guests != guests
        || json!(since) != data.since
        || data.drops.len() > limit as usize
    {
        return Err(Error::format());
    }
    let mut items = Vec::new();
    for r in data.drops {
        if r.cruise_line != "royal"
            || r.sailing_id == 0
            || r.now.0 >= r.was.0
            || parse_date(&r.sail_date).is_none()
        {
            return Err(Error::format());
        }
        items.push(Drop {
            sailing_id: r.sailing_id,
            url: sailing_url(r.sailing_id),
            ship: clean(&r.ship),
            sail_date: r.sail_date,
            itinerary: clean(&r.itinerary),
            nights: r.nights,
            departure_port: clean(&r.departure_port),
            previous_cents: r.was.0,
            price_cents: r.now.0,
            drop_cents: r.was.0 - r.now.0,
        });
    }
    Ok(DropReport {
        compared: data.compared,
        total: data.total,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::sailing;

    #[test]
    fn taxes_are_included_and_null_is_never_a_zero_fare() {
        let mut client = Client::with_network(crate::network::Network::test_policy());
        let trip = sailing();
        let all = prices(&mut client, &trip, None, None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].quote.price_cents, Some(12345));
        assert_eq!(all[0].taxes_fees_cents, Some(2000));
        assert_eq!(all[0].lowest_tracked_cents, Some(11700));
        assert_eq!(all[1].quote.price_cents, None);
        assert!(!all[1].quote.available);
        assert_eq!(
            prices(&mut client, &trip, Some(Cabin::Suite), None)
                .unwrap()
                .len(),
            1
        );
        for cabin in [
            Cabin::Balcony,
            Cabin::Suite,
            Cabin::Interior,
            Cabin::OceanView,
        ] {
            assert_eq!(json!(cabin), cabin.key());
        }
    }
}
