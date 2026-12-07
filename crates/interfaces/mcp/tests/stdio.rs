use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Client {
    fn open(root: &Path) -> Self {
        Self::open_with(root, |_| {})
    }

    fn open_with(root: &Path, configure: impl FnOnce(&mut Command)) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tripbinder-mcp"));
        command
            .arg("--trip-root")
            .arg(root)
            .env_remove("TRIPBINDER_GOOGLE_ROUTES_API_KEY")
            .env_remove("TRIPBINDER_OSRM_URL")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        configure(&mut command);
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            input,
            output,
        };
        let initialized = client.exchange(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test-client","version":"1"}
        }}));
        assert_eq!(initialized["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(
            initialized["result"]["serverInfo"]["name"],
            "tripbinder-mcp"
        );
        client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        client
    }

    fn send(&mut self, request: Value) {
        writeln!(self.input, "{request}").unwrap();
        self.input.flush().unwrap();
    }

    fn receive(&mut self, id: &Value) -> Value {
        let mut line = String::new();
        assert_ne!(self.output.read_line(&mut line).unwrap(), 0);
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], *id);
        response
    }

    fn exchange(&mut self, request: Value) -> Value {
        let id = request["id"].clone();
        self.send(request);
        self.receive(&id)
    }

    fn call(&mut self, id: u32, name: &str, arguments: Value) -> Value {
        self.exchange(tool_call(id, name, arguments))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn tool_call(id: u32, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}})
}

fn success(response: &Value) -> &Value {
    assert_eq!(response["result"]["isError"], false, "{response}");
    &response["result"]["structuredContent"]
}

#[test]
fn mcp_client_can_create_edit_and_check_a_trip() {
    let root = tempfile::tempdir().unwrap();
    let mut client = Client::open(root.path());
    let listed = client.exchange(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "trip_put_booking"));

    let mut call = |id, name: &str, arguments| {
        client.exchange(json!({
            "jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}
        }))
    };
    let created = call(
        3,
        "trip_create",
        json!({"name":"京都","start":"2027-04-10","end":"2027-04-12"}),
    );
    let trip = &created["result"]["structuredContent"]["trip"];
    assert_eq!(trip["name"], "京都");
    let updated = call(
        4,
        "trip_put_stay",
        json!({
            "trip":trip,"id":"hotel","stay":{"place":{"name":"Kyoto hotel"},"check_in":"2027-04-10","check_out":"2027-04-12","rooms":1}
        }),
    );
    let trip = &updated["result"]["structuredContent"]["trip"];
    assert_eq!(trip["stays"]["hotel"]["rooms"], 1);

    let updated = call(
        5,
        "trip_put_day",
        json!({
            "trip":trip,"date":"2027-04-10","day":{"events":[],"overnight":{"kind":"stay","stay_id":"hotel"}}
        }),
    );
    let trip = &updated["result"]["structuredContent"]["trip"];
    assert_eq!(trip["days"]["2027-04-10"]["overnight"]["stay_id"], "hotel");

    let booked = call(
        6,
        "trip_put_booking",
        json!({
            "trip":trip,"id":"confirmation","targets":[{"kind":"stay","id":"hotel"}],"status":"booked"
        }),
    );
    let trip = &booked["result"]["structuredContent"]["trip"];
    let checklist = call(7, "trip_booking_checklist", json!({"trip":trip}));
    assert_eq!(
        checklist["result"]["structuredContent"]["checklist"][0]["status"],
        "booked"
    );
    let validation = call(8, "trip_validate", json!({"trip":trip}));
    assert!(validation["result"]["structuredContent"]["issues"].is_array());

    let link = call(
        9,
        "trip_search_link",
        json!({
            "provider":"airbnb","request":{"destination":"Kyoto","check_in":"2027-04-10",
            "check_out":"2027-04-12","rooms":[{"adults":2,"children_ages":[]}]}
        }),
    );
    assert!(link["result"]["structuredContent"]["url"]
        .as_str()
        .unwrap()
        .contains("www.airbnb.com/s/Kyoto"));

    let invalid = call(
        10,
        "trip_put_day",
        json!({"trip":trip,"date":"2027-04-20","day":{"events":[]}}),
    );
    assert!(invalid.get("error").is_some() || invalid["result"]["isError"] == true);
}

