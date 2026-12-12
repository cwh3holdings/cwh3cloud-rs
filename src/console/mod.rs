mod create_user;
mod register_console;

use laravel::schedule::{self, Schedule};

#[schedule::tasks]
fn schedule(_schedule: &mut Schedule) {}
