mod store;

use std::{collections::BTreeSet, path::PathBuf};

use chrono::NaiveDate;
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::stdio,
    ErrorData, ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tripbinder::{
    journey::{BookingConfirmation, BookingStatus, BookingTarget, DayPlan, Id, Stay, Trip},
    sources::{
        LodgingSearch, LodgingSearchLink, RouteRequest, RouteSearchLink, TransportSearch,
        TransportSearchLink,
    },
};

use tripbinder_pdf::{PdfOptions, Scope};

use store::{Store, StoreError};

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
struct WithTrip<T> {
    /// Complete schema-versioned TripBinder JSON object.
    trip: JsonObject,
    #[serde(flatten)]
    input: T,
}

#[derive(Deserialize, JsonSchema)]
struct DayEdit {
    /// Itinerary date (YYYY-MM-DD).
    date: String,
    /// The complete new plan for this date.
    day: DayPlan,
}

#[derive(Deserialize, JsonSchema)]
struct StayEdit {
    /// Stable stay identifier. Use the same ID to update a stay.
    id: String,
    stay: Stay,
}

#[derive(Deserialize, JsonSchema)]
struct BookingEdit {
    /// Stable booking identifier.
    id: String,
    targets: BTreeSet<BookingTarget>,
    /// Set to booked only when the user has completed the booking.
    status: EditableBookingStatus,
    #[serde(default)]
    confirmation: Option<BookingConfirmation>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum EditableBookingStatus {
    ToSelect,
    ToBook,
    Booked,
    NotRequired,
}

impl From<EditableBookingStatus> for BookingStatus {
    fn from(status: EditableBookingStatus) -> Self {
        match status {
            EditableBookingStatus::ToSelect => Self::ToSelect,
            EditableBookingStatus::ToBook => Self::ToBook,
            EditableBookingStatus::Booked => Self::Booked,
            EditableBookingStatus::NotRequired => Self::NotRequired,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FileTrip {
    /// Existing .json path relative to the server's trip root.
    path: String,
}

#[derive(Deserialize, JsonSchema)]
struct FileCreate {
    /// New .json path relative to the server's trip root. Parent directory must exist.
    path: String,
    #[serde(flatten)]
    input: CreateTrip,
}

#[derive(Deserialize, JsonSchema)]
struct FileEdit<T> {
    /// Existing .json path relative to the server's trip root.
    path: String,
    /// Optional version from the last read or save. Rejects edits based on stale JSON.
    expected_version: Option<String>,
    #[serde(flatten)]
    input: T,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FileExportPdf {
    /// Existing trip JSON path relative to the server's trip root.
    path: String,
    /// New PDF file path relative to the same root. Existing files are preserved.
    output: String,
    #[serde(default)]
    checklist_only: bool,
    #[serde(default)]
    include_confirmation_numbers: bool,
    #[serde(default)]
    include_booking_notes: bool,
    #[serde(default)]
    include_images: bool,
    #[serde(default)]
    include_validation: bool,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(extend("type" = "object"))]
#[serde(tag = "provider", content = "request", rename_all = "snake_case")]
enum SearchLink {
    Airbnb(LodgingSearch),
    Booking(LodgingSearch),
    DeutscheBahn(TransportSearch),
    GoogleFlights(TransportSearch),
    GoogleMaps(RouteRequest),
}

#[derive(Clone)]
struct TripBinderServer {
    tool_router: ToolRouter<Self>,
    store: Store,
}

#[tool_router]
impl TripBinderServer {
    fn new(store: Store) -> Self {
        Self {
            tool_router: Self::tool_router(),
            store,
        }
    }

    #[tool(
        description = "Create an in-memory trip JSON. For automatic persistence, use trip_file_create."
    )]
    async fn trip_create(&self, Parameters(args): Parameters<CreateTrip>) -> ToolResult {
        trip_result(make_trip(args)?)
    }

    #[tool(
        description = "Insert or replace a day in supplied trip JSON and return the edited JSON."
    )]
    async fn trip_put_day(&self, Parameters(args): Parameters<WithTrip<DayEdit>>) -> ToolResult {
        edit_inline(args, set_day)
    }

    #[tool(description = "Insert or replace a lodging stay in supplied trip JSON.")]
    async fn trip_put_stay(&self, Parameters(args): Parameters<WithTrip<StayEdit>>) -> ToolResult {
        edit_inline(args, set_stay)
    }

