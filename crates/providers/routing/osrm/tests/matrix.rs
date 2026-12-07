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
    use tripbinder_osrm::Osrm;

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
