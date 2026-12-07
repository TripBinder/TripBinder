# trip-planner

A dependency-free Rust library for building day-by-day travel itineraries,
checking for overlapping activities, and tracking a trip budget.

## Example

```rust
use trip_planner::{Activity, Date, Trip};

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
    Ok(())
}
```

Times are local minutes from midnight. An activity can end at minute 1440
(midnight). Split overnight activities across two dates. Activities can
touch at their endpoints. Use a single currency and express all amounts in
integer minor units, such as cents. A negative balance indicates overspending.

Run `cargo test` to check the library and the example.