#[test]
fn file_tools_advertise_nested_schemas_and_save_across_clients() {
    let root = tempfile::tempdir().unwrap();
    let mut first = Client::open(root.path());
    let tools = first.exchange(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}));
    let tools = tools["result"]["tools"].as_array().unwrap();
    let tool_schema =
        |name: &str| &tools.iter().find(|tool| tool["name"] == name).unwrap()["inputSchema"];

    for tool in ["trip_put_booking", "trip_file_put_booking"] {
        let schema = tool_schema(tool);
        let notes = &schema["$defs"]["BookingConfirmation"]["properties"]["notes"];
        assert_eq!(notes["type"], "array", "{schema}");
        assert_eq!(notes["items"]["type"], "string");
        assert_eq!(notes["default"], json!([]));
    }
    let day_schema = tool_schema("trip_file_put_day");
    assert!(
        day_schema["$defs"]["EventKind"]["oneOf"].is_array(),
        "{day_schema}"
    );
    let link_schema = tool_schema("trip_search_link");
    assert!(link_schema.to_string().contains("children_ages"));

    let created = first.call(
        3,
        "trip_file_create",
        json!({
            "path":"kyoto.json","name":"Kyoto","start":"2027-04-10","end":"2027-04-12"
        }),
    );
    let version = success(&created)["version"].as_str().unwrap();
    let duplicate = first.call(
        4,
        "trip_file_create",
        json!({
            "path":"kyoto.json","name":"Duplicate","start":"2027-04-10","end":"2027-04-12"
        }),
    );
    assert_eq!(
        duplicate["result"]["structuredContent"]["code"],
        "already_exists"
    );
    let invalid_path = first.call(5, "trip_file_get", json!({"path":"../kyoto.json"}));
    assert_eq!(
        invalid_path["result"]["structuredContent"]["code"],
        "invalid_path"
    );

    let mut second = Client::open(root.path());
    for (client, id, name) in [(&mut first, 6, "first"), (&mut second, 7, "second")] {
        client.send(tool_call(
            id,
            "trip_file_put_stay",
            json!({
                "path":"kyoto.json","id":name,"stay":{
                    "place":{"name":name},"check_in":"2027-04-10","check_out":"2027-04-12","rooms":1
                }
            }),
        ));
    }
    success(&first.receive(&json!(6)));
    success(&second.receive(&json!(7)));
    drop(first);
    drop(second);

    let mut restarted = Client::open(root.path());
    let read = restarted.call(8, "trip_file_get", json!({"path":"kyoto.json"}));
    assert_eq!(
        success(&read)["trip"]["stays"].as_object().unwrap().len(),
        2
    );
    let stale = restarted.call(
        9,
        "trip_file_put_day",
        json!({
            "path":"kyoto.json","expected_version":version,"date":"2027-04-10","day":{"events":[]}
        }),
    );
    assert_eq!(
        stale["result"]["structuredContent"]["code"],
        "version_conflict"
    );

    let booking = |id, confirmation| {
        json!({
            "path":"kyoto.json","id":id,"status":"booked","targets":[{"kind":"stay","id":id}],
            "confirmation":confirmation,
        })
    };
    success(&restarted.call(
        10,
        "trip_file_put_booking",
        booking("first", json!({"notes":["Confirmed"]})),
    ));
    success(&restarted.call(11, "trip_file_put_booking", booking("second", json!({}))));
    let file = root.path().join("kyoto.json");
    let before = fs::read(&file).unwrap();
    let invalid = restarted.call(
        12,
        "trip_file_put_booking",
        booking("first", json!({"notes":"Confirmed"})),
    );
    assert!(invalid.get("error").is_some() || invalid["result"]["isError"] == true);
    assert_eq!(fs::read(&file).unwrap(), before);
    let saved: Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(
        saved["bookings"]["first"]["confirmation"]["notes"],
        json!(["Confirmed"])
    );
    assert_eq!(
        saved["bookings"]["second"]["confirmation"]["notes"],
        json!([])
    );
    assert!(root.path().join("kyoto.json.lock").is_file());
}

#[test]
fn file_tool_exports_a_pdf_without_overwriting() {
    let root = tempfile::tempdir().unwrap();
    let mut client = Client::open(root.path());
    success(&client.call(
        2,
        "trip_file_create",
        json!({
            "path":"kyoto.json","name":"Kyoto","start":"2027-04-10","end":"2027-04-12"
        }),
    ));
    let output = root.path().join("kyoto.pdf");
    let args = json!({"path":"kyoto.json","output":"kyoto.pdf"});
    success(&client.call(3, "trip_file_export_pdf", args.clone()));
    let pdf = fs::read(&output).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    let duplicate = client.call(4, "trip_file_export_pdf", args);
    assert_eq!(
        duplicate["result"]["structuredContent"]["code"],
        "already_exists"
    );
    assert_eq!(fs::read(output).unwrap(), pdf);
}

