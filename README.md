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

The checklist includes stays, flights, trains and other routes with a booking
URL. Any existing route may also be tracked explicitly as a `transport`
booking target. To track an attraction permit, create a booking for
`{"kind":"attraction_permit","id":"fern-canyon"}` using the attraction event ID.
Use `to_book` for a pending permit. Permit dates appear in both the TUI
and PDF. A venue website may be kept as a reference on the attraction.
Group multiple legs or permits by passing multiple targets to `set_booking`.
Changed or removed targets are flagged for review, and original details remain
available through `Booking::recorded_items()`. Check-in is inclusive and
checkout is exclusive. Costs use minor units and are grouped by currency.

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
      "args": ["run", "github:TripBinder/TripBinder#tripbinder-mcp", "--", "--trip-root", "/absolute/path/to/trips"]
    }
  }
}
```

From a checkout, use `nix build` to build both binaries, `nix flake check`
to build and test the interfaces, and `nix develop` for Rust tooling. Pin a Git tag or commit in GitHub flake URLs when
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
      "command": "/absolute/path/to/tripbinder/target/debug/tripbinder-mcp",
      "args": ["--trip-root", "/absolute/path/to/trips"]
    }
  }
}
```

Use `--trip-root` to select the directory that holds trips. Without it, the
server uses its working directory. Pass relative paths such as `kyoto.json`.
For nested paths, the parent directory must already exist.

| Tool | Purpose |
| --- | --- |
| `trip_file_create`, `trip_file_get` | Create a new JSON file or read the current trip and version from disk. |
| `trip_file_put_day`, `trip_file_put_stay` | Update a day's plan or a lodging stay and save the file. |
| `trip_file_put_booking` | Save booking details for stays, route events or attraction permits. |
| `trip_file_put_calculated_route` | Ask OSRM or Google Routes to compute and save a route event from its departure time. |
| `trip_file_validate`, `trip_file_booking_checklist`, `trip_file_estimated_totals` | Inspect a saved trip. |
| `trip_file_export_pdf` | Render a new PDF within the trip root. Supply `path` and `output`. |
| `trip_search_link` | Generate a lodging, scheduled transport or Google Maps link locally. |
| `trip_query_route` | Fetch directions and duration from a configured OSRM instance or Google Routes. |

Writes lock a sibling `.json.lock` for the entire edit and atomically replace
the JSON. The lock file remains on disk and the OS releases the lock when
the process closes it. An optional `expected_version` checks that the
saved JSON still matches the last read. Supply the returned `version` when
a change depends on what the client previously saw. Files can also be
opened in the TUI. External writers that ignore the lock can still race.

For example, call `trip_file_put_booking` with these arguments after creating
the stay with ID `kyoto-hotel`:

```json
{
  "path": "kyoto.json",
  "id": "hotel-reservation",
  "targets": [{"kind": "stay", "id": "kyoto-hotel"}],
  "status": "booked",
  "confirmation": {
    "notes": ["Late check-in confirmed"]
  }
}
```

`confirmation.notes` is an array of strings and can be omitted. The original
in-memory tools remain available for callers that pass a complete `trip`
object with every request.

To generate a PDF, call `trip_file_export_pdf` with
`{"path":"kyoto.json","output":"kyoto.pdf"}`. Set `checklist_only` to
`true` for the booking checklist alone. Confirmation numbers, booking notes
and images are included only when their corresponding options are enabled.
PDFs are rendered directly by TripBinder. Both Cargo and Nix builds embed
Noto Sans CJK SC, so export works without any system fonts. To choose a font
explicitly, set `TRIPBINDER_PDF_FONT` to an OpenType/TrueType font file or
directory. [Bundled font license](crates/pdf/assets/OFL-NotoSansCJK.txt).

#### Provider-generated booking links

Select a `booking_source` when recording a supported booking. For example,
for a lodging stay with ID `kyoto-hotel`:

```json
{
  "path": "kyoto.json",
  "id": "kyoto-stay",
  "targets": [{"kind": "stay", "id": "kyoto-hotel"}],
  "status": "to_book",
  "booking_source": {
    "provider": "booking",
    "rooms": [{"adults": 2, "children_ages": []}]
  }
}
```

Booking.com (`booking`) and Airbnb (`airbnb`) generate lodging search links
from the stay's name, dates and guest counts. If `rooms` is omitted, the
search uses one adult per room. Google Flights (`google_flights`) and
Deutsche Bahn (`deutsche_bahn`) support one flight or train leg respectively.
Provider-generated links appear under `booking_link` in the checklist and
are used by the TUI and PDF. The saved link is locked to the booking details.
If those details change, request a new link using the source. Items such as park permits can still be tracked when no
source is available for them.

#### Calculated route times

Set `TRIPBINDER_OSRM_URL` to an OpenStreetMap-based OSRM endpoint for driving,
or set `TRIPBINDER_GOOGLE_ROUTES_API_KEY` to use Google Routes. Google driving
queries with a departure time use traffic-aware durations. OSRM provides
driving estimates without live traffic. Lodging links currently open the
provider's search page. Live room prices and inventory require an authorized
lodging integration.

Use `trip_file_put_calculated_route` to add or update a map-based leg, with
a stable event ID, the two places and their coordinates, and an RFC 3339
departure time. The server saves the provider duration and calculates the
arrival. To change these values, request a new calculation. Day edits can keep
an existing calculated leg or add unscheduled placeholders, and changing the
calculated timing or metrics requires a provider call. Older schedules can
still be opened. Validation flags their manually scheduled map routes for review.
Train and flight ticket times remain editable as scheduled services.

For a break, add a separate event to the day:

```json
{
  "id": "stretch-break",
  "kind": {"kind": "rest"},
  "timing": {
    "status": "scheduled",
    "start": "2027-05-03T09:10:00-07:00",
    "end": "2027-05-03T09:30:00-07:00"
  }
}
```

### Terminal UI

Run the TUI in an interactive terminal. It reads the same JSON that the
Rust and MCP interfaces use.

```sh
cargo run -p tripbinder-tui -- --demo
cargo run -p tripbinder-tui -- path/to/trip.json
```

Switch between the itinerary, booking checklist, budget and validation
with `1`–`4` or `Tab`. Use `←`/`→` to change days, `↑`/`↓` to scroll,
`r` to reload the file and `q` to quit. Press `p` to export a full PDF beside the JSON file or `P` for the booking
checklist alone. The viewer leaves the JSON and any existing PDF untouched.
The same font configuration applies to the TUI.

## Printing

Add `tripbinder-pdf` from `crates/pdf`. Set `PdfOptions::font_path` to select a font file or directory from Rust. The default export is A4
with daily plans and a checklist. Choose `Scope::Checklist` for a concise
printout. Enable confirmation numbers, booking notes or images individually.

```ignore
use tripbinder_pdf::{export_trip_pdf, PdfOptions};

let output = std::fs::File::create("trip.pdf")?;
export_trip_pdf(&trip, &PdfOptions::default(), output)?;
```

Run `cargo test --workspace --all-features` for unit, example and integration
tests. PDF tests use the same embedded font as the interfaces by default.
