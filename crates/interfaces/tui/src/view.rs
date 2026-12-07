use chrono::Days;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Padding, Paragraph, Tabs, Wrap},
    Frame,
};
use tripbinder::journey::{
    BookingDetails, BookingStatus, EventKind, Mode, Overnight, Severity, Timing, Trip,
};

use crate::{App, Tab};

const ACCENT: Color = Color::Cyan;
const MUTED: Color = Color::Gray;

pub(super) fn draw(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    if area.width < 30 || area.height < 9 {
        frame.render_widget(
            Paragraph::new("Resize terminal · q to quit").wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let [header, tabs, body, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(4),
        Constraint::Length(2),
    ])
    .areas(area);

    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                " TripBinder ".fg(Color::Black).bg(ACCENT).bold(),
                "  ".into(),
                clean(&app.trip.name).bold(),
            ]),
            Line::from(format!(" {} – {}", app.trip.start, app.trip.end)).fg(MUTED),
        ]),
        header,
    );
    let titles = Tab::ALL.iter().enumerate().map(|(i, tab)| {
        let title = if area.width < 48 {
            ["Day", "Book", "Cost", "Check"][i]
        } else {
            tab.title()
        };
        format!("{} {title}", i + 1)
    });
    frame.render_widget(
        Tabs::new(titles)
            .select(app.tab.index())
            .padding("", "")
            .divider(" · ")
            .highlight_style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        tabs,
    );

    let help = if area.width < 48 && app.tab == Tab::Itinerary {
        " ←/→ Day · ↑/↓ Scroll · q Quit"
    } else if app.tab == Tab::Itinerary {
        " ←/→ Day · ↑/↓ Scroll · Tab View · q Quit"
    } else {
        " ↑/↓ Scroll · Tab View · q Quit"
    };
    let source = if !app.status.is_empty() {
        clean(&app.status)
    } else if let Some(path) = &app.path {
        format!(
            "r Reload · p PDF · P Checklist · {}",
            clean(&path.display().to_string())
        )
    } else {
        "Demo itinerary".into()
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(help).fg(MUTED),
            Line::from(format!(" {source}")).fg(MUTED),
        ]),
        footer,
    );

    let content = match app.tab {
        Tab::Itinerary if body.width >= 78 => {
            let [dates, content] =
                Layout::horizontal([Constraint::Length(20), Constraint::Min(1)]).areas(body);
            render_dates(app, frame, dates);
            content
        }
        _ => body,
    };
    let lines = match app.tab {
        Tab::Itinerary => itinerary(app),
        Tab::Bookings => bookings(&app.trip),
        Tab::Budget => budget(&app.trip),
        Tab::Checks => checks(&app.trip),
    };
    let panel = block(app.tab.title());
    let inner = panel.inner(content);
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: true });
    app.page = inner.height.max(1);
    app.max_scroll = paragraph
        .line_count(inner.width)
        .saturating_sub(usize::from(inner.height))
        .min(u16::MAX as usize) as u16;
    app.scroll = app.scroll.min(app.max_scroll);
    frame.render_widget(panel, content);
    frame.render_widget(paragraph.scroll((app.scroll, 0)), inner);
}

fn block(title: &str) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .padding(Padding::horizontal(1))
        .title(format!(" {title} "))
}

fn render_dates(app: &App, frame: &mut Frame, area: Rect) {
    let panel = block("Dates");
    let inner = panel.inner(area);
    let start = app
        .day
        .checked_sub_days(Days::new(u64::from(inner.height / 2)))
        .unwrap_or(app.trip.start)
        .max(app.trip.start);
    let lines = start
        .iter_days()
        .take(usize::from(inner.height))
        .take_while(|date| *date <= app.trip.end)
        .map(|date| {
            if date == app.day {
                Line::from(format!("› {}", date.format("%a %m/%d")))
                    .fg(ACCENT)
                    .bold()
            } else {
                Line::from(format!("  {}", date.format("%a %m/%d")))
            }
        })
        .collect::<Vec<_>>();
    frame.render_widget(panel, area);
    frame.render_widget(Paragraph::new(lines), inner);
}

fn itinerary(app: &App) -> Vec<Line<'static>> {
    let mut lines = vec![heading(app.day.format("%A, %B %-d · %Y").to_string())];
    let day = app.trip.days.get(&app.day);
    let overnight = match day.and_then(|day| day.overnight.as_ref()) {
        Some(Overnight::Stay(id)) => app.trip.stays.get(id).map_or_else(
            || format!("Missing stay {}", clean(&id.0)),
            |stay| clean(&stay.place.name),
        ),
        Some(Overnight::InTransit) => "In transit".into(),
        Some(Overnight::AtHome) => "At home".into(),
        None => "Unassigned".into(),
    };
    lines.push(Line::from(format!("Overnight · {overnight}")).fg(MUTED));
    let events = day.map_or(&[][..], |plan| plan.events.as_slice());
    if events.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from("No events planned."));
    }
    for event in events {
        let (label, name) = match &event.kind {
            EventKind::Rest => ("Break", "Rest".into()),
            EventKind::Restaurant(restaurant) => ("Restaurant", clean(&restaurant.place.name)),
            EventKind::Attraction(attraction) => ("Attraction", clean(&attraction.place.name)),
            EventKind::Route(leg) => (
                mode(leg.mode),
                format!(
                    "{} → {}",
                    clean(&leg.origin.name),
                    clean(&leg.destination.name)
                ),
            ),
        };
        lines.push(Line::from(""));
        lines.push(heading(name));
        lines.push(Line::from(format!("{label} · {}", timing(&event.timing))).fg(MUTED));
        if let EventKind::Route(leg) = &event.kind {
            if let Some(service) = &leg.service_number {
                lines.push(Line::from(format!("Service {}", clean(service))));
            }
        }
        if let Some(notes) = &event.notes {
            lines.extend(notes.lines().map(|line| Line::from(clean(line))));
        }
    }
    lines
}

