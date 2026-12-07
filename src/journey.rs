//! Serializable itineraries, bookings and their supporting documents.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use image::{ImageFormat, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::sources::{Attraction, Restaurant, RouteGeometry, ScheduledLeg};

pub const SCHEMA_VERSION: u32 = 1;
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Id(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Coordinates {
    pub latitude: f64,
    pub longitude: f64,
}

impl Coordinates {
    pub fn is_valid(self) -> bool {
        (-90.0..=90.0).contains(&self.latitude) && (-180.0..=180.0).contains(&self.longitude)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceRef {
    pub provider: String,
    pub external_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Place {
    pub name: String,
    pub coordinates: Option<Coordinates>,
    pub url: Option<String>,
    pub source: Option<SourceRef>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Money {
    pub minor_units: u64,
    pub currency: String,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Drive,
    Walk,
    Bicycle,
    Transit,
    Train,
    Flight,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RouteLeg {
    pub mode: Mode,
    pub origin: Place,
    pub destination: Place,
    pub service_number: Option<String>,
    pub source: Option<SourceRef>,
    pub estimated_seconds: Option<u64>,
    pub distance_meters: Option<u64>,
    pub geometry: Option<RouteGeometry>,
    pub booking_url: Option<String>,
    pub passengers: u16,
    /// Required time before this leg, measured from the preceding transport leg.
    pub minimum_connection_minutes: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", content = "details", rename_all = "snake_case")]
pub enum EventKind {
    Restaurant(Restaurant),
    Attraction(Attraction),
    Route(RouteLeg),
}

/// Local date and time plus UTC offset at each endpoint, as RFC 3339.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Timing {
    Unscheduled,
    Scheduled {
        start: DateTime<FixedOffset>,
        end: DateTime<FixedOffset>,
    },
}

impl PartialEq for Timing {
    fn eq(&self, other: &Self) -> bool {
        let equivalent = |left: &DateTime<FixedOffset>, right: &DateTime<FixedOffset>| {
            left == right && left.offset() == right.offset()
        };
        match (self, other) {
            (Self::Unscheduled, Self::Unscheduled) => true,
            (
                Self::Scheduled { start, end },
                Self::Scheduled {
                    start: other_start,
                    end: other_end,
                },
            ) => equivalent(start, other_start) && equivalent(end, other_end),
            _ => false,
        }
    }
}

impl Eq for Timing {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Event {
    pub id: Id,
    pub timing: Timing,
    pub kind: EventKind,
    pub notes: Option<String>,
    pub estimated_cost: Option<Money>,
}

impl Event {
    pub fn from_scheduled_leg(id: Id, candidate: ScheduledLeg) -> Self {
        Self {
            id,
            timing: candidate.timing,
            kind: EventKind::Route(candidate.leg),
            notes: None,
            estimated_cost: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", content = "stay_id", rename_all = "snake_case")]
pub enum Overnight {
    Stay(Id),
    InTransit,
    AtHome,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DayPlan {
    pub events: Vec<Event>,
    pub overnight: Option<Overnight>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Stay {
    pub place: Place,
    pub check_in: NaiveDate,
    pub check_out: NaiveDate,
    pub rooms: u16,
    pub estimated_cost: Option<Money>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum BookingTarget {
    Stay(Id),
    Transport(Id),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BookingStatus {
    ToSelect,
    ToBook,
    Booked,
    NotRequired,
    NeedsReview,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BookingDetails {
    Stay {
        name: String,
        check_in: NaiveDate,
        check_out: NaiveDate,
        rooms: u16,
        url: Option<String>,
    },
    Transport {
        mode: Mode,
        origin: String,
        destination: String,
        service_number: Option<String>,
        timing: Timing,
        passengers: u16,
        url: Option<String>,
    },
}

impl BookingDetails {
    fn is_selected(&self) -> bool {
        match self {
            Self::Stay { name, .. } => !name.trim().is_empty(),
            Self::Transport {
                timing,
                service_number,
                ..
            } => {
                matches!(timing, Timing::Scheduled { .. })
                    && service_number
                        .as_ref()
                        .is_some_and(|number| !number.trim().is_empty())
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChecklistEntry {
    pub booking_id: Option<Id>,
    pub status: BookingStatus,
    pub items: Vec<ChecklistItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub target: BookingTarget,
    pub details: Option<BookingDetails>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BookingConfirmation {
    pub confirmation_number: Option<String>,
    pub paid: Option<Money>,
    /// Booking notes, one string per entry.
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Booking {
    targets: BTreeSet<BookingTarget>,
    status: BookingStatus,
    snapshots: Vec<ChecklistItem>,
    pub confirmation: BookingConfirmation,
    images: BTreeSet<u64>,
}

impl Booking {
    /// Booking details at the time they were last confirmed.
    pub fn recorded_items(&self) -> &[ChecklistItem] {
        &self.snapshots
    }

    pub fn images(&self) -> impl Iterator<Item = u64> + '_ {
        self.images.iter().copied()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageKind {
    Png,
    Jpeg,
}

impl ImageKind {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "EncodedImage")]
pub struct BookingImage {
    pub filename: String,
    pub caption: Option<String>,
    kind: ImageKind,
    #[serde(serialize_with = "image_data::serialize")]
    bytes: Vec<u8>,
}

#[derive(Deserialize)]
struct EncodedImage {
    filename: String,
    caption: Option<String>,
    kind: ImageKind,
    #[serde(deserialize_with = "image_data::deserialize")]
    bytes: Vec<u8>,
}

impl TryFrom<EncodedImage> for BookingImage {
    type Error = JourneyError;

    fn try_from(value: EncodedImage) -> Result<Self, Self::Error> {
        let image = Self::new(value.filename, value.caption, value.bytes)?;
        if image.kind != value.kind {
            return Err(JourneyError::InvalidImage);
        }
        Ok(image)
    }
}

impl BookingImage {
    pub fn new(
        filename: String,
        caption: Option<String>,
        bytes: Vec<u8>,
    ) -> Result<Self, JourneyError> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(JourneyError::InvalidImage);
        }
        let (kind, format) = match image::guess_format(&bytes) {
            Ok(ImageFormat::Png) => (ImageKind::Png, ImageFormat::Png),
            Ok(ImageFormat::Jpeg) => (ImageKind::Jpeg, ImageFormat::Jpeg),
            _ => return Err(JourneyError::InvalidImage),
        };
        let mut limits = Limits::default();
        limits.max_image_width = Some(10_000);
        limits.max_image_height = Some(10_000);
        limits.max_alloc = Some(128 * 1024 * 1024);
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
        reader.limits(limits);
        reader.decode().map_err(|_| JourneyError::InvalidImage)?;
        Ok(Self {
            filename,
            caption,
            kind,
            bytes,
        })
    }

    pub fn kind(&self) -> ImageKind {
        self.kind
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

mod image_data {
    use super::*;
    use serde::{de::Error as _, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        if encoded.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
            return Err(D::Error::custom("attachment exceeds size limit"));
        }
        let bytes = STANDARD.decode(encoded).map_err(D::Error::custom)?;
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(D::Error::custom("attachment exceeds size limit"));
        }
        Ok(bytes)
    }
}

#[derive(Debug, Error)]
pub enum JourneyError {
    #[error("unsupported trip schema version {0}")]
    UnsupportedVersion(u32),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid or oversized PNG/JPEG attachment")]
    InvalidImage,
    #[error("unknown booking or attachment")]
    MissingRecord,
    #[error("booking ID or target already exists")]
    DuplicateBooking,
    #[error("bookings require at least one existing target")]
    InvalidBookingTarget,
    #[error("NeedsReview is computed from changed trip details")]
    InvalidBookingStatus,
    #[error("attachment IDs exhausted")]
    AttachmentIdsExhausted,
    #[error("currency must be a three-letter uppercase code")]
    InvalidCurrency,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trip {
    schema_version: u32,
    pub name: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub days: BTreeMap<NaiveDate, DayPlan>,
    pub stays: BTreeMap<Id, Stay>,
    pub budget: Option<Money>,
    bookings: BTreeMap<Id, Booking>,
    attachments: BTreeMap<u64, BookingImage>,
}

impl Trip {
    pub fn new(name: String, start: NaiveDate, end: NaiveDate) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name,
            start,
            end,
            days: BTreeMap::new(),
            stays: BTreeMap::new(),
            budget: None,
            bookings: BTreeMap::new(),
            attachments: BTreeMap::new(),
        }
    }

    pub fn to_json(&self) -> Result<String, JourneyError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(json: &str) -> Result<Self, JourneyError> {
        #[derive(Deserialize)]
        struct Version {
            schema_version: u32,
        }
        let version = serde_json::from_str::<Version>(json)?.schema_version;
        if version != SCHEMA_VERSION {
            return Err(JourneyError::UnsupportedVersion(version));
        }
        Ok(serde_json::from_str(json)?)
    }

    pub fn booking(&self, id: &Id) -> Option<&Booking> {
        self.bookings.get(id)
    }

    pub fn image(&self, id: u64) -> Option<&BookingImage> {
        self.attachments.get(&id)
    }

    pub fn set_booking(
        &mut self,
        id: Id,
        targets: BTreeSet<BookingTarget>,
        status: BookingStatus,
        confirmation: BookingConfirmation,
    ) -> Result<(), JourneyError> {
        if status == BookingStatus::NeedsReview {
            return Err(JourneyError::InvalidBookingStatus);
        }
        let items = self.booking_items();
        if targets.is_empty() || targets.iter().any(|target| !items.contains_key(target)) {
            return Err(JourneyError::InvalidBookingTarget);
        }
        if self.bookings.iter().any(|(other_id, booking)| {
            if other_id == &id {
                booking.targets != targets
            } else {
                !booking.targets.is_disjoint(&targets)
            }
        }) {
            return Err(JourneyError::DuplicateBooking);
        }

        let snapshots = checklist_items(&targets, &items);
        let images = self
            .bookings
            .get(&id)
            .map_or_else(BTreeSet::new, |booking| booking.images.clone());
        self.bookings.insert(
            id,
            Booking {
                targets,
                status,
                snapshots,
                confirmation,
                images,
            },
        );
        Ok(())
    }

    pub fn add_booking_image(
        &mut self,
        booking_id: &Id,
        image: BookingImage,
    ) -> Result<u64, JourneyError> {
        let booking = self
            .bookings
            .get_mut(booking_id)
            .ok_or(JourneyError::MissingRecord)?;
        let id = self
            .attachments
            .last_key_value()
            .map_or(Some(1), |(id, _)| id.checked_add(1))
            .ok_or(JourneyError::AttachmentIdsExhausted)?;
        self.attachments.insert(id, image);
        booking.images.insert(id);
        Ok(id)
    }

    pub fn attach_existing_image(
        &mut self,
        booking_id: &Id,
        image_id: u64,
    ) -> Result<(), JourneyError> {
        if !self.attachments.contains_key(&image_id) {
            return Err(JourneyError::MissingRecord);
        }
        self.bookings
            .get_mut(booking_id)
            .ok_or(JourneyError::MissingRecord)?
            .images
            .insert(image_id);
        Ok(())
    }

    pub fn remove_booking_image(
        &mut self,
        booking_id: &Id,
        image_id: u64,
    ) -> Result<(), JourneyError> {
        let booking = self
            .bookings
            .get_mut(booking_id)
            .ok_or(JourneyError::MissingRecord)?;
        if !booking.images.remove(&image_id) {
            return Err(JourneyError::MissingRecord);
        }
        if self
            .bookings
            .values()
            .all(|booking| !booking.images.contains(&image_id))
        {
            self.attachments.remove(&image_id);
        }
        Ok(())
    }

    pub fn booking_checklist(&self) -> Vec<ChecklistEntry> {
        let mut items = self.booking_items();
        let mut result = Vec::new();
        for (id, booking) in &self.bookings {
            let current = checklist_items(&booking.targets, &items);
            for target in &booking.targets {
                items.remove(target);
            }
            let needs_review = current.iter().any(|item| item.details.is_none())
                || (matches!(
                    booking.status,
                    BookingStatus::Booked | BookingStatus::NotRequired
                ) && current != booking.snapshots);
            let status = if needs_review {
                BookingStatus::NeedsReview
            } else {
                booking.status
            };
            result.push(ChecklistEntry {
                booking_id: Some(id.clone()),
                status,
                items: current,
            });
        }
        for (target, details) in items {
            let status = if details.is_selected() {
                BookingStatus::ToBook
            } else {
                BookingStatus::ToSelect
            };
            result.push(ChecklistEntry {
                booking_id: None,
                status,
                items: vec![ChecklistItem {
                    target,
                    details: Some(details),
                }],
            });
        }
        result
    }

    /// Estimated spend, grouped by currency. Recorded payments replace estimates
    /// for their booked targets and are counted once per booking.
    pub fn estimated_totals(&self) -> Result<BTreeMap<String, u128>, JourneyError> {
        let mut totals = BTreeMap::new();
        let mut paid_targets = BTreeSet::new();
        let items = self.booking_items();
        let mut add = |money: &Money| {
            if money.currency.len() != 3
                || !money.currency.bytes().all(|byte| byte.is_ascii_uppercase())
            {
                return Err(JourneyError::InvalidCurrency);
            }
            *totals.entry(money.currency.clone()).or_insert(0_u128) +=
                u128::from(money.minor_units);
            Ok(())
        };
        for booking in self.bookings.values() {
            if booking.status == BookingStatus::Booked {
                if let Some(paid) = &booking.confirmation.paid {
                    add(paid)?;
                    if checklist_items(&booking.targets, &items) == booking.snapshots {
                        paid_targets.extend(booking.targets.iter().cloned());
                    }
                }
            }
        }
        for (id, stay) in &self.stays {
            if !paid_targets.contains(&BookingTarget::Stay(id.clone())) {
                if let Some(cost) = &stay.estimated_cost {
                    add(cost)?;
                }
            }
        }
        for event in self.days.values().flat_map(|day| &day.events) {
            if !paid_targets.contains(&BookingTarget::Transport(event.id.clone())) {
                if let Some(cost) = &event.estimated_cost {
                    add(cost)?;
                }
            }
        }
        Ok(totals)
    }

    fn booking_items(&self) -> BTreeMap<BookingTarget, BookingDetails> {
        let mut items = BTreeMap::new();
        for (id, stay) in &self.stays {
            items.insert(
                BookingTarget::Stay(id.clone()),
                BookingDetails::Stay {
                    name: stay.place.name.clone(),
                    check_in: stay.check_in,
                    check_out: stay.check_out,
                    rooms: stay.rooms,
                    url: stay.place.url.clone(),
                },
            );
        }
        for event in self.days.values().flat_map(|day| &day.events) {
            if let EventKind::Route(leg) = &event.kind {
                if matches!(leg.mode, Mode::Train | Mode::Flight) {
                    items.insert(
                        BookingTarget::Transport(event.id.clone()),
                        BookingDetails::Transport {
                            mode: leg.mode,
                            origin: leg.origin.name.clone(),
                            destination: leg.destination.name.clone(),
                            service_number: leg.service_number.clone(),
                            timing: event.timing.clone(),
                            passengers: leg.passengers,
                            url: leg.booking_url.clone(),
                        },
                    );
                }
            }
        }
        items
    }
}

fn checklist_items(
    targets: &BTreeSet<BookingTarget>,
    items: &BTreeMap<BookingTarget, BookingDetails>,
) -> Vec<ChecklistItem> {
    targets
        .iter()
        .map(|target| ChecklistItem {
            target: target.clone(),
            details: items.get(target).cloned(),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub severity: Severity,
    pub date: Option<NaiveDate>,
    pub id: Option<Id>,
    pub problem: ValidationProblem,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum ValidationProblem {
    InvalidTripRange,
    DayOutsideTrip,
    DuplicateEvent,
    Unscheduled,
    InvalidTiming,
    DepartureDayMismatch,
    ArrivalOutsideTrip,
    Overlap { other: Id },
    InvalidStay,
    MissingOvernight,
    InvalidOvernight,
    ConnectionUnchecked { previous: Id },
    ConnectionTooShort { previous: Id, required_minutes: u32 },
    InvalidPassengerCount,
    InvalidBookingReference,
    MissingAttachment { attachment: u64 },
    BookingChanged,
    InvalidCurrency,
}

impl Trip {
    pub fn validate(&self) -> Vec<ValidationIssue> {
        use Severity::{Error, Warning};
        use ValidationProblem::*;
        let mut issues = Vec::new();
        let mut report = |severity, date, id, problem| {
            issues.push(ValidationIssue {
                severity,
                date,
                id,
                problem,
            })
        };
        if self.end < self.start {
            report(Error, None, None, InvalidTripRange);
        }
        for (id, stay) in &self.stays {
            if stay.check_in >= stay.check_out || stay.rooms == 0 {
                report(Error, Some(stay.check_in), Some(id.clone()), InvalidStay);
            }
        }
        for date in self.start.iter_days().take_while(|date| *date < self.end) {
            if self
                .days
                .get(&date)
                .and_then(|day| day.overnight.as_ref())
                .is_none()
            {
                report(Warning, Some(date), None, MissingOvernight);
            }
        }

        let mut seen = BTreeSet::new();
        let mut timed = Vec::new();
        for (&date, day) in &self.days {
            if date < self.start || date > self.end {
                report(Error, Some(date), None, DayOutsideTrip);
            }
            if let Some(Overnight::Stay(id)) = &day.overnight {
                if !self
                    .stays
                    .get(id)
                    .is_some_and(|stay| stay.check_in <= date && date < stay.check_out)
                {
                    report(Error, Some(date), Some(id.clone()), InvalidOvernight);
                }
            }
            for event in &day.events {
                if !seen.insert(&event.id) {
                    report(Error, Some(date), Some(event.id.clone()), DuplicateEvent);
                }
                if matches!(&event.kind, EventKind::Route(leg) if matches!(leg.mode, Mode::Train | Mode::Flight) && leg.passengers == 0)
                {
                    report(
                        Error,
                        Some(date),
                        Some(event.id.clone()),
                        InvalidPassengerCount,
                    );
                }
                match event.timing {
                    Timing::Unscheduled => {
                        report(Warning, Some(date), Some(event.id.clone()), Unscheduled)
                    }
                    Timing::Scheduled { start, end } => {
                        if start.date_naive() != date {
                            report(
                                Error,
                                Some(date),
                                Some(event.id.clone()),
                                DepartureDayMismatch,
                            );
                        }
                        if end.date_naive() > self.end {
                            report(
                                Error,
                                Some(date),
                                Some(event.id.clone()),
                                ArrivalOutsideTrip,
                            );
                        }
                        if end <= start {
                            report(Error, Some(date), Some(event.id.clone()), InvalidTiming);
                        } else {
                            timed.push((
                                start.with_timezone(&Utc),
                                end.with_timezone(&Utc),
                                date,
                                event,
                            ));
                        }
                    }
                }
            }
        }

        timed.sort_by_key(|(start, ..)| *start);
        let mut latest = None;
        let mut last_transport: Option<(DateTime<Utc>, &Id)> = None;
        for (start, end, date, event) in timed {
            if let Some((latest_end, other)) = latest {
                if start < latest_end {
                    report(
                        Error,
                        Some(date),
                        Some(event.id.clone()),
                        Overlap {
                            other: Id::clone(other),
                        },
                    );
                }
            }
            if latest.is_none_or(|(latest_end, _)| latest_end < end) {
                latest = Some((end, &event.id));
            }
            if let EventKind::Route(leg) = &event.kind {
                if matches!(leg.mode, Mode::Train | Mode::Flight) {
                    if let Some((previous_end, previous)) = last_transport {
                        if previous_end <= start {
                            let problem = match leg.minimum_connection_minutes {
                                Some(required_minutes)
                                    if (start - previous_end).num_minutes()
                                        < i64::from(required_minutes) =>
                                {
                                    Some(ConnectionTooShort {
                                        previous: previous.clone(),
                                        required_minutes,
                                    })
                                }
                                None if start.date_naive() == previous_end.date_naive() => {
                                    Some(ConnectionUnchecked {
                                        previous: previous.clone(),
                                    })
                                }
                                _ => None,
                            };
                            if let Some(problem) = problem {
                                report(Warning, Some(date), Some(event.id.clone()), problem);
                            }
                        }
                    }
                    last_transport = Some((end, &event.id));
                }
            }
        }

        let mut targets = BTreeSet::new();
        for entry in self.booking_checklist() {
            if let Some(id) = entry.booking_id {
                if entry.items.is_empty()
                    || entry
                        .items
                        .iter()
                        .any(|item| item.details.is_none() || !targets.insert(item.target.clone()))
                {
                    report(Error, None, Some(id.clone()), InvalidBookingReference);
                }
                if entry.status == BookingStatus::NeedsReview {
                    report(Warning, None, Some(id.clone()), BookingChanged);
                }
                for attachment in self.bookings[&id].images() {
                    if !self.attachments.contains_key(&attachment) {
                        report(
                            Error,
                            None,
                            Some(id.clone()),
                            MissingAttachment { attachment },
                        );
                    }
                }
            }
        }
        if self.estimated_totals().is_err() {
            report(Error, None, None, InvalidCurrency);
        }
        issues
    }
}

impl std::fmt::Display for ValidationProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ValidationProblem::*;
        match self {
            Overlap { other } => write!(f, "Overlaps event {}", other.0),
            ConnectionUnchecked { previous } => {
                write!(f, "Check the connection from event {}", previous.0)
            }
            ConnectionTooShort {
                previous,
                required_minutes,
            } => {
                write!(
                    f,
                    "Connection from event {} needs {required_minutes} minutes",
                    previous.0
                )
            }
            MissingAttachment { attachment } => write!(f, "Missing attachment {attachment}"),
            problem => f.write_str(match problem {
                InvalidTripRange => "Trip end precedes its start",
                DayOutsideTrip => "Day falls outside the trip",
                DuplicateEvent => "Duplicate event identifier",
                Unscheduled => "Event time is undecided",
                InvalidTiming => "End time must follow the start time",
                DepartureDayMismatch => "Event is on a different day from its local start",
                ArrivalOutsideTrip => "Event arrival is after the trip end",
                InvalidStay => "Check lodging dates and room count",
                MissingOvernight => "Overnight plan is unassigned",
                InvalidOvernight => "The lodging record does not cover this night",
                InvalidPassengerCount => "Passenger count must be positive",
                InvalidBookingReference => "Booking has a missing or duplicate target",
                BookingChanged => "Booking details changed and need review",
                InvalidCurrency => "Invalid currency code",
                Overlap { .. }
                | ConnectionUnchecked { .. }
                | ConnectionTooShort { .. }
                | MissingAttachment { .. } => unreachable!(),
            }),
        }
    }
}
