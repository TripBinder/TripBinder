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

#[cfg(feature = "osrm")]
#[test]
fn osrm_matrix_preserves_destination_order_and_unreachable_cells() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };
    use tripbinder::{
        journey::{Coordinates, Mode},
        sources::{MatrixRequest, RoutingSource, TravelMetric},
    };
    use tripbinder_providers::osrm::Osrm;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let request = String::from_utf8(request).unwrap();
        assert!(request.starts_with("GET /table/v1/driving/"));
        assert!(request.contains("0,0;1,1;2,2"));
        assert!(request.contains("destinations=1%3B2"));
        let body = r#"{"code":"Ok","durations":[[15.2,null]],"distances":[[38.7,null]]}"#;
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    });
    let provider = Osrm::new(
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap(),
        &format!("http://{address}"),
        10,
    )
    .unwrap();
    let point = |n| Coordinates {
        latitude: n,
        longitude: n,
    };
    let request = MatrixRequest {
        origins: vec![point(0.0)],
        destinations: vec![point(1.0), point(2.0)],
        mode: Mode::Drive,
        departure: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let matrix = runtime.block_on(provider.matrix(&request)).unwrap();
    assert_eq!(
        matrix,
        vec![vec![
            Some(TravelMetric {
                seconds: 15,
                meters: 39
            }),
            None
        ]]
    );
    server.join().unwrap();
}
