//! Build a travel itinerary with local times and a single-currency budget.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

use std::{collections::BTreeMap, error::Error, fmt};

/// A Gregorian calendar date in the range 1 through 9999.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Date(u16, u8, u8);

impl Date {
    pub fn new(year: u16, month: u8, day: u8) -> Result<Self, PlanError> {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return Err(PlanError::InvalidDate),
        };
        if !(1..=9999).contains(&year) || !(1..=days).contains(&day) {
            return Err(PlanError::InvalidDate);
        }
        Ok(Self(year, month, day))
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanError {
    InvalidDate,
    InvalidDateRange,
    OutsideTrip,
    InvalidTimeRange,
    TimeConflict,
    CostOverflow,
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidDate => "invalid calendar date",
            Self::InvalidDateRange => "trip ends before it starts",
            Self::OutsideTrip => "activity date lies outside the trip",
            Self::InvalidTimeRange => "expected 0 <= start < end <= 1440",
            Self::TimeConflict => "activity overlaps another activity on the same date",
            Self::CostOverflow => "total cost exceeds the supported range",
        })
    }
}

impl Error for PlanError {}

/// A scheduled activity. Times are local minutes from midnight and costs
/// are integer minor units in the currency chosen by the caller.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Activity {
    pub name: String,
    pub start: u16,
    pub end: u16,
    pub cost: u64,
}

impl Activity {
    fn has_valid_time_range(&self) -> bool {
        self.start < self.end && self.end <= 1440
    }
}

/// A location in the current itinerary. The index is zero-based within the date.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActivityLocation {
    pub date: Date,
    pub index: usize,
}

/// A problem found while validating a trip.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ValidationIssue {
    InvalidDateRange {
        start: Date,
        end: Date,
    },
    OutsideTrip {
        date: Date,
    },
    InvalidTimeRange {
        activity: ActivityLocation,
    },
    TimeConflict {
        activity: ActivityLocation,
        overlaps_with: ActivityLocation,
    },
    CostOverflow,
}

/// An itinerary spanning an inclusive date range.
#[derive(Debug)]
pub struct Trip {
    start: Date,
    end: Date,
    days: BTreeMap<Date, Vec<Activity>>,
    budget: u64,
    total_cost: u64,
}

impl Trip {
    /// Creates a trip with a budget in integer minor units.
    pub fn new(start: Date, end: Date, budget: u64) -> Result<Self, PlanError> {
        if start > end {
            return Err(PlanError::InvalidDateRange);
        }
        Ok(Self {
            start,
            end,
            days: BTreeMap::new(),
            budget,
            total_cost: 0,
        })
    }

    /// Adds an activity. Adjacent activities are allowed.
    /// An error leaves the itinerary and total cost unchanged.
    pub fn add(&mut self, date: Date, activity: Activity) -> Result<(), PlanError> {
        if date < self.start || date > self.end {
            return Err(PlanError::OutsideTrip);
        }
        if !activity.has_valid_time_range() {
            return Err(PlanError::InvalidTimeRange);
        }

        let day = self.activities_on(date);
        let position = day.partition_point(|existing| existing.start < activity.start);
        let previous_overlaps = position > 0 && day[position - 1].end > activity.start;
        let next_overlaps = position < day.len() && activity.end > day[position].start;
        if previous_overlaps || next_overlaps {
            return Err(PlanError::TimeConflict);
        }

        let total_cost = self
            .total_cost
            .checked_add(activity.cost)
            .ok_or(PlanError::CostOverflow)?;
        self.days
            .entry(date)
            .or_default()
            .insert(position, activity);
        self.total_cost = total_cost;
        Ok(())
    }

    /// Checks the entire itinerary offline. Each overlapping activity is
    /// reported with one earlier activity it overlaps on the same date.
    /// Empty days and adjacent activities are valid.
    pub fn validate(&self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        if self.start > self.end {
            issues.push(ValidationIssue::InvalidDateRange {
                start: self.start,
                end: self.end,
            });
        }

        let mut total_cost = 0_u128;
        for (date, day) in self.days() {
            if date < self.start || date > self.end {
                issues.push(ValidationIssue::OutsideTrip { date });
            }

            let mut scheduled = Vec::new();
            for (index, activity) in day.iter().enumerate() {
                total_cost += u128::from(activity.cost);
                let location = ActivityLocation { date, index };
                if activity.has_valid_time_range() {
                    scheduled.push((location, activity));
                } else {
                    issues.push(ValidationIssue::InvalidTimeRange { activity: location });
                }
            }
            scheduled.sort_by_key(|(_, activity)| activity.start);

            let mut latest_end = None;
            for (location, activity) in scheduled {
                if let Some((end, previous)) = latest_end {
                    if activity.start < end {
                        issues.push(ValidationIssue::TimeConflict {
                            activity: location,
                            overlaps_with: previous,
                        });
                    }
                    if activity.end <= end {
                        continue;
                    }
                }
                latest_end = Some((activity.end, location));
            }
        }
        if total_cost > u128::from(u64::MAX) {
            issues.push(ValidationIssue::CostOverflow);
        }
        issues
    }

