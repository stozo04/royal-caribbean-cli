//! Synthetic public schema examples for offline tests.
use crate::{compare::Snapshot, prices::Sailing};
use serde_json::{Value, json};

pub fn sailing() -> Sailing {
    serde_json::from_value(json!({
        "sailing_id":42,"ship":"Test of the Seas","cruise_line":"royal","sail_date":"2099-02-03",
        "nights":5,"departure_port":"Example","itinerary":"Sample route","guests":2,
        "collected_at":"2026-01-11T10:00:00Z","days":[{"day":2,"port":"Sample Port"}],
        "prices":{"interior":{"price":123.45,"taxes_fees":20,"reading":{"lowest_tracked":117,"highest_tracked":200}},
        "suite":{"price":null,"taxes_fees":null,"reading":null}}
    })).unwrap()
}

pub fn addons() -> Value {
    json!({
        "sailing_id":42,"nights":5,"collected_at":"2026-01-11 09:41:23",
        "packages":[
            {"product_id":1,"kind":"beverage","title":"Drinks","price":54.05,"sold":"per guest, per day",
             "for_the_cruise":270.25,"price_on_board":70,"promotion":"Second guest 50% off  ","sold_out":false},
            {"product_id":2,"kind":"internet","title":"Wi-Fi","price":19.99,"sold":"per device, per night",
             "for_the_cruise":99.95,"price_on_board":19.99,"promotion":" ","sold_out":false}
        ],
        "cruise_line_excursions":[{"day":2,"excursions":55,"cheapest":[
            {"title":"A tour","price":40.50,"price_on_board":45.99,"sold_out":false},
            {"title":"Sold out","price":42.5,"price_on_board":50,"sold_out":true}
        ]}],
        "other":[{"category":"Spa","items":11,"lowest_price":17.75}]
    })
}

pub fn snapshot() -> Snapshot {
    Snapshot::new(
        &sailing(),
        None,
        "2026-01-11T10:00:00Z".into(),
        "2026-01-11 09:41:23".into(),
        serde_json::from_value(json!([{"kind":"internet","product_id":1,"title":"Wi-Fi",
            "unit":"per device, per night","price_cents":1999,"available":true}]))
        .unwrap(),
    )
}
