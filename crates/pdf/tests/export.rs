use std::{collections::BTreeSet, io::Cursor};

use chrono::{DateTime, NaiveDate};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use tripbinder::{
    journey::{
        BookingConfirmation, BookingImage, BookingStatus, BookingTarget, Event, EventKind, Id,
        Mode, Money, Overnight, Place, RouteLeg, Stay, Timing, Trip, ValidationProblem,
    },
    sources::Attraction,
};
use tripbinder_pdf::{export_trip_pdf, export_trip_pdf_file, PdfError, PdfOptions, Scope};

fn place(name: &str) -> Place {
    Place {
        name: name.into(),
        coordinates: None,
        url: None,
        source: None,
    }
}

fn route(id: &str, mode: Mode, start: &str, end: &str) -> Event {
    Event {
        id: Id(id.into()),
        timing: Timing::Scheduled {
            start: DateTime::parse_from_rfc3339(start).unwrap(),
            end: DateTime::parse_from_rfc3339(end).unwrap(),
        },
        kind: EventKind::Route(RouteLeg {
            mode,
            origin: place("Airport"),
            destination: place("Station"),
            service_number: Some("42".into()),
            source: None,
            estimated_seconds: None,
            distance_meters: None,
            geometry: None,
            booking_url: Some("https://example.com/tickets".into()),
            passengers: 2,
            minimum_connection_minutes: Some(60),
        }),
        notes: None,
        estimated_cost: Some(Money {
            minor_units: 100,
            currency: "JPY".into(),
        }),
    }
}

fn itinerary() -> (Trip, Id, u64) {
    let day = |day| NaiveDate::from_ymd_opt(2027, 4, day).unwrap();
    let mut trip = Trip::new("京都旅行".into(), day(10), day(13));
    let hotel = Id("hotel".into());
    let outbound = trip.days.entry(day(10)).or_default();
    outbound.overnight = Some(Overnight::InTransit);
    outbound.events.push(route(
        "flight",
        Mode::Flight,
        "2027-04-10T22:00:00-07:00",
        "2027-04-11T23:00:00+09:00",
    ));
    let first = trip.days.entry(day(11)).or_default();
    first.overnight = Some(Overnight::Stay(hotel.clone()));
    first.events.push(route(
        "train",
        Mode::Train,
        "2027-04-11T23:45:00+09:00",
        "2027-04-12T00:30:00+09:00",
    ));
    let second = trip.days.entry(day(12)).or_default();
    second.overnight = Some(Overnight::Stay(hotel.clone()));
    second.events.push(Event {
        id: Id("temple".into()),
        timing: Timing::Unscheduled,
        kind: EventKind::Attraction(Attraction {
            place: place("清水寺"),
            category: None,
            opening_hours: None,
            description: None,
            wikidata_id: None,
            ticket_price: None,
            visit_minutes: None,
        }),
        estimated_cost: None,
        notes: Some("中文备注 #panic(\"must render as text\")".into()),
    });
    trip.stays.insert(
        hotel,
        Stay {
            place: place("京都酒店"),
            check_in: day(11),
            check_out: day(13),
            rooms: 1,
            estimated_cost: Some(Money {
                minor_units: 500,
                currency: "JPY".into(),
            }),
        },
    );
    let id = Id("outbound booking".into());
    let targets = ["flight", "train"]
        .into_iter()
        .map(|id| BookingTarget::Transport(Id(id.into())))
        .collect();
    trip.set_booking(
        id.clone(),
        targets,
        BookingStatus::Booked,
        BookingConfirmation {
            confirmation_number: Some("CONF-42".into()),
            notes: vec!["票据说明".into()],
            paid: Some(Money {
                minor_units: 300,
                currency: "JPY".into(),
            }),
        },
    )
    .unwrap();
    let mut image = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::from_pixel(24, 24, Rgb([0, 64, 128])))
        .write_to(&mut image, ImageFormat::Png)
        .unwrap();
    let image_id = trip
        .add_booking_image(
            &id,
            BookingImage::new(
                "ticket.png".into(),
                Some("票据图片".into()),
                image.into_inner(),
            )
            .unwrap(),
        )
        .unwrap();
    (trip, id, image_id)
}