    /// Returns the activities on a date in start-time order.
    pub fn activities_on(&self, date: Date) -> &[Activity] {
        self.days.get(&date).map_or(&[], Vec::as_slice)
    }

    /// Iterates over scheduled dates in chronological order.
    pub fn days(&self) -> impl Iterator<Item = (Date, &[Activity])> + '_ {
        self.days.iter().map(|(&date, day)| (date, day.as_slice()))
    }

    pub fn total_cost(&self) -> u64 {
        self.total_cost
    }

    /// Returns the budget minus the total cost. A negative value is over budget.
    pub fn budget_balance(&self) -> i128 {
        i128::from(self.budget) - i128::from(self.total_cost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activity(start: u16, end: u16, cost: u64) -> Activity {
        Activity {
            name: "Museum".into(),
            start,
            end,
            cost,
        }
    }

    #[test]
    fn validates_dates_and_ranges() {
        assert_eq!(Date::new(1900, 2, 29), Err(PlanError::InvalidDate));
        let first = Date::new(2000, 2, 29).unwrap();
        let last = Date::new(2000, 3, 1).unwrap();
        assert!(matches!(
            Trip::new(last, first, 0),
            Err(PlanError::InvalidDateRange)
        ));
        let mut trip = Trip::new(first, first, 0).unwrap();
        assert_eq!(
            trip.add(last, activity(0, 1, 0)),
            Err(PlanError::OutsideTrip)
        );
        assert_eq!(
            trip.add(first, activity(0, 1441, 0)),
            Err(PlanError::InvalidTimeRange)
        );
    }

    #[test]
    fn orders_days_and_activities_and_reports_overspending() {
        let first = Date::new(2027, 1, 1).unwrap();
        let last = Date::new(2027, 1, 2).unwrap();
        let mut trip = Trip::new(first, last, 20).unwrap();
        trip.add(last, activity(1439, 1440, 10)).unwrap();
        trip.add(first, activity(60, 120, 10)).unwrap();
        trip.add(first, activity(0, 60, 10)).unwrap();

        assert_eq!(
            trip.days().map(|(date, _)| date).collect::<Vec<_>>(),
            [first, last]
        );
        assert_eq!(trip.activities_on(first)[0].start, 0);
        assert_eq!(trip.total_cost(), 30);
        assert_eq!(trip.budget_balance(), -10);
        assert!(trip.validate().is_empty());
    }

    #[test]
    fn validation_reports_multiple_issues_with_activity_locations() {
        let first = Date::new(2027, 1, 1).unwrap();
        let outside = Date::new(2027, 1, 2).unwrap();
        let mut trip = Trip::new(first, first, 0).unwrap();
        trip.days.insert(
            outside,
            vec![
                activity(20, 30, 0),
                activity(10, 50, u64::MAX),
                activity(30, 40, 1),
                activity(90, 80, 0),
            ],
        );
        let at = |index| ActivityLocation {
            date: outside,
            index,
        };
        assert_eq!(
            trip.validate(),
            vec![
                ValidationIssue::OutsideTrip { date: outside },
                ValidationIssue::InvalidTimeRange { activity: at(3) },
                ValidationIssue::TimeConflict {
                    activity: at(0),
                    overlaps_with: at(1),
                },
                ValidationIssue::TimeConflict {
                    activity: at(2),
                    overlaps_with: at(1),
                },
                ValidationIssue::CostOverflow,
            ]
        );
    }

    #[test]
    fn rejects_conflicts_and_overflow_without_changing_the_trip() {
        let date = Date::new(2027, 1, 1).unwrap();
        let mut trip = Trip::new(date, date, 0).unwrap();
        trip.add(date, activity(60, 120, u64::MAX)).unwrap();
        assert_eq!(
            trip.add(date, activity(30, 90, 0)),
            Err(PlanError::TimeConflict)
        );
        assert_eq!(
            trip.add(date, activity(90, 150, 0)),
            Err(PlanError::TimeConflict)
        );
        assert_eq!(
            trip.add(date, activity(0, 60, 1)),
            Err(PlanError::CostOverflow)
        );
        assert_eq!(trip.activities_on(date).len(), 1);
        assert_eq!(trip.total_cost(), u64::MAX);
    }
}

pub mod journey;
pub mod sources;