    #[tool(
        description = "Record booking details in supplied trip JSON. This does not purchase anything."
    )]
    async fn trip_put_booking(
        &self,
        Parameters(args): Parameters<WithTrip<BookingEdit>>,
    ) -> ToolResult {
        let mut trip = read_trip(args.trip)?;
        match set_booking(&mut trip, args.input) {
            Ok(()) => trip_result(trip),
            Err(error) => Ok(tool_error(error)),
        }
    }

    #[tool(
        description = "Create and save a new TripBinder JSON file. Existing files are preserved."
    )]
    async fn trip_file_create(&self, Parameters(args): Parameters<FileCreate>) -> ToolResult {
        let trip = make_trip(args.input)?;
        let path = args.path;
        self.with_store(move |store| {
            let version = store.create(&path, trip)?;
            Ok(json!({ "path": path, "version": version }))
        })
        .await
    }

    #[tool(description = "Read the trip JSON and its current version from a file.")]
    async fn trip_file_get(&self, Parameters(args): Parameters<FileTrip>) -> ToolResult {
        self.with_store(move |store| {
            let snapshot = store.read(&args.path)?;
            Ok(json!({ "path": args.path, "version": snapshot.version, "trip": snapshot.trip }))
        })
        .await
    }

    #[tool(
        description = "Insert or replace a day's plan and automatically save the trip JSON file."
    )]
    async fn trip_file_put_day(
        &self,
        Parameters(args): Parameters<FileEdit<DayEdit>>,
    ) -> ToolResult {
        self.edit_file(args, set_day).await
    }

    #[tool(
        description = "Insert or replace a lodging stay and automatically save the trip JSON file."
    )]
    async fn trip_file_put_stay(
        &self,
        Parameters(args): Parameters<FileEdit<StayEdit>>,
    ) -> ToolResult {
        self.edit_file(args, set_stay).await
    }

    #[tool(
        description = "Record booking details and automatically save the trip JSON file. This does not purchase anything."
    )]
    async fn trip_file_put_booking(
        &self,
        Parameters(args): Parameters<FileEdit<BookingEdit>>,
    ) -> ToolResult {
        self.edit_file(args, set_booking).await
    }

    #[tool(description = "Check a trip file for scheduling and booking issues.")]
    async fn trip_file_validate(&self, Parameters(args): Parameters<FileTrip>) -> ToolResult {
        self.with_store(move |store| {
            let snapshot = store.read(&args.path)?;
            Ok(json!({ "path": args.path, "version": snapshot.version, "issues": snapshot.trip.validate() }))
        }).await
    }

    #[tool(description = "Read the booking checklist from a trip file.")]
    async fn trip_file_booking_checklist(
        &self,
        Parameters(args): Parameters<FileTrip>,
    ) -> ToolResult {
        self.with_store(move |store| {
            let snapshot = store.read(&args.path)?;
            Ok(json!({ "path": args.path, "version": snapshot.version, "checklist": snapshot.trip.booking_checklist() }))
        }).await
    }

    #[tool(
        description = "Summarize estimated spending from a trip file. Values are decimal strings in minor units."
    )]
    async fn trip_file_estimated_totals(
        &self,
        Parameters(args): Parameters<FileTrip>,
    ) -> ToolResult {
        self.with_store(move |store| {
            let snapshot = store.read(&args.path)?;
            Ok(json!({
                "path": args.path, "version": snapshot.version,
                "minor_units_by_currency": totals(&snapshot.trip)?
            }))
        })
        .await
    }

    #[tool(
        description = "Export a printable PDF from a trip JSON file using Typst. The output must be a new file."
    )]
    async fn trip_file_export_pdf(
        &self,
        Parameters(args): Parameters<FileExportPdf>,
    ) -> ToolResult {
        self.with_store(move |store| {
            let options = PdfOptions {
                scope: if args.checklist_only {
                    Scope::Checklist
                } else {
                    Scope::FullTrip
                },
                include_confirmation_numbers: args.include_confirmation_numbers,
                include_booking_notes: args.include_booking_notes,
                include_images: args.include_images,
                include_validation: args.include_validation,
                ..PdfOptions::default()
            };
            let version = store.export_pdf(&args.path, &args.output, &options)?;
            Ok(json!({ "path": args.path, "version": version, "output": args.output }))
        })
        .await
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
        match totals(&trip) {
            Ok(totals) => Ok(CallToolResult::structured(
                json!({ "minor_units_by_currency": totals }),
            )),
            Err(error) => Ok(tool_error(error)),
        }
    }

    #[tool(description = "Generate a provider search or directions URL locally.")]
    async fn trip_search_link(&self, Parameters(args): Parameters<SearchLink>) -> ToolResult {
        let link = match args {
            SearchLink::Airbnb(request) => tripbinder_airbnb::Airbnb.search_link(&request),
            SearchLink::Booking(request) => tripbinder_booking::BookingCom.search_link(&request),
            SearchLink::DeutscheBahn(request) => {
                tripbinder_deutsche_bahn::DeutscheBahn.search_link(&request)
            }
            SearchLink::GoogleFlights(request) => {
                tripbinder_google_flights::GoogleFlights.search_link(&request)
            }
            SearchLink::GoogleMaps(request) => {
                tripbinder_google_maps::GoogleMaps.route_link(&request)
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

impl TripBinderServer {
    async fn with_store(
        &self,
        operation: impl FnOnce(Store) -> Result<Value, StoreError> + Send + 'static,
    ) -> ToolResult {
        let store = self.store.clone();
        match tokio::task::spawn_blocking(move || operation(store)).await {
            Ok(Ok(value)) => Ok(CallToolResult::structured(value)),
            Ok(Err(error)) => {
                let code = match &error {
                    StoreError::Conflict => "version_conflict",
                    StoreError::Busy => "file_busy",
                    StoreError::AlreadyExists => "already_exists",
                    StoreError::InvalidFile | StoreError::InvalidPath(_) => "invalid_path",
                    StoreError::Edit(_) | StoreError::Trip(_) => "invalid_trip",
                    StoreError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        "file_not_found"
                    }
                    StoreError::Io(_) => "io_error",
                    StoreError::Pdf(_) => "pdf_error",
                };
                Ok(CallToolResult::structured_error(
                    json!({"code":code,"message":error.to_string()}),
                ))
            }
            Err(error) => Err(ErrorData::internal_error(error.to_string(), None)),
        }
    }

    async fn edit_file<T: Send + 'static>(
        &self,
        args: FileEdit<T>,
        edit: fn(&mut Trip, T) -> Result<(), String>,
    ) -> ToolResult {
        self.with_store(move |store| {
            let version = store.update(&args.path, args.expected_version.as_deref(), |trip| {
                edit(trip, args.input)
            })?;
            Ok(json!({ "path": args.path, "version": version }))
        })
        .await
    }
}

fn make_trip(args: CreateTrip) -> Result<Trip, ErrorData> {
    let (start, end) = (
        parse_date(&args.start).map_err(invalid_params)?,
        parse_date(&args.end).map_err(invalid_params)?,
    );
    if args.name.trim().is_empty() || end < start {
        return Err(ErrorData::invalid_params(
            "Provide a name and a valid inclusive date range",
            None,
        ));
    }
    Ok(Trip::new(args.name, start, end))
}

fn edit_inline<T>(args: WithTrip<T>, edit: fn(&mut Trip, T) -> Result<(), String>) -> ToolResult {
    let mut trip = read_trip(args.trip)?;
    edit(&mut trip, args.input).map_err(invalid_params)?;
    trip_result(trip)
}

fn set_day(trip: &mut Trip, input: DayEdit) -> Result<(), String> {
    let date = parse_date(&input.date)?;
    if date < trip.start || date > trip.end {
        return Err("Date is outside the itinerary".into());
    }
    trip.days.insert(date, input.day);
    Ok(())
}

fn set_stay(trip: &mut Trip, input: StayEdit) -> Result<(), String> {
    if input.stay.check_out <= input.stay.check_in || input.stay.rooms == 0 {
        return Err("Provide a valid lodging date range and at least one room".into());
    }
    trip.stays.insert(parse_id(input.id)?, input.stay);
    Ok(())
}

fn set_booking(trip: &mut Trip, input: BookingEdit) -> Result<(), String> {
    trip.set_booking(
        parse_id(input.id)?,
        input.targets,
        input.status.into(),
        input.confirmation.unwrap_or_default(),
    )
    .map_err(|error| error.to_string())
}

fn totals(trip: &Trip) -> Result<JsonObject, StoreError> {
    Ok(trip
        .estimated_totals()?
        .into_iter()
        .map(|(currency, amount)| (currency, Value::String(amount.to_string())))
        .collect())
}

fn tool_error(error: impl std::fmt::Display) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(error.to_string())])
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for TripBinderServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("tripbinder-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions("Plan trips with TripBinder. Prefer trip_file_* to automatically save a trip at a JSON path relative to the configured trip root. Keep the path for later calls. Search links are generated locally.")
    }
}

