use chrono::NaiveDate;
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::stdio,
    ErrorData, ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tripbinder::{
    journey::{BookingConfirmation, BookingStatus, BookingTarget, DayPlan, Id, Stay, Trip},
    sources::{LodgingSearchLink, RouteSearchLink, TransportSearchLink},
};

type JsonObject = Map<String, Value>;
type ToolResult = Result<CallToolResult, ErrorData>;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateTrip {
    name: String,
    /// Inclusive start date (YYYY-MM-DD).
    start: String,
    /// Inclusive end date (YYYY-MM-DD).
    end: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TripInput {
    /// A complete schema-versioned TripBinder JSON object, such as a previous result's trip.
    trip: JsonObject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PutDay {
    /// A complete TripBinder JSON object.
    trip: JsonObject,
    /// Itinerary date (YYYY-MM-DD).
    date: String,
    /// DayPlan object with events (array) and optional overnight record.
    /// Each event has a string id, timing (status unscheduled or scheduled with RFC 3339 start/end),
    /// and kind (an object containing kind and details). Kind is restaurant, attraction or route.
    day: JsonObject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PutStay {
    /// A complete TripBinder JSON object.
    trip: JsonObject,
    /// Stable stay identifier. Use the same ID when updating this stay.
    id: String,
    /// Stay object with place, check_in, check_out, rooms and optional estimated_cost.
    stay: JsonObject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PutBooking {
    /// A complete TripBinder JSON object.
    trip: JsonObject,
    /// Stable booking identifier.
    id: String,
    /// Each target is an object with kind (stay or transport) and id.
    targets: Vec<JsonObject>,
    /// One of to_select, to_book, booked or not_required.
    status: String,
    /// Optional BookingConfirmation object with confirmation_number, paid and notes.
    confirmation: Option<JsonObject>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum LinkProvider {
    Airbnb,
    Booking,
    DeutscheBahn,
    GoogleFlights,
    GoogleMaps,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchLink {
    provider: LinkProvider,
    /// Booking/Airbnb: destination, check_in, check_out, rooms (adults and children_ages).
    /// Flights/rail: mode (flight or train), origin, destination, departure_date, passengers.
    /// Google Maps: origin and destination (latitude/longitude), mode, waypoints and alternatives.
    request: JsonObject,
}

#[derive(Clone)]
struct TripBinderServer {
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl TripBinderServer {
    fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Create a TripBinder itinerary and return its JSON as trip. Keep it and pass it to subsequent tools."
    )]
    async fn trip_create(&self, Parameters(args): Parameters<CreateTrip>) -> ToolResult {
        let (start, end) = (parse_date(&args.start)?, parse_date(&args.end)?);
        if args.name.trim().is_empty() || end < start {
            return Err(ErrorData::invalid_params(
                "Provide a name and a valid inclusive date range",
                None,
            ));
        }
        trip_result(Trip::new(args.name, start, end))
    }

    #[tool(
        description = "Insert or replace a day's events and overnight plan. Return the updated trip. For a stay, use overnight {kind: stay, stay_id: string}; other kinds are in_transit and at_home."
    )]
    async fn trip_put_day(&self, Parameters(args): Parameters<PutDay>) -> ToolResult {
        let mut trip = read_trip(args.trip)?;
        let date = parse_date(&args.date)?;
        if date < trip.start || date > trip.end {
            return Err(ErrorData::invalid_params(
                "Date is outside the itinerary",
                None,
            ));
        }
        let day: DayPlan = decode(args.day)?;
        trip.days.insert(date, day);
        trip_result(trip)
    }

    #[tool(
        description = "Insert or replace a lodging stay by ID. Checkout is exclusive. Assign the stay to nights using trip_put_day."
    )]
    async fn trip_put_stay(&self, Parameters(args): Parameters<PutStay>) -> ToolResult {
        let mut trip = read_trip(args.trip)?;
        let stay: Stay = decode(args.stay)?;
        if stay.check_out <= stay.check_in || stay.rooms == 0 {
            return Err(ErrorData::invalid_params(
                "Provide a valid lodging date range and at least one room",
                None,
            ));
        }
        trip.stays.insert(parse_id(args.id)?, stay);
        trip_result(trip)
    }

    #[tool(
        description = "Record or update booking details supplied by the user for existing stays or transport events. Does not purchase a booking."
    )]
    async fn trip_put_booking(&self, Parameters(args): Parameters<PutBooking>) -> ToolResult {
        let mut trip = read_trip(args.trip)?;
        let targets = args
            .targets
            .into_iter()
            .map(decode::<BookingTarget>)
            .collect::<Result<_, _>>()?;
        let status: BookingStatus =
            serde_json::from_value(Value::String(args.status)).map_err(invalid_params)?;
        let confirmation: BookingConfirmation = args
            .confirmation
            .map(decode)
            .transpose()?
            .unwrap_or_default();
        if let Err(error) = trip.set_booking(parse_id(args.id)?, targets, status, confirmation) {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                error.to_string(),
            )]));
        }
        trip_result(trip)
    }

    #[tool(
        description = "Validate a trip offline. Return errors and warnings for timing, lodging, connections and changed bookings."
    )]
    async fn trip_validate(&self, Parameters(args): Parameters<TripInput>) -> ToolResult {
        let trip = read_trip(args.trip)?;
        Ok(CallToolResult::structured(
            json!({ "issues": trip.validate() }),
        ))
    }

    #[tool(
        description = "Generate the booking checklist for a trip, with status and links when available."
    )]
    async fn trip_booking_checklist(&self, Parameters(args): Parameters<TripInput>) -> ToolResult {
        let trip = read_trip(args.trip)?;
        Ok(CallToolResult::structured(
            json!({ "checklist": trip.booking_checklist() }),
        ))
    }

    #[tool(
        description = "Summarize estimated spending by currency, including recorded payments. Values are exact decimal strings in minor units."
    )]
    async fn trip_estimated_totals(&self, Parameters(args): Parameters<TripInput>) -> ToolResult {
        let trip = read_trip(args.trip)?;
        match trip.estimated_totals() {
            Ok(totals) => {
                let totals: Map<String, Value> = totals
                    .into_iter()
                    .map(|(currency, total)| (currency, Value::String(total.to_string())))
                    .collect();
                Ok(CallToolResult::structured(
                    json!({ "minor_units_by_currency": totals }),
                ))
            }
            Err(error) => Ok(CallToolResult::error(vec![ContentBlock::text(
                error.to_string(),
            )])),
        }
    }

    #[tool(
        description = "Generate a provider search or directions URL without making a network request. Use LodgingSearch for booking/airbnb, TransportSearch for google_flights/deutsche_bahn, or RouteRequest for google_maps."
    )]
    async fn trip_search_link(&self, Parameters(args): Parameters<SearchLink>) -> ToolResult {
        let link = match args.provider {
            LinkProvider::Airbnb => tripbinder_airbnb::Airbnb.search_link(&decode(args.request)?),
            LinkProvider::Booking => {
                tripbinder_booking::BookingCom.search_link(&decode(args.request)?)
            }
            LinkProvider::DeutscheBahn => {
                tripbinder_deutsche_bahn::DeutscheBahn.search_link(&decode(args.request)?)
            }
            LinkProvider::GoogleFlights => {
                tripbinder_google_flights::GoogleFlights.search_link(&decode(args.request)?)
            }
            LinkProvider::GoogleMaps => {
                tripbinder_google_maps::GoogleMaps.route_link(&decode(args.request)?)
            }
        };
        match link {
            Ok(url) => Ok(CallToolResult::structured(json!({ "url": url }))),
            Err(error) => Ok(CallToolResult::error(vec![ContentBlock::text(
                error.to_string(),
            )])),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for TripBinderServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("tripbinder-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions("Plan trips with TripBinder. This server is stateless: keep the trip object returned by a write tool and pass it to the next tool. Search links are generated locally.")
    }
}

fn invalid_params(error: impl std::fmt::Display) -> ErrorData {
    ErrorData::invalid_params(error.to_string(), None)
}

fn parse_date(value: &str) -> Result<NaiveDate, ErrorData> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(invalid_params)?;
    if value.len() != 10 || date.format("%Y-%m-%d").to_string() != value {
        return Err(ErrorData::invalid_params(
            "Expected a date in YYYY-MM-DD format",
            None,
        ));
    }
    Ok(date)
}

fn parse_id(value: String) -> Result<Id, ErrorData> {
    if value.trim().is_empty() {
        return Err(ErrorData::invalid_params("IDs must not be empty", None));
    }
    Ok(Id(value))
}

fn decode<T: DeserializeOwned>(object: JsonObject) -> Result<T, ErrorData> {
    serde_json::from_value(Value::Object(object)).map_err(invalid_params)
}

fn read_trip(object: JsonObject) -> Result<Trip, ErrorData> {
    Trip::from_json(&Value::Object(object).to_string()).map_err(invalid_params)
}

#[derive(Serialize)]
struct TripOutput {
    trip: Trip,
}

fn trip_result(trip: Trip) -> ToolResult {
    let value = serde_json::to_value(TripOutput { trip })
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
    Ok(CallToolResult::structured(value))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    TripBinderServer::new()
        .serve(stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
