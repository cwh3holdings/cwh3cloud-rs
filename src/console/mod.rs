mod create_user;
mod register_console;

use laravel::schedule::{self, Schedule};

use crate::support::alerts;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.use_cache("database");
    // In the scheduler's own process, not on the queue, so a stuck queue can't hold alerts up.
    schedule.call(alerts::run).name("alerts");
}