#[test]
fn books_drive_transit_and_attraction_permit_targets_from_existing_events() {
    let root = tempfile::tempdir().unwrap();
    let mut client = Client::open(root.path());
    let path = "redwoods.json";
    success(&client.call(
        2,
        "trip_file_create",
        json!({
            "path":path,"name":"Redwoods","start":"2027-05-03","end":"2027-05-04"
        }),
    ));
    let leg = |id, mode, booking_url| {
        json!({
            "id":id,"kind":{"kind":"route","details":{
                "mode":mode,"origin":{"name":"Origin"},"destination":{"name":"Destination"},
                "passengers":2,"booking_url":booking_url
            }},"timing":{"status":"unscheduled"}
        })
    };
    let permit = json!({
        "id":"fern-canyon","kind":{"kind":"attraction","details":{
            "place":{"name":"Fern Canyon","url":"https://example.com/permit"}
        }},
        "timing":{"status":"unscheduled"},
        "estimated_cost":{"minor_units":1200,"currency":"USD"}
    });
    let events = [
        leg("rental", "drive", None),
        leg("shuttle", "transit", Some("https://example.com/shuttle")),
        leg("walk", "walk", None),
        permit,
    ];
    success(&client.call(
        3,
        "trip_file_put_day",
        json!({"path":path,"date":"2027-05-03","day":{"events":events}}),
    ));
    let checklist = client.call(4, "trip_file_booking_checklist", json!({"path":path}));
    assert_eq!(
        success(&checklist)["checklist"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        success(&checklist)["checklist"][0]["items"][0]["target"]["id"],
        "shuttle"
    );
    assert_eq!(success(&checklist)["checklist"][0]["status"], "to_book");

    success(&client.call(
        5,
        "trip_file_put_booking",
        json!({
            "path":path,"id":"ground","status":"booked","targets":[
                {"kind":"transport","id":"rental"},{"kind":"transport","id":"shuttle"}
            ]
        }),
    ));
    success(&client.call(6, "trip_file_put_booking", json!({
        "path":path,"id":"permit","status":"booked","targets":[{"kind":"attraction_permit","id":"fern-canyon"}],
        "confirmation":{"notes":["Bring pass"],"paid":{"minor_units":1000,"currency":"USD"}}
    })));

    let read = client.call(7, "trip_file_get", json!({"path":path}));
    assert_eq!(
        success(&read)["trip"]["bookings"]["permit"]["confirmation"]["notes"],
        json!(["Bring pass"])
    );
    let checklist = client.call(8, "trip_file_booking_checklist", json!({"path":path}));
    let entries = success(&checklist)["checklist"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let permit = entries
        .iter()
        .find(|entry| entry["booking_id"] == "permit")
        .unwrap();
    assert_eq!(permit["items"][0]["details"]["name"], "Fern Canyon");
    assert_eq!(permit["items"][0]["details"]["date"], "2027-05-03");
    assert_eq!(permit["status"], "booked");
    let totals = client.call(9, "trip_file_estimated_totals", json!({"path":path}));
    assert_eq!(success(&totals)["minor_units_by_currency"]["USD"], "1000");
    success(&client.call(
        10,
        "trip_file_export_pdf",
        json!({"path":path,"output":"redwoods.pdf","checklist_only":true}),
    ));
    assert!(fs::read(root.path().join("redwoods.pdf"))
        .unwrap()
        .starts_with(b"%PDF-"));

    success(&client.call(
        11,
        "trip_file_put_day",
        json!({"path":path,"date":"2027-05-03","day":{"events":&events[..3]}}),
    ));
    success(&client.call(
        12,
        "trip_file_put_day",
        json!({"path":path,"date":"2027-05-04","day":{"events":[&events[3]]}}),
    ));
    let checklist = client.call(13, "trip_file_booking_checklist", json!({"path":path}));
    let entries = success(&checklist)["checklist"].as_array().unwrap();
    let permit = entries
        .iter()
        .find(|entry| entry["booking_id"] == "permit")
        .unwrap();
    assert_eq!(permit["status"], "needs_review");
}

fn drive_request(provider: &str) -> Value {
    json!({"provider":provider,"request":{
        "mode":"drive","origin":{"latitude":40.0,"longitude":-124.0},
        "destination":{"latitude":40.1,"longitude":-124.1},
        "waypoints":[],"alternatives":false
    }})
}

#[test]
fn route_tool_reports_missing_provider_configuration() {
    let root = tempfile::tempdir().unwrap();
    let mut client = Client::open(root.path());
    for (id, name) in [(2, "google_maps"), (3, "osrm")] {
        let response = client.call(id, "trip_query_route", drive_request(name));
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(
            response["result"]["structuredContent"]["code"],
            "provider_not_configured"
        );
    }
}

#[test]
#[ignore = "requires a loopback listener"]
fn osrm_route_is_saved_exactly_and_a_break_does_not_override_it() {
    use std::{net::TcpListener, thread, time::Duration};
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        for duration in [600, 600, 720] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = String::new();
            BufReader::new(&stream).read_line(&mut request).unwrap();
            assert!(request.starts_with("GET /route/v1/driving/"), "{request}");
            let body = json!({"code":"Ok","routes":[{"legs":[{"duration":duration,"distance":12000}],"geometry":{"coordinates":[[-124,40],[-124.1,40.1]]}}]}).to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let mut client = Client::open_with(root.path(), |command| {
        command
            .env("TRIPBINDER_OSRM_URL", endpoint)
            .env("NO_PROXY", "127.0.0.1");
    });
    let response = client.call(2, "trip_query_route", drive_request("osrm"));
    let routes = success(&response);
    assert_eq!(routes["routes"][0]["legs"][0]["seconds"], 600);
    assert_eq!(routes["routes"][0]["legs"][0]["meters"], 12000);
    assert_eq!(routes["traffic_aware"], false);
    success(&client.call(
        3,
        "trip_file_create",
        json!({
            "path":"redwoods.json","name":"Redwoods","start":"2027-05-03","end":"2027-05-04"
        }),
    ));
    let route_args = |start: &str| {
        json!({
            "path":"redwoods.json","id":"scenic-drive","provider":"osrm","mode":"drive","start":start,
            "origin":{"name":"Origin","coordinates":{"latitude":40.0,"longitude":-124.0}},
            "destination":{"name":"Destination","coordinates":{"latitude":40.1,"longitude":-124.1}}
        })
    };
    let route = client.call(
        4,
        "trip_file_put_calculated_route",
        route_args("2027-05-03T09:00:00-07:00"),
    );
    assert_eq!(success(&route)["duration_seconds"], 600);
    assert_eq!(
        success(&route)["timing"]["end"],
        "2027-05-03T09:10:00-07:00"
    );

    let get_args = json!({"path":"redwoods.json"});
    let read = client.call(5, "trip_file_get", get_args.clone());
    let mut day = success(&read)["trip"]["days"]["2027-05-03"].clone();
    day["events"].as_array_mut().unwrap().push(json!({
        "id":"stretch","kind":{"kind":"rest"},
        "timing":{"status":"scheduled","start":"2027-05-03T09:10:00-07:00","end":"2027-05-03T09:30:00-07:00"}
    }));
    let edit = |day| json!({"path":"redwoods.json","date":"2027-05-03","day":day});
    success(&client.call(6, "trip_file_put_day", edit(day.clone())));
    let checked = client.call(7, "trip_file_validate", get_args.clone());
    assert_eq!(
        success(&checked)["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|issue| issue["severity"] == "error")
            .count(),
        0
    );

    let file = root.path().join("redwoods.json");
    let saved = fs::read(&file).unwrap();
    day["events"][0]["timing"]["end"] = json!("2027-05-03T09:45:00-07:00");
    let denied = client.call(8, "trip_file_put_day", edit(day.clone()));
    assert_eq!(denied["result"]["isError"], true);
    day["events"][0]["timing"]["end"] = json!("2027-05-03T09:10:00-07:00");
    day["events"][0]["kind"]["details"]["estimated_seconds"] = json!(601);
    let denied = client.call(9, "trip_file_put_day", edit(day));
    assert_eq!(denied["result"]["isError"], true);
    assert_eq!(fs::read(&file).unwrap(), saved);

    let refreshed = client.call(
        10,
        "trip_file_put_calculated_route",
        route_args("2027-05-03T10:00:00-07:00"),
    );
    assert_eq!(success(&refreshed)["duration_seconds"], 720);
    assert_eq!(
        success(&refreshed)["timing"]["end"],
        "2027-05-03T10:12:00-07:00"
    );
    let read = client.call(11, "trip_file_get", get_args);
    assert_eq!(
        success(&read)["trip"]["days"]["2027-05-03"]["events"][1]["kind"]["kind"],
        "rest"
    );
    success(&client.call(
        12,
        "trip_file_export_pdf",
        json!({"path":"redwoods.json","output":"redwoods.pdf"}),
    ));
    assert!(fs::read(root.path().join("redwoods.pdf"))
        .unwrap()
        .starts_with(b"%PDF-"));
    server.join().unwrap();
}

#[test]
fn rejects_manually_scheduled_map_route_and_accepts_a_rest() {
    let root = tempfile::tempdir().unwrap();
    let mut client = Client::open(root.path());
    success(&client.call(
        2,
        "trip_file_create",
        json!({
            "path":"trip.json","name":"Trip","start":"2027-05-03","end":"2027-05-04"
        }),
    ));
    let mut event = json!({
        "id":"morning","kind":{"kind":"route","details":{
            "mode":"walk","origin":{"name":"Origin"},"destination":{"name":"Destination"},
            "passengers":1,"source":{"provider":"google-maps","external_id":""},"estimated_seconds":600
        }},
        "timing":{"status":"scheduled","start":"2027-05-03T09:00:00-07:00","end":"2027-05-03T09:10:00-07:00"}
    });
    let edit = |event| json!({"path":"trip.json","date":"2027-05-03","day":{"events":[event]}});
    let invalid = client.call(3, "trip_file_put_day", edit(event.clone()));
    assert_eq!(invalid["result"]["isError"], true);

    event["kind"] = json!({"kind":"rest"});
    success(&client.call(4, "trip_file_put_day", edit(event)));
    let read = client.call(5, "trip_file_get", json!({"path":"trip.json"}));
    assert_eq!(
        success(&read)["trip"]["days"]["2027-05-03"]["events"][0]["kind"]["kind"],
        "rest"
    );
}

#[test]
fn booking_link_comes_from_the_selected_source_and_cannot_be_overridden() {
    let root = tempfile::tempdir().unwrap();
    let mut client = Client::open(root.path());
    let path = "kyoto.json";
    success(&client.call(
        2,
        "trip_file_create",
        json!({
            "path":path,"name":"Kyoto","start":"2027-04-10","end":"2027-04-14"
        }),
    ));
    let stay = |check_out| {
        json!({
            "path":path,"id":"hotel","stay":{"place":{"name":"Kyoto & Inn","url":"https://example.com/manual"},
            "check_in":"2027-04-10","check_out":check_out,"rooms":1}
        })
    };
    success(&client.call(3, "trip_file_put_stay", stay("2027-04-12")));
    let mut booking = json!({
        "path":path,"id":"hotel-booking","targets":[{"kind":"stay","id":"hotel"}],
        "status":"to_book","booking_source":{"provider":"booking","rooms":[{"adults":2,"children_ages":[]}]}
    });
    success(&client.call(4, "trip_file_put_booking", booking.clone()));
    let checklist = client.call(5, "trip_file_booking_checklist", json!({"path":path}));
    let first = success(&checklist)["checklist"][0]["booking_link"].clone();
    assert_eq!(first["source"], "booking");
    let url = first["url"].as_str().unwrap();
    assert!(
        url.starts_with("https://www.booking.com/searchresults.html?"),
        "{url}"
    );
    assert!(
        url.contains("checkout=2027-04-12") && url.contains("group_adults=2"),
        "{url}"
    );

    let mut override_attempt = booking.clone();
    override_attempt["booking_url"] = json!("https://example.com/override");
    let overridden = client.call(6, "trip_file_put_booking", override_attempt);
    assert!(overridden.get("error").is_some() || overridden["result"]["isError"] == true);

    let mut other_source = booking.clone();
    other_source["booking_source"] = json!({"provider":"airbnb"});
    let changed_source = client.call(61, "trip_file_put_booking", other_source);
    assert_eq!(changed_source["result"]["isError"], true);

    booking.as_object_mut().unwrap().remove("booking_source");
    booking["status"] = json!("booked");
    success(&client.call(7, "trip_file_put_booking", booking.clone()));
    let checklist = client.call(8, "trip_file_booking_checklist", json!({"path":path}));
    assert_eq!(success(&checklist)["checklist"][0]["booking_link"], first);

    success(&client.call(9, "trip_file_put_stay", stay("2027-04-13")));
    let checklist = client.call(10, "trip_file_booking_checklist", json!({"path":path}));
    let item = &success(&checklist)["checklist"][0];
    assert_eq!(item["status"], "needs_review");
    assert!(item["booking_link"].is_null());
    booking["booking_source"] = json!({"provider":"airbnb"});
    success(&client.call(11, "trip_file_put_booking", booking));
    let checklist = client.call(12, "trip_file_booking_checklist", json!({"path":path}));
    let link = &success(&checklist)["checklist"][0]["booking_link"];
    assert_eq!(link["source"], "airbnb");
    assert!(link["url"]
        .as_str()
        .unwrap()
        .contains("checkout=2027-04-13"));
}
