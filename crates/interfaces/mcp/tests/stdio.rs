use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

use serde_json::{json, Value};

#[test]
fn mcp_client_can_create_edit_and_check_a_trip() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tripbinder-mcp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());

    let mut exchange = |request: Value| -> Value {
        writeln!(input, "{request}").unwrap();
        input.flush().unwrap();
        if request.get("id").is_none() {
            return Value::Null;
        }
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0);
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], request["id"]);
        response
    };

    let initialized = exchange(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test-client","version":"1"}
        }}),
    );
    assert_eq!(initialized["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(
        initialized["result"]["serverInfo"]["name"],
        "tripbinder-mcp"
    );
    exchange(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));

    let listed = exchange(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 8);
    assert!(tools.iter().any(|tool| tool["name"] == "trip_put_booking"));

    let mut call = |id, name: &str, arguments| {
        exchange(json!({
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

    drop(input);
    assert!(child.wait().unwrap().success());
}
