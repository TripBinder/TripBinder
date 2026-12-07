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
        let mut child = Command::new(env!("CARGO_BIN_EXE_tripbinder-mcp"))
            .arg("--trip-root")
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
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
#[ignore = "requires Typst on PATH"]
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