fn bookings(trip: &Trip) -> Vec<Line<'static>> {
    let checklist = trip.booking_checklist();
    if checklist.is_empty() {
        return vec![Line::from("No bookings on the checklist.")];
    }
    let mut lines = Vec::new();
    for entry in checklist {
        let (label, color) = match entry.status {
            BookingStatus::ToSelect => ("To select", Color::Yellow),
            BookingStatus::ToBook => ("To book", Color::Yellow),
            BookingStatus::Booked => ("Booked", Color::Green),
            BookingStatus::NotRequired => ("Not required", MUTED),
            BookingStatus::NeedsReview => ("Needs review", Color::LightRed),
        };
        let label = entry.booking_id.as_ref().map_or_else(
            || label.to_owned(),
            |id| format!("{label} · {}", clean(&id.0)),
        );
        lines.push(Line::from(label).fg(color).bold());
        if let Some(link) = &entry.booking_link {
            lines.push(
                Line::from(format!("{} · {}", clean(link.source()), clean(link.url()))).fg(ACCENT),
            );
        }
        for item in entry.items {
            let Some(details) = item.details else {
                lines.push(Line::from("Booking item is missing."));
                continue;
            };
            let (summary, date) = match details {
                BookingDetails::Stay {
                    name,
                    check_in,
                    check_out,
                    rooms,
                    ..
                } => (
                    clean(&name),
                    format!("{check_in} → {check_out} · {rooms} room(s)"),
                ),
                BookingDetails::AttractionPermit {
                    name,
                    date,
                    timing: when,
                    ..
                } => (
                    format!("Permit: {}", clean(&name)),
                    format!("{date} · {}", timing(&when)),
                ),
                BookingDetails::Transport {
                    mode: kind,
                    origin,
                    destination,
                    service_number,
                    timing: when,
                    passengers,
                    ..
                } => (
                    format!(
                        "{} {} → {}{}",
                        mode(kind),
                        clean(&origin),
                        clean(&destination),
                        service_number
                            .map_or_else(String::new, |number| format!(" · {}", clean(&number)))
                    ),
                    format!("{} · {passengers} passenger(s)", timing(&when)),
                ),
            };
            lines.push(Line::from(summary));
            lines.push(Line::from(date).fg(MUTED));
        }
        lines.push(Line::from(""));
    }
    lines
}

fn budget(trip: &Trip) -> Vec<Line<'static>> {
    let totals = match trip.estimated_totals() {
        Ok(totals) => totals,
        Err(error) => return vec![Line::from(error.to_string()).fg(Color::LightRed)],
    };
    let mut lines = vec![
        heading("Estimated spending"),
        Line::from("Amounts in minor units").fg(MUTED),
    ];
    if totals.is_empty() {
        lines.push(Line::from("No expenses recorded."));
    }
    for (currency, total) in &totals {
        lines.push(Line::from(format!("{}  {total}", clean(currency))));
    }
    if let Some(budget) = &trip.budget {
        let currency = clean(&budget.currency);
        let available = u128::from(budget.minor_units);
        let spent = totals.get(&budget.currency).copied().unwrap_or_default();
        lines.push(Line::from(""));
        lines.push(heading(format!("Budget · {currency} {available}")));
        let (status, amount) = if spent > available {
            ("Over budget", spent - available)
        } else {
            ("Remaining", available - spent)
        };
        lines.push(Line::from(format!("{status} · {currency} {amount}")));
    }
    lines
}

fn checks(trip: &Trip) -> Vec<Line<'static>> {
    let issues = trip.validate();
    if issues.is_empty() {
        return vec![Line::from("No issues found.").fg(Color::Green)];
    }
    let errors = issues
        .iter()
        .filter(|issue| issue.severity == Severity::Error)
        .count();
    let mut lines = vec![
        heading(format!(
            "{errors} error(s) · {} warning(s)",
            issues.len() - errors
        )),
        Line::from(""),
    ];
    for issue in issues {
        let (label, color) = match issue.severity {
            Severity::Error => ("Error", Color::LightRed),
            Severity::Warning => ("Warning", Color::Yellow),
        };
        let mut location = issue
            .date
            .map_or_else(String::new, |date| format!(" · {date}"));
        if let Some(id) = issue.id {
            location.push_str(&format!(" · {}", clean(&id.0)));
        }
        lines.push(Line::from(vec![
            Span::styled(label, Style::default().fg(color).bold()),
            location.fg(MUTED),
        ]));
        lines.push(Line::from(clean(&issue.problem.to_string())));
        lines.push(Line::from(""));
    }
    lines
}

fn heading(text: impl Into<String>) -> Line<'static> {
    Line::from(text.into()).fg(ACCENT).bold()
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
        Timing::Unscheduled => "Time undecided".into(),
        Timing::Scheduled { start, end } => format!(
            "{} → {}",
            start.format("%m/%d %H:%M:%S %:z"),
            end.format("%m/%d %H:%M:%S %:z")
        ),
    }
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}
