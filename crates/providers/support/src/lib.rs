//! Shared implementation helpers for the TripBinder provider crates.

#[cfg(feature = "http")]
pub mod http;

use tripbinder::{
    journey::Mode,
    sources::{LodgingSearch, SourceError, TransportSearch},
};

pub fn occupancy(request: &LodgingSearch) -> Result<(u32, usize), SourceError> {
    if request.destination.trim().is_empty()
        || request.check_in >= request.check_out
        || request.rooms.is_empty()
        || request.rooms.iter().any(|room| room.adults == 0)
    {
        return Err(SourceError::InvalidRequest(
            "destination, date range and room occupancy required".into(),
        ));
    }
    Ok((
        request
            .rooms
            .iter()
            .map(|room| u32::from(room.adults))
            .sum(),
        request
            .rooms
            .iter()
            .map(|room| room.children_ages.len())
            .sum(),
    ))
}

pub fn validate_transport(request: &TransportSearch, mode: Mode) -> Result<(), SourceError> {
    if request.mode != mode {
        return Err(SourceError::Unsupported("transport mode"));
    }
    if request.origin.trim().is_empty()
        || request.destination.trim().is_empty()
        || request.passengers == 0
    {
        return Err(SourceError::InvalidRequest(
            "origin, destination and passengers required".into(),
        ));
    }
    Ok(())
}
