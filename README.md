# TripBinder

A Rust library for building travel itineraries, tracking a trip budget, and
preparing a booking checklist. The provider and PDF crates are optional.
The original `tripbinder::Trip` API is available for simple, single-day
activities. Full itineraries use `tripbinder::journey::Trip`.

## Example

```rust
use tripbinder::{Activity, Date, Trip};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let day = Date::new(2027, 4, 10)?;
    let mut trip = Trip::new(day, Date::new(2027, 4, 12)?, 25_000)?;

    trip.add(day, Activity {
        name: "Museum visit".into(),
        start: 10 * 60,
        end: 11 * 60 + 30,
        cost: 1_500,
    })?;

    for (date, activities) in trip.days() {
        for activity in activities {
            println!("{date}: {}", activity.name);
        }
    }

    assert_eq!(trip.budget_balance(), 23_500);
    assert!(trip.validate().is_empty());
    Ok(())
}
```

Times are local minutes from midnight. An activity can end at minute 1440
(midnight). Split overnight activities across two dates. Activities can
touch at their endpoints. Use a single currency and express all amounts in
integer minor units, such as cents. A negative balance indicates overspending.

`Trip::validate()` checks trip dates, activity times, overlaps, and whether
total cost fits in the supported range. It returns structured issues with
dates and activity positions where applicable. An empty list means the
itinerary passed validation.

Run `cargo test` to check the library and the example.

## Full itinerary

```rust
use chrono::{DateTime, NaiveDate};
use tripbinder::journey::{
    BookingConfirmation, BookingStatus, BookingTarget, Event, EventKind, Id,
    Mode, Overnight, Place, RouteLeg, Timing, Trip,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let departure = NaiveDate::from_ymd_opt(2027, 4, 10).unwrap();
    let arrival = departure.succ_opt().unwrap();
    let mut trip = Trip::new("京都旅行".into(), departure, arrival);
    let flight = Id("outbound".into());
    let airport = |name: &str| Place {
        name: name.into(), coordinates: None, url: None, source: None,
    };

    let day = trip.days.entry(departure).or_default();
    day.overnight = Some(Overnight::InTransit);
    day.events.push(Event {
        id: flight.clone(),
        timing: Timing::Scheduled {
            start: DateTime::parse_from_rfc3339("2027-04-10T22:00:00-07:00")?,
            end: DateTime::parse_from_rfc3339("2027-04-11T23:00:00+09:00")?,
        },
        kind: EventKind::Route(RouteLeg {
            mode: Mode::Flight,
            origin: airport("SFO"),
            destination: airport("KIX"),
            service_number: Some("EX42".into()),
            source: None,
            estimated_seconds: None,
            distance_meters: None,
            geometry: None,
            booking_url: None,
            passengers: 1,
            minimum_connection_minutes: None,
        }),
        notes: None,
        estimated_cost: None,
    });

    assert_eq!(trip.booking_checklist()[0].status, BookingStatus::ToBook);
    trip.set_booking(
        Id("outbound ticket".into()),
        [BookingTarget::Transport(flight)].into_iter().collect(),
        BookingStatus::Booked,
        BookingConfirmation {
            confirmation_number: Some("EXAMPLE".into()),
            ..BookingConfirmation::default()
        },
    )?;
    assert!(trip.validate().is_empty());

    let restored = Trip::from_json(&trip.to_json()?)?;
    assert_eq!(restored.booking_checklist()[0].status, BookingStatus::Booked);
    Ok(())
}
```

Use stable IDs for events, stays and bookings. Each day contains events and
may reference a lodging stay or mark that night as in transit or at home.
A scheduled event stores both endpoint local times with their UTC offsets.
Set them using the offsets that apply at those dates. Overlap checks use
instants across all days. Set an incoming train or flight's minimum
connection time when known. Empty days and undated times can be kept as
drafts. Run `validate()` for structured errors and planning reminders.

The checklist includes every stay and every train or flight. Group several
legs by passing multiple targets to `set_booking`. Changed or removed
targets are flagged for review and the original booking details remain
available through `Booking::recorded_items()`. Check-in is inclusive and
checkout is exclusive. Costs use minor units and are grouped by currency
with no conversion.

For attachments, construct a `BookingImage` from PNG or JPEG bytes and
call `Trip::add_booking_image`. The JSON contains image bytes in Base64.
Load a saved file through `Trip::from_json` to check its schema version and
validate image data. API credentials and provider clients are supplied by
the application outside the saved itinerary.

## Optional providers

Add the provider crates your application needs. They are grouped by function
under `crates/providers`. Each has its own Cargo manifest.

| Function | Crate | Capability |
| --- | --- | --- |
| Lodging | `tripbinder-booking`, `tripbinder-airbnb` | Booking.com and Airbnb search links. |
| Scheduled transport | `tripbinder-google-flights`, `tripbinder-deutsche-bahn` | Flight and train search links. |
| Routing | `tripbinder-google-maps` | Google Maps directions links by default. Enable `routes` for directions and matrices using the Google Routes API. |
| Routing | `tripbinder-osrm` | OpenStreetMap-based driving directions and matrices. Provide your OSRM base URL and matrix limit. |
| Places | `tripbinder-overpass` | OpenStreetMap restaurant and attraction searches and details. Provide an Overpass interpreter endpoint. |
| Places | `tripbinder-wikidata` | Enrich an attraction using its Wikidata ID and a language code. |
| Places | `tripbinder-google-places` | Restaurant and attraction searches and details using Google Places API (New). |