fn invalid_params(error: impl std::fmt::Display) -> ErrorData {
    ErrorData::invalid_params(error.to_string(), None)
}

fn parse_date(value: &str) -> Result<NaiveDate, String> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|error| error.to_string())?;
    if value.len() != 10 || date.format("%Y-%m-%d").to_string() != value {
        return Err("Expected a date in YYYY-MM-DD format".into());
    }
    Ok(date)
}

fn parse_id(value: String) -> Result<Id, String> {
    if value.trim().is_empty() {
        return Err("IDs must not be empty".into());
    }
    Ok(Id(value))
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
    let mut args = std::env::args_os().skip(1);
    let root = match args.next() {
        None => std::env::current_dir()?,
        Some(flag) if flag == "--trip-root" => {
            PathBuf::from(args.next().ok_or("missing --trip-root directory")?)
        }
        Some(flag) if flag == "--help" || flag == "-h" => {
            println!("Usage: tripbinder-mcp [--trip-root <directory>]");
            return Ok(());
        }
        Some(_) => return Err("Usage: tripbinder-mcp [--trip-root <directory>]".into()),
    };
    if args.next().is_some() {
        return Err("Usage: tripbinder-mcp [--trip-root <directory>]".into());
    }
    TripBinderServer::new(Store::new(&root)?)
        .serve(stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
