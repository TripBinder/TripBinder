#[cfg(feature = "links")]
#[test]
fn booking_links_encode_unicode_dates_and_children() {
    use chrono::NaiveDate;
    use tripbinder::sources::{LodgingSearch, LodgingSearchLink, RoomGuests};
    use tripbinder_providers::links::{Airbnb, BookingCom};

    let request = LodgingSearch {
        destination: "京都 & Osaka".into(),
        center: None,
        check_in: NaiveDate::from_ymd_opt(2027, 4, 10).unwrap(),
        check_out: NaiveDate::from_ymd_opt(2027, 4, 12).unwrap(),
        rooms: vec![RoomGuests {
            adults: 2,
            children_ages: vec![7],
        }],
        currency: Some("JPY".into()),
        maximum_price: None,
        cursor: None,
    };
    let booking = url::Url::parse(&BookingCom.search_link(&request).unwrap()).unwrap();
    assert!(booking
        .query_pairs()
        .any(|(key, value)| key == "ss" && value == request.destination));
    assert!(booking
        .query_pairs()
        .any(|(key, value)| key == "age" && value == "7"));
    let airbnb = url::Url::parse(&Airbnb.search_link(&request).unwrap()).unwrap();
    assert!(airbnb.path().contains("%E4%BA%AC%E9%83%BD"));
    assert!(airbnb
        .query_pairs()
        .any(|(key, value)| key == "checkout" && value == "2027-04-12"));
}