For an application next to a checkout named `tripbinder`, add dependencies like:

```toml
[dependencies]
tripbinder = { path = "../tripbinder" }
tripbinder-airbnb = { path = "../tripbinder/crates/providers/lodging/airbnb" }
tripbinder-google-maps = { path = "../tripbinder/crates/providers/routing/google-maps", features = ["routes"] }
```

Provider types are available at each crate root, for example
`tripbinder_airbnb::Airbnb` or `tripbinder_google_maps::GoogleRoutes`.
Google Routes and Google Places require an API key and billing. With the
`routes` feature disabled, the Google Maps links work without an API key.

Existing applications can keep using `tripbinder-providers` with its
original features and import paths. That crate re-exports the standalone
implementations.

The async adapters use a caller-configured `reqwest::Client`. Use a client
timeout and a descriptive user agent when calling public infrastructure.
OpenStreetMap-based results come from © OpenStreetMap contributors. The
`sources` module defines contracts for live lodging offers and scheduled
transport search. The bundled Booking.com, Airbnb, Google Flights and
Deutsche Bahn adapters generate links without partner access.

## Nix

The flake provides `tripbinder-tui` and `tripbinder-mcp` on x86-64 Linux,
ARM64 Linux and Apple Silicon macOS. The default package includes both programs.
The default app starts the TUI.

```sh
nix run github:TripBinder/TripBinder -- --demo
nix run github:TripBinder/TripBinder#tripbinder-tui -- path/to/trip.json
nix profile install github:TripBinder/TripBinder
```

For an MCP client that launches a local stdio process, use this configuration:

```json
{
  "mcpServers": {
    "tripbinder": {
      "command": "nix",
      "args": ["run", "github:TripBinder/TripBinder#tripbinder-mcp"]
    }
  }
}
```

From a checkout, use `nix build` to build both binaries, `nix flake check`
to build and test the interfaces, and `nix develop` for Rust tooling and
Typst with Chinese fonts. Pin a Git tag or commit in GitHub flake URLs when
you need a specific release, for example
`github:TripBinder/TripBinder/<commit>#tripbinder-mcp`.

## Interfaces

Use the root `tripbinder` crate for the native Rust API. Protocol adapters
live in `crates/interfaces` and depend on the core library.

### MCP

Build the stdio server with `cargo build -p tripbinder-mcp`. In a local MCP
client, register the executable with a configuration like this:

```json
{
  "mcpServers": {
    "tripbinder": {
      "command": "/absolute/path/to/tripbinder/target/debug/tripbinder-mcp"
    }
  }
}
```

The server advertises these tools:

| Tool | Purpose |
| --- | --- |
| `trip_create` | Create a trip from a name and inclusive date range. |
| `trip_put_day`, `trip_put_stay` | Set a day's plan or add a lodging stay. |
| `trip_put_booking` | Record booking details for existing stays or transport events. |
| `trip_validate`, `trip_booking_checklist`, `trip_estimated_totals` | Inspect a trip. |
| `trip_search_link` | Generate a lodging, scheduled transport or Google Maps link locally. |

The client keeps the `trip` object returned by each write tool and passes it
to the next tool. Dates use `YYYY-MM-DD`. Day events use the JSON shape
serialized by the Rust API. For a night in the hotel with ID `kyoto-hotel`,
send a day object such as `{"events":[],"overnight":{"kind":"stay","stay_id":"kyoto-hotel"}}`.
The server holds no session state, writes no trip files, and makes no
upstream search requests. PDF export is available through the Rust PDF
crate.

### Terminal UI

Run the TUI in an interactive terminal. It reads the same JSON that the
Rust and MCP interfaces use.

```sh
cargo run -p tripbinder-tui -- --demo
cargo run -p tripbinder-tui -- path/to/trip.json
```

Switch between the itinerary, booking checklist, budget and validation
with `1`–`4` or `Tab`. Use `←`/`→` to change days, `↑`/`↓` to scroll,
`r` to reload the file and `q` to quit. The viewer leaves the JSON file
untouched.

## Printing

Add `tripbinder-pdf` from `crates/pdf`, install Typst (tested on 0.13.1),
and install Noto Sans CJK SC for Chinese text. The default export is A4
with daily plans and a checklist. Choose `Scope::Checklist` for a concise
printout. Enable confirmation numbers, booking notes or images individually.

```ignore
use tripbinder_pdf::{export_trip_pdf, PdfOptions};

let output = std::fs::File::create("trip.pdf")?;
export_trip_pdf(&trip, &PdfOptions::default(), output)?;
```

Run `cargo test --workspace --all-features` for unit, example and integration
tests. To exercise actual PDF rendering with Typst on PATH, run
`cargo test -p tripbinder-pdf --test export -- --ignored`.
