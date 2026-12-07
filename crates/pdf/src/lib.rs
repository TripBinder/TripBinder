//! Offline, printable PDF export rendered in-process.

mod render;

use std::{
    collections::BTreeSet,
    env, fs, io,
    path::{Path, PathBuf},
};

use thiserror::Error;
use tripbinder::journey::{
    BookingDetails, BookingStatus, EventKind, Mode, Overnight, Timing, Trip,
};

use render::Block;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Scope {
    #[default]
    FullTrip,
    Checklist,
}

#[derive(Clone, Debug)]
pub struct PdfOptions {
    pub paper: Paper,
    pub scope: Scope,
    pub include_confirmation_numbers: bool,
    pub include_booking_notes: bool,
    pub include_images: bool,
    pub include_validation: bool,
    /// Optional OpenType/TrueType font file or directory of fonts.
    pub font_path: Option<PathBuf>,
}

impl Default for PdfOptions {
    fn default() -> Self {
        Self {
            paper: Paper::A4,
            scope: Scope::FullTrip,
            include_confirmation_numbers: false,
            include_booking_notes: false,
            include_images: false,
            include_validation: false,
            font_path: env::var_os("TRIPBINDER_PDF_FONT")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        }
    }
}

#[derive(Debug, Error)]
pub enum PdfError {
    #[error("PDF file operation failed: {0}")]
    Io(#[from] io::Error),
    #[error("no usable fonts in the configured PDF font path; choose an OpenType/TrueType font or unset TRIPBINDER_PDF_FONT to use the bundled font")]
    NoFonts,
    #[error("the selected PDF font could not be embedded")]
    UnsupportedFont,
    #[error("could not load PDF font {path}: {source}")]
    FontFile {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("could not render the PDF: {0}")]
    Render(String),
    #[error("booking references missing attachment {0}")]
    MissingAttachment(u64),
}

/// Writes a new PDF file without overwriting an existing path. A failed render leaves no output.
pub fn export_trip_pdf_file(
    trip: &Trip,
    options: &PdfOptions,
    path: &Path,
) -> Result<(), PdfError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    match fs::symlink_metadata(path) {
        Ok(_) => {
            return Err(
                io::Error::new(io::ErrorKind::AlreadyExists, "PDF file already exists").into(),
            )
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    export_trip_pdf(trip, options, temporary.as_file_mut())?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| error.error)?;
    Ok(())
}

/// Renders the complete PDF before writing it to output.
pub fn export_trip_pdf(
    trip: &Trip,
    options: &PdfOptions,
    mut output: impl io::Write,
) -> Result<(), PdfError> {
    let mut document = Vec::new();
    heading(&mut document, 1, &trip.name);
    line(&mut document, &format!("{} – {}", trip.start, trip.end));

    if options.scope == Scope::FullTrip {
        heading(&mut document, 2, "Daily itinerary");
        let dates = trip
            .start
            .iter_days()
            .take_while(|date| *date <= trip.end)
            .chain(trip.days.keys().copied())
            .collect::<BTreeSet<_>>();
        for date in dates {
            heading(&mut document, 3, &date.to_string());
            let Some(day) = trip.days.get(&date) else {
                line(&mut document, "No events planned");
                continue;
            };
            let overnight = match &day.overnight {
                Some(Overnight::Stay(id)) => trip
                    .stays
                    .get(id)
                    .map_or("Unknown lodging", |stay| stay.place.name.as_str()),
                Some(Overnight::AtHome) => "At home",
                Some(Overnight::InTransit) => "In transit",
                None => "Unassigned",
            };
            line(&mut document, &format!("Overnight: {overnight}"));
            for event in &day.events {
                let description = match &event.kind {
                    EventKind::Rest => "Rest".into(),
                    EventKind::Restaurant(restaurant) => {
                        format!("Restaurant: {}", restaurant.place.name)
                    }
                    EventKind::Attraction(attraction) => {
                        format!("Attraction: {}", attraction.place.name)
                    }
                    EventKind::Route(leg) => {
                        let service = leg
                            .service_number
                            .as_deref()
                            .map_or(String::new(), |number| format!(" {number}"));
                        format!(
                            "{}{service}: {} → {}",
                            mode(leg.mode),
                            leg.origin.name,
                            leg.destination.name
                        )
                    }
                };
                line(
                    &mut document,
                    &format!("{}  ·  {description}", timing(&event.timing)),
                );
                if let Some(notes) = &event.notes {
                    line(&mut document, notes);
                }
            }
        }
        if let Ok(totals) = trip.estimated_totals() {
            if !totals.is_empty() || trip.budget.is_some() {
                heading(&mut document, 2, "Budget");
                for (currency, minor_units) in &totals {
                    line(
                        &mut document,
                        &format!("Estimated spend: {minor_units} {currency} minor units"),
                    );
                }
                if let Some(budget) = &trip.budget {
                    let spent = totals.get(&budget.currency).copied().unwrap_or(0);
                    let balance = i128::from(budget.minor_units) - spent as i128;
                    line(
                        &mut document,
                        &format!(
                            "Budget: {} {} minor units · balance: {balance}",
                            budget.minor_units, budget.currency
                        ),
                    );
                }
            }
        }
    }

    heading(&mut document, 2, "Booking checklist");
    for entry in trip.booking_checklist() {
        let status = match entry.status {
            BookingStatus::ToSelect => "[ ] Select a booking",
            BookingStatus::ToBook => "[ ] Book",
            BookingStatus::Booked => "[x] Booked",
            BookingStatus::NotRequired => "Booking not required",
            BookingStatus::NeedsReview => "[ ] Verify changed booking",
        };
        let label = entry
            .booking_id
            .as_ref()
            .map_or_else(|| status.to_owned(), |id| format!("{status} · {}", id.0));
        heading(&mut document, 3, &label);
        link(
            &mut document,
            entry.booking_link.as_ref().map(|link| link.url()),
        );
        for item in entry.items {
            match item.details {
                Some(BookingDetails::Stay {
                    name,
                    check_in,
                    check_out,
                    rooms,
                    ..
                }) => {
                    let nights = (check_out - check_in).num_days();
                    line(&mut document, &format!("Lodging: {name} · {check_in} → {check_out} · {nights} night(s) · {rooms} room(s)"));
                }
                Some(BookingDetails::AttractionPermit {
                    name,
                    date,
                    timing: when,
                    ..
                }) => {
                    line(
                        &mut document,
                        &format!("Permit: {name} · {date} · {}", timing(&when)),
                    );
                }
                Some(BookingDetails::Transport {
                    mode: transport,
                    origin,
                    destination,
                    service_number,
                    timing: schedule,
                    passengers,
                    ..
                }) => {
                    let service = service_number
                        .as_deref()
                        .map_or(String::new(), |number| format!(" {number}"));
                    line(
                        &mut document,
                        &format!(
                            "{}{service}: {origin} → {destination} · {passengers} passenger(s)",
                            mode(transport)
                        ),
                    );
                    line(&mut document, &timing(&schedule));
                }
                None => line(
                    &mut document,
                    "This item has been removed from the itinerary.",
                ),
            }
        }
        if let Some(booking) = entry.booking_id.as_ref().and_then(|id| trip.booking(id)) {
            if options.include_confirmation_numbers {
                if let Some(number) = &booking.confirmation.confirmation_number {
                    line(&mut document, &format!("Confirmation: {number}"));
                }
            }
            if options.include_booking_notes {
                for note in &booking.confirmation.notes {
                    line(&mut document, note);
                }
            }
            if options.include_images {
                for image_id in booking.images() {
                    let image = trip
                        .image(image_id)
                        .ok_or(PdfError::MissingAttachment(image_id))?;
                    document.push(Block::Image {
                        bytes: image.bytes(),
                        kind: image.kind(),
                        caption: image.caption.as_deref().unwrap_or(&image.filename),
                    });
                }
            }
        }
    }
    if options.include_validation {
        heading(&mut document, 2, "Itinerary checks");
        for issue in trip.validate() {
            let date = issue
                .date
                .map_or(String::new(), |date| format!(" · {date}"));
            let id = issue.id.map_or(String::new(), |id| format!(" · {}", id.0));
            line(
                &mut document,
                &format!("{:?}{date}{id}: {}", issue.severity, issue.problem),
            );
        }
    }

    let osm = |place: &tripbinder::journey::Place| {
        place
            .source
            .as_ref()
            .is_some_and(|source| source.provider == "openstreetmap")
    };
    if options.scope == Scope::FullTrip
        && trip
            .days
            .values()
            .flat_map(|day| &day.events)
            .any(|event| match &event.kind {
                EventKind::Rest => false,
                EventKind::Restaurant(restaurant) => osm(&restaurant.place),
                EventKind::Attraction(attraction) => osm(&attraction.place),
                EventKind::Route(leg) => {
                    osm(&leg.origin)
                        || osm(&leg.destination)
                        || leg.source.as_ref().is_some_and(|source| {
                            matches!(source.provider.as_str(), "osrm" | "openstreetmap")
                        })
                }
            })
    {
        linked_line(
            &mut document,
            "© OpenStreetMap contributors",
            "https://www.openstreetmap.org/copyright",
        );
    }
    let bytes = render::render(
        &trip.name,
        options.paper,
        options.font_path.as_deref(),
        document,
    )?;
    output.write_all(&bytes)?;
    Ok(())
}

fn mode(value: Mode) -> &'static str {
    match value {
        Mode::Drive => "Drive",
        Mode::Walk => "Walk",
        Mode::Bicycle => "Bicycle",
        Mode::Transit => "Transit",
        Mode::Train => "Train",
        Mode::Flight => "Flight",
    }
}

fn timing(value: &Timing) -> String {
    match value {
        Timing::Unscheduled => "Time to be decided".into(),
        Timing::Scheduled { start, end } => format!(
            "{} → {}",
            start.format("%Y-%m-%d %H:%M:%S %:z"),
            end.format("%Y-%m-%d %H:%M:%S %:z")
        ),
    }
}

fn line(document: &mut Vec<Block<'_>>, value: &str) {
    heading(document, 0, value);
}

fn heading(document: &mut Vec<Block<'_>>, level: u8, value: &str) {
    document.push(Block::Text {
        value: value.to_owned(),
        level,
        link: None,
    });
}

fn linked_line(document: &mut Vec<Block<'_>>, value: &str, url: &str) {
    document.push(Block::Text {
        value: value.to_owned(),
        level: 0,
        link: Some(url.to_owned()),
    });
}

fn link(document: &mut Vec<Block<'_>>, value: Option<&str>) {
    if let Some(url) = value.and_then(|value| url::Url::parse(value).ok()) {
        if matches!(url.scheme(), "https" | "http") {
            linked_line(document, "Open booking link", url.as_str());
        }
    }
}