#[test]
fn trip_round_trip_preserves_travel_bookings_and_images() {
    let (mut trip, id, image_id) = itinerary();
    let json = trip.to_json().unwrap();
    assert_eq!(Trip::from_json(&json).unwrap(), trip);
    assert!(
        Trip::from_json(&json.replace("\"schema_version\": 1", "\"schema_version\": 99")).is_err()
    );
    assert!(Trip::from_json(&json.replace("\"kind\": \"png\"", "\"kind\": \"jpeg\"")).is_err());
    assert_eq!(trip.booking_checklist().len(), 2);
    assert_eq!(trip.estimated_totals().unwrap()["JPY"], 800);
    assert!(trip
        .validate()
        .iter()
        .any(|issue| matches!(issue.problem, ValidationProblem::ConnectionTooShort { .. })));
    assert!(!trip
        .validate()
        .iter()
        .any(|issue| matches!(issue.problem, ValidationProblem::Overlap { .. })));
    assert!(trip
        .validate()
        .iter()
        .all(|issue| issue.severity != tripbinder::journey::Severity::Error));
    let date = NaiveDate::from_ymd_opt(2027, 4, 11).unwrap();
    let Timing::Scheduled { start, .. } = &mut trip.days.get_mut(&date).unwrap().events[0].timing
    else {
        panic!()
    };
    *start = DateTime::parse_from_rfc3339("2027-04-11T22:30:00+09:00").unwrap();
    assert_eq!(
        trip.booking_checklist()[0].status,
        BookingStatus::NeedsReview
    );
    assert!(trip
        .validate()
        .iter()
        .any(|issue| matches!(issue.problem, ValidationProblem::Overlap { .. })));
    assert_eq!(
        trip.booking(&id)
            .unwrap()
            .confirmation
            .confirmation_number
            .as_deref(),
        Some("CONF-42")
    );

    let hotel_booking = Id("hotel booking".into());
    trip.set_booking(
        hotel_booking.clone(),
        BTreeSet::from([BookingTarget::Stay(Id("hotel".into()))]),
        BookingStatus::ToBook,
        BookingConfirmation::default(),
    )
    .unwrap();
    trip.attach_existing_image(&hotel_booking, image_id)
        .unwrap();
    trip.remove_booking_image(&id, image_id).unwrap();
    assert!(trip.image(image_id).is_some());
    trip.remove_booking_image(&hotel_booking, image_id).unwrap();
    assert!(trip.image(image_id).is_none());
}

#[test]
fn renders_public_and_private_pdfs_with_bundled_font() {
    let (trip, ..) = itinerary();
    let trip = Trip::from_json(&trip.to_json().unwrap()).unwrap();
    let public = PdfOptions {
        include_validation: true,
        font_path: None,
        ..PdfOptions::default()
    };
    let private = PdfOptions {
        scope: Scope::Checklist,
        include_confirmation_numbers: true,
        include_booking_notes: true,
        include_images: true,
        ..public.clone()
    };
    for (name, options) in [("public", public), ("private", private)] {
        let mut output = Vec::new();
        export_trip_pdf(&trip, &options, &mut output).unwrap();
        assert!(output.starts_with(b"%PDF-"));
        if let Some(root) = std::env::var_os("TRIP_TEST_OUTPUT") {
            std::fs::write(
                std::path::Path::new(&root).join(format!("{name}.pdf")),
                output,
            )
            .unwrap();
        }
    }
}

#[test]
fn missing_font_reports_the_path_and_leaves_no_pdf() {
    let (trip, ..) = itinerary();
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing-font.ttf");
    let output = directory.path().join("trip.pdf");
    let options = PdfOptions {
        font_path: Some(missing.clone()),
        ..PdfOptions::default()
    };

    let error = export_trip_pdf_file(&trip, &options, &output).unwrap_err();
    assert!(matches!(&error, PdfError::FontFile { path, .. } if path == &missing));
    assert!(error.to_string().contains("missing-font.ttf"));
    assert!(!output.exists());
}
